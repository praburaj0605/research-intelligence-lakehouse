//! Column profiling (US-5.1, 5.2). Streams Parquet batches; memory is bounded
//! by the distinct-value cap, the reservoir sample and the top-value tracker.
//!
//! Privacy: top values are kept only for low-cardinality, non-identifier-like
//! columns (categories), never for columns whose values are mostly unique
//! (names, ids, emails). No other raw values are stored except min/max of
//! numeric and temporal columns.

use arrow::array::{Array, ArrayRef, AsArray, RecordBatch};
use arrow::compute::cast;
use arrow::datatypes::{DataType, Float64Type, Int64Type, TimeUnit};
use arrow::row::{RowConverter, SortField};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

pub const DISTINCT_CAP: usize = 100_000;
const ROW_HASH_CAP: usize = 5_000_000;
const SAMPLE: usize = 10_000;
const TOP_TRACK: usize = 1_000;
const TOP_K: usize = 10;
const TOP_MAX_DISTINCT: u64 = 50;
const IDENTIFIER_UNIQUE_RATIO: f64 = 0.9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Numeric,
    Text,
    Boolean,
    Temporal,
    Other,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TopValue {
    pub value: String,
    pub count: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ColumnProfile {
    pub name: String,
    pub data_type: String,
    pub kind: Kind,
    pub count: u64,
    pub nulls: u64,
    pub null_fraction: f64,
    pub distinct: u64,
    /// True when `distinct` hit the cap and is a lower bound.
    pub distinct_is_lower_bound: bool,
    pub unique_ratio: f64,
    pub likely_identifier: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub numeric: Option<NumericStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<TextStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub boolean: Option<BoolStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temporal: Option<TemporalStats>,
    /// Only for low-cardinality, non-identifier columns.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub top_values: Vec<TopValue>,
    /// What the column probably means (US-5.3).
    pub semantic: crate::semantic::Semantic,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NumericStats {
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub stddev: f64,
    pub zeros: u64,
    pub negatives: u64,
    pub p25: f64,
    pub median: f64,
    pub p75: f64,
    /// Quartiles come from a fixed-seed sample when count > 10 000.
    pub quantiles_sampled: bool,
    /// Fraction of (sampled) values outside 1.5 × IQR.
    pub outlier_fraction: f64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TextStats {
    pub min_length: u64,
    pub max_length: u64,
    pub mean_length: f64,
    pub blank: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BoolStats {
    pub true_count: u64,
    pub false_count: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TemporalStats {
    pub min: String,
    pub max: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Profile {
    pub rows: u64,
    pub duplicate_rows: u64,
    /// True if the duplicate count is based on the first 5 M rows only.
    pub duplicates_sampled: bool,
    pub columns: Vec<ColumnProfile>,
}

fn kind_of(dt: &DataType) -> Kind {
    match dt {
        DataType::Int8
        | DataType::Int16
        | DataType::Int32
        | DataType::Int64
        | DataType::UInt8
        | DataType::UInt16
        | DataType::UInt32
        | DataType::UInt64
        | DataType::Float16
        | DataType::Float32
        | DataType::Float64
        | DataType::Decimal128(_, _)
        | DataType::Decimal256(_, _) => Kind::Numeric,
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View => Kind::Text,
        DataType::Boolean => Kind::Boolean,
        DataType::Date32 | DataType::Date64 | DataType::Timestamp(_, _) => Kind::Temporal,
        _ => Kind::Other,
    }
}

fn h(bytes: &[u8]) -> u64 {
    let mut s = DefaultHasher::new();
    bytes.hash(&mut s);
    s.finish()
}

struct Acc {
    name: String,
    dt: DataType,
    kind: Kind,
    conv: Option<RowConverter>,
    count: u64,
    nulls: u64,
    distinct: HashSet<u64>,
    capped: bool,
    // numeric (Welford)
    n_min: f64,
    n_max: f64,
    mean: f64,
    m2: f64,
    zeros: u64,
    negatives: u64,
    sample: Vec<f64>,
    seen: u64,
    rng: u64,
    // text
    len_min: u64,
    len_max: u64,
    len_sum: u64,
    blank: u64,
    // bool
    t: u64,
    f: u64,
    // temporal (ms since epoch)
    t_min: i64,
    t_max: i64,
    // top values
    top: Option<HashMap<String, u64>>,
    // text patterns (US-5.3)
    patterns: crate::semantic::TextPatterns,
}

impl Acc {
    fn new(name: &str, dt: &DataType) -> Self {
        let kind = kind_of(dt);
        let track_top = matches!(kind, Kind::Text | Kind::Boolean)
            || matches!(
                dt,
                DataType::Int8 | DataType::Int16 | DataType::Int32 | DataType::Int64
            );
        Self {
            name: name.to_string(),
            dt: dt.clone(),
            kind,
            conv: RowConverter::new(vec![SortField::new(dt.clone())]).ok(),
            count: 0,
            nulls: 0,
            distinct: HashSet::new(),
            capped: false,
            n_min: f64::INFINITY,
            n_max: f64::NEG_INFINITY,
            mean: 0.0,
            m2: 0.0,
            zeros: 0,
            negatives: 0,
            sample: Vec::new(),
            seen: 0,
            rng: 0x9E37_79B9_7F4A_7C15,
            len_min: u64::MAX,
            len_max: 0,
            len_sum: 0,
            blank: 0,
            t: 0,
            f: 0,
            t_min: i64::MAX,
            t_max: i64::MIN,
            top: track_top.then(HashMap::new),
            patterns: Default::default(),
        }
    }

    fn next_rand(&mut self) -> u64 {
        // xorshift64*: deterministic so profiles are reproducible.
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn add(&mut self, col: &ArrayRef) {
        let n = col.len() as u64;
        let nulls = col.null_count() as u64;
        self.nulls += nulls;
        self.count += n - nulls;
        if !self.capped
            && let Some(conv) = &self.conv
            && let Ok(rows) = conv.convert_columns(std::slice::from_ref(col))
        {
            for i in 0..col.len() {
                if col.is_valid(i) {
                    self.distinct.insert(h(rows.row(i).as_ref()));
                    if self.distinct.len() >= DISTINCT_CAP {
                        self.capped = true;
                        break;
                    }
                }
            }
        }
        match self.kind {
            Kind::Numeric => {
                if let Ok(f) = cast(col, &DataType::Float64) {
                    for v in f.as_primitive::<Float64Type>().iter().flatten() {
                        if v.is_nan() {
                            continue;
                        }
                        self.seen += 1;
                        let d = v - self.mean;
                        self.mean += d / self.seen as f64;
                        self.m2 += d * (v - self.mean);
                        self.n_min = self.n_min.min(v);
                        self.n_max = self.n_max.max(v);
                        if v == 0.0 {
                            self.zeros += 1;
                        }
                        if v < 0.0 {
                            self.negatives += 1;
                        }
                        if self.sample.len() < SAMPLE {
                            self.sample.push(v);
                        } else {
                            let j = (self.next_rand() % self.seen) as usize;
                            if j < SAMPLE {
                                self.sample[j] = v;
                            }
                        }
                    }
                }
                if let Some(top) = &mut self.top
                    && let Ok(i) = cast(col, &DataType::Int64)
                {
                    for v in i.as_primitive::<Int64Type>().iter().flatten() {
                        *top.entry(v.to_string()).or_default() += 1;
                    }
                }
            }
            Kind::Text => {
                if let Ok(s) = cast(col, &DataType::Utf8) {
                    for v in s.as_string::<i32>().iter().flatten() {
                        let len = v.chars().count() as u64;
                        self.len_min = self.len_min.min(len);
                        self.len_max = self.len_max.max(len);
                        self.len_sum += len;
                        if v.trim().is_empty() {
                            self.blank += 1;
                        }
                        self.patterns.observe(v);
                        if let Some(top) = &mut self.top {
                            *top.entry(v.to_string()).or_default() += 1;
                        }
                    }
                }
            }
            Kind::Boolean => {
                for v in col.as_boolean().iter().flatten() {
                    if v {
                        self.t += 1
                    } else {
                        self.f += 1
                    }
                    if let Some(top) = &mut self.top {
                        *top.entry(v.to_string()).or_default() += 1;
                    }
                }
            }
            Kind::Temporal => {
                let ms = cast(col, &DataType::Timestamp(TimeUnit::Millisecond, None))
                    .and_then(|a| cast(&a, &DataType::Int64));
                if let Ok(ms) = ms {
                    for v in ms.as_primitive::<Int64Type>().iter().flatten() {
                        self.t_min = self.t_min.min(v);
                        self.t_max = self.t_max.max(v);
                    }
                }
            }
            Kind::Other => {}
        }
        if let Some(top) = &self.top
            && top.len() > TOP_TRACK
        {
            self.top = None; // too many distinct values to be a category
        }
    }

    fn finish(mut self, rows: u64) -> ColumnProfile {
        let distinct = self.distinct.len() as u64;
        let unique_ratio = if self.count == 0 {
            0.0
        } else {
            distinct as f64 / self.count as f64
        };
        // Identifier-like: almost every non-null value is different.
        let likely_identifier = self.count >= 10 && unique_ratio > IDENTIFIER_UNIQUE_RATIO;
        let top_values = match self.top.take() {
            Some(top) if !likely_identifier && !self.capped && distinct <= TOP_MAX_DISTINCT => {
                let mut v: Vec<TopValue> = top
                    .into_iter()
                    .map(|(value, count)| TopValue { value, count })
                    .collect();
                v.sort_by(|a, b| b.count.cmp(&a.count).then(a.value.cmp(&b.value)));
                v.truncate(TOP_K);
                v
            }
            _ => vec![],
        };
        let numeric = (self.kind == Kind::Numeric && self.seen > 0).then(|| {
            let mut s = self.sample.clone();
            s.sort_by(|a, b| a.total_cmp(b));
            let q = |p: f64| {
                let pos = p * (s.len() - 1) as f64;
                let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
                s[lo] + (s[hi] - s[lo]) * (pos - lo as f64)
            };
            let (p25, median, p75) = (q(0.25), q(0.5), q(0.75));
            let iqr = p75 - p25;
            let outliers = s
                .iter()
                .filter(|v| **v < p25 - 1.5 * iqr || **v > p75 + 1.5 * iqr)
                .count();
            NumericStats {
                min: self.n_min,
                max: self.n_max,
                mean: self.mean,
                stddev: if self.seen > 1 {
                    (self.m2 / (self.seen - 1) as f64).sqrt()
                } else {
                    0.0
                },
                zeros: self.zeros,
                negatives: self.negatives,
                p25,
                median,
                p75,
                quantiles_sampled: self.seen > SAMPLE as u64,
                outlier_fraction: outliers as f64 / s.len() as f64,
            }
        });
        let text = (self.kind == Kind::Text && self.count > 0).then(|| TextStats {
            min_length: self.len_min,
            max_length: self.len_max,
            mean_length: self.len_sum as f64 / self.count as f64,
            blank: self.blank,
        });
        let boolean = (self.kind == Kind::Boolean).then_some(BoolStats {
            true_count: self.t,
            false_count: self.f,
        });
        let iso = |ms: i64| {
            chrono::DateTime::from_timestamp_millis(ms)
                .map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
                .unwrap_or_default()
        };
        let temporal =
            (self.kind == Kind::Temporal && self.t_min != i64::MAX).then(|| TemporalStats {
                min: iso(self.t_min),
                max: iso(self.t_max),
            });
        let data_type = self.dt.to_string();
        let semantic = crate::semantic::infer(&crate::semantic::Input {
            name: &self.name,
            data_type: &data_type,
            kind: self.kind,
            count: self.count,
            distinct,
            unique_ratio,
            likely_identifier,
            min: numeric.as_ref().map(|n| n.min),
            max: numeric.as_ref().map(|n| n.max),
            mean_length: text.as_ref().map(|t| t.mean_length),
            is_category: !top_values.is_empty() && !self.capped && distinct <= TOP_MAX_DISTINCT,
            patterns: (self.kind == Kind::Text).then_some(&self.patterns),
        });
        ColumnProfile {
            name: self.name,
            data_type,
            kind: self.kind,
            count: self.count,
            nulls: self.nulls,
            null_fraction: if rows == 0 {
                0.0
            } else {
                self.nulls as f64 / rows as f64
            },
            distinct,
            distinct_is_lower_bound: self.capped,
            unique_ratio,
            likely_identifier,
            numeric,
            text,
            boolean,
            temporal,
            top_values,
            semantic,
        }
    }
}

/// Profile a stream of record batches that share one schema.
pub fn profile<I>(batches: I) -> Result<Profile, arrow::error::ArrowError>
where
    I: IntoIterator<Item = Result<RecordBatch, arrow::error::ArrowError>>,
{
    let mut accs: Vec<Acc> = Vec::new();
    let mut row_conv: Option<RowConverter> = None;
    let mut row_hashes: HashSet<u64> = HashSet::new();
    let (mut rows, mut dup, mut hashed) = (0u64, 0u64, 0u64);
    for b in batches {
        let b = b?;
        if accs.is_empty() {
            accs = b
                .schema()
                .fields()
                .iter()
                .map(|f| Acc::new(f.name(), f.data_type()))
                .collect();
            row_conv = RowConverter::new(
                b.schema()
                    .fields()
                    .iter()
                    .map(|f| SortField::new(f.data_type().clone()))
                    .collect(),
            )
            .ok();
        }
        rows += b.num_rows() as u64;
        for (acc, col) in accs.iter_mut().zip(b.columns()) {
            acc.add(col);
        }
        if let Some(conv) = &row_conv
            && let Ok(r) = conv.convert_columns(b.columns())
        {
            for i in 0..b.num_rows() {
                if hashed as usize >= ROW_HASH_CAP {
                    break;
                }
                hashed += 1;
                if !row_hashes.insert(h(r.row(i).as_ref())) {
                    dup += 1;
                }
            }
        }
    }
    Ok(Profile {
        rows,
        duplicate_rows: dup,
        duplicates_sampled: hashed < rows,
        columns: accs.into_iter().map(|a| a.finish(rows)).collect(),
    })
}
