//! Convert a supported file into a standardized Parquet file (US-4.3, 4.6).
//! Batches stream from the reader to the writer, so memory stays bounded.
//! Error messages never include cell values (doc 05: sensitive values must
//! not reach logs).

use crate::detect::Format;
use arrow::array::RecordBatch;
use arrow::datatypes::{Field, Schema, SchemaRef};
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

pub const MAX_COLUMNS: usize = 2000;
const INFER_ROWS: usize = 1000;
const BATCH_ROWS: usize = 8192;
/// JSON *array* files are materialised to rewrite them as NDJSON; cap them.
pub const MAX_JSON_ARRAY_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ConvertError {
    /// The file is not valid for its format. Safe to show to the user.
    #[error("{0}")]
    Invalid(String),
    /// Infrastructure problem (disk, IO). Worth retrying.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub struct Converted {
    pub rows: i64,
    pub schema: SchemaRef,
}

fn invalid(m: impl Into<String>) -> ConvertError {
    ConvertError::Invalid(m.into())
}

/// Make column names unique, non-empty and trimmed; keep types.
pub fn normalize_schema(schema: &Schema) -> Result<Schema, ConvertError> {
    if schema.fields().is_empty() {
        return Err(invalid("the file has no columns"));
    }
    if schema.fields().len() > MAX_COLUMNS {
        return Err(invalid(format!(
            "the file has more than {MAX_COLUMNS} columns"
        )));
    }
    let mut seen = HashSet::new();
    let fields: Vec<Field> = schema
        .fields()
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let base: String = f.name().trim().chars().take(128).collect();
            let base = if base.is_empty() {
                format!("column_{}", i + 1)
            } else {
                base
            };
            let mut name = base.clone();
            let mut n = 2;
            while !seen.insert(name.to_lowercase()) {
                name = format!("{base}_{n}");
                n += 1;
            }
            Field::new(name, f.data_type().clone(), true)
        })
        .collect();
    Ok(Schema::new(fields))
}

fn writer(out: &Path, schema: SchemaRef) -> Result<ArrowWriter<BufWriter<File>>, ConvertError> {
    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(
            ZstdLevel::try_new(3).map_err(|_| invalid("zstd level"))?,
        ))
        .set_created_by(format!("rdl-ingest {}", env!("CARGO_PKG_VERSION")))
        .build();
    ArrowWriter::try_new(BufWriter::new(File::create(out)?), schema, Some(props))
        .map_err(|e| ConvertError::Io(std::io::Error::other(e.to_string())))
}

fn write_all<I>(
    out: &Path,
    schema: SchemaRef,
    batches: I,
    what: &str,
) -> Result<Converted, ConvertError>
where
    I: Iterator<Item = Result<RecordBatch, arrow::error::ArrowError>>,
{
    let mut w = writer(out, schema.clone())?;
    let mut rows: i64 = 0;
    for (i, b) in batches.enumerate() {
        let b = b.map_err(|_| invalid(format!("could not parse the {what} near data batch {} (check that every row has the same columns and consistent value types)", i + 1)))?;
        // Rebind to the normalized schema (names may differ from the reader's).
        let b = RecordBatch::try_new(schema.clone(), b.columns().to_vec())
            .map_err(|_| invalid(format!("inconsistent columns in the {what}")))?;
        rows += b.num_rows() as i64;
        w.write(&b)
            .map_err(|e| ConvertError::Io(std::io::Error::other(e.to_string())))?;
    }
    w.close()
        .map_err(|e| ConvertError::Io(std::io::Error::other(e.to_string())))?;
    if rows == 0 {
        return Err(invalid("the file has no data rows"));
    }
    Ok(Converted { rows, schema })
}

pub fn convert(
    format: Format,
    input: &Path,
    output: &Path,
    scratch: &Path,
) -> Result<Converted, ConvertError> {
    match format {
        Format::Csv { delimiter } => csv(input, output, delimiter),
        Format::Ndjson => ndjson(input, output),
        Format::Json => json_array(input, output, scratch),
        Format::Parquet => parquet_file(input, output),
        Format::Xlsx => xlsx(input, output, scratch),
        // Documents are never converted (see `Format::is_document`).
        Format::Pdf | Format::Docx | Format::Png | Format::Jpeg | Format::Markdown => Err(
            ConvertError::Invalid("documents are not converted to tables".into()),
        ),
    }
}

fn csv(input: &Path, output: &Path, delimiter: u8) -> Result<Converted, ConvertError> {
    let mut f = File::open(input)?;
    // Skip a UTF-8 BOM so it does not end up in the first column name.
    let mut bom = [0u8; 3];
    let n = std::io::Read::read(&mut f, &mut bom)?;
    let start = if n == 3 && bom == [0xEF, 0xBB, 0xBF] {
        3
    } else {
        0
    };
    f.seek(SeekFrom::Start(start))?;
    let fmt = arrow::csv::reader::Format::default()
        .with_header(true)
        .with_delimiter(delimiter);
    let (raw, _) = fmt
        .infer_schema(BufReader::new(&mut f), Some(INFER_ROWS))
        .map_err(|_| invalid("could not parse the CSV file (check that every row has the same number of columns as the header)"))?;
    let schema = Arc::new(normalize_schema(&raw)?);
    f.seek(SeekFrom::Start(start))?;
    let reader = arrow::csv::ReaderBuilder::new(Arc::new(raw))
        .with_format(fmt)
        .with_batch_size(BATCH_ROWS)
        .build(BufReader::new(f))
        .map_err(|_| invalid("could not read the CSV file"))?;
    write_all(output, schema, reader, "CSV file")
}

fn ndjson(input: &Path, output: &Path) -> Result<Converted, ConvertError> {
    let mut r = BufReader::new(File::open(input)?);
    let (raw, _) = arrow::json::reader::infer_json_schema_from_seekable(&mut r, Some(INFER_ROWS))
        .map_err(|_| {
        invalid("could not read the JSON records (each line must be one JSON object)")
    })?;
    let schema = Arc::new(normalize_schema(&raw)?);
    r.seek(SeekFrom::Start(0))?;
    let reader = arrow::json::ReaderBuilder::new(Arc::new(raw))
        .with_batch_size(BATCH_ROWS)
        .build(r)
        .map_err(|_| invalid("could not read the JSON records"))?;
    write_all(output, schema, reader, "JSON file")
}

/// `[ {...}, {...} ]` or a single `{...}` → NDJSON scratch file → `ndjson`.
fn json_array(input: &Path, output: &Path, scratch: &Path) -> Result<Converted, ConvertError> {
    if std::fs::metadata(input)?.len() > MAX_JSON_ARRAY_BYTES {
        return Err(invalid(format!(
            "JSON array files larger than {} MiB are not supported; use NDJSON (one object per line)",
            MAX_JSON_ARRAY_BYTES / 1024 / 1024
        )));
    }
    let value: serde_json::Value = serde_json::from_reader(BufReader::new(File::open(input)?))
        .map_err(|e| {
            invalid(format!(
                "the file is not valid JSON (line {}, column {})",
                e.line(),
                e.column()
            ))
        })?;
    let items = match value {
        serde_json::Value::Array(v) => v,
        obj @ serde_json::Value::Object(_) => vec![obj],
        _ => {
            return Err(invalid(
                "JSON must be an array of objects or a single object",
            ));
        }
    };
    let tmp = scratch.join("records.ndjson");
    let mut w = BufWriter::new(File::create(&tmp)?);
    for (i, item) in items.iter().enumerate() {
        if !item.is_object() {
            return Err(invalid(format!(
                "JSON array item {} is not an object",
                i + 1
            )));
        }
        serde_json::to_writer(&mut w, item)
            .map_err(|e| ConvertError::Io(std::io::Error::other(e)))?;
        w.write_all(b"\n")?;
    }
    w.flush()?;
    drop(w);
    ndjson(&tmp, output)
}

fn parquet_file(input: &Path, output: &Path) -> Result<Converted, ConvertError> {
    let b = ParquetRecordBatchReaderBuilder::try_new(File::open(input)?)
        .map_err(|_| invalid("the Parquet file is corrupt or unsupported"))?;
    let raw = b.schema().clone();
    let schema = Arc::new(normalize_schema(&raw)?);
    let reader = b
        .with_batch_size(BATCH_ROWS)
        .build()
        .map_err(|_| invalid("the Parquet file could not be read"))?;
    write_all(output, schema, reader, "Parquet file")
}

/// First worksheet → CSV scratch file (header = first row) → `csv`.
fn xlsx(input: &Path, output: &Path, scratch: &Path) -> Result<Converted, ConvertError> {
    use calamine::{Data, Reader};
    let mut wb = calamine::open_workbook_auto(input)
        .map_err(|_| invalid("the Excel file is corrupt or password-protected"))?;
    let range = wb
        .worksheet_range_at(0)
        .ok_or_else(|| invalid("the Excel file has no worksheets"))?
        .map_err(|_| invalid("the first worksheet could not be read"))?;
    let tmp = scratch.join("sheet1.csv");
    let mut w = BufWriter::new(File::create(&tmp)?);
    for row in range.rows() {
        let cells: Vec<String> = row
            .iter()
            .map(|c| match c {
                Data::Empty | Data::Error(_) => String::new(),
                Data::String(s) => s.clone(),
                Data::Float(f) => {
                    if f.fract() == 0.0 && f.abs() < 1e15 {
                        format!("{}", *f as i64)
                    } else {
                        f.to_string()
                    }
                }
                Data::Int(i) => i.to_string(),
                Data::Bool(b) => b.to_string(),
                Data::DateTime(d) => d
                    .as_datetime()
                    .map(|t| t.format("%Y-%m-%dT%H:%M:%S").to_string())
                    .unwrap_or_default(),
                Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
                #[allow(unreachable_patterns)]
                _ => String::new(),
            })
            .map(|s| {
                if s.contains([',', '"', '\n', '\r']) {
                    format!("\"{}\"", s.replace('"', "\"\""))
                } else {
                    s
                }
            })
            .collect();
        writeln!(w, "{}", cells.join(","))?;
    }
    w.flush()?;
    drop(w);
    csv(&tmp, output, b',')
}

/// Schema as stored on the dataset file: `[{name, type, nullable}]`.
pub fn schema_json(schema: &Schema) -> serde_json::Value {
    serde_json::Value::Array(
        schema
            .fields()
            .iter()
            .map(|f| serde_json::json!({ "name": f.name(), "type": f.data_type().to_string(), "nullable": f.is_nullable() }))
            .collect(),
    )
}
