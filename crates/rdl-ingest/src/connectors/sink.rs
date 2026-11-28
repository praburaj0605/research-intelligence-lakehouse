//! Rows from any connector → Arrow batches → one Parquet file, with row and
//! byte limits. Column types are mapped by each driver to a small set the
//! ingestion pipeline and Iceberg both handle.

use super::ConnectorError;
use arrow::array::{
    ArrayRef, BinaryBuilder, BooleanBuilder, Date32Builder, Float64Builder, Int64Builder,
    StringBuilder, TimestampMicrosecondBuilder,
};
use arrow::datatypes::{DataType, Field, Schema, SchemaRef, TimeUnit};
use arrow::record_batch::RecordBatch;
use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use parquet::arrow::ArrowWriter;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::Arc;

const BATCH_ROWS: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Int,
    Float,
    /// Text, and anything without an exact Arrow match (decimals, UUIDs, JSON, times).
    Text,
    Date,
    Timestamp,
    TimestampTz,
    Bytes,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(String),
    Date(NaiveDate),
    Timestamp(NaiveDateTime),
    TimestampTz(DateTime<Utc>),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub kind: Kind,
}

enum Builder {
    Bool(BooleanBuilder),
    Int(Int64Builder),
    Float(Float64Builder),
    Text(StringBuilder),
    Date(Date32Builder),
    Ts(TimestampMicrosecondBuilder),
    TsTz(TimestampMicrosecondBuilder),
    Bytes(BinaryBuilder),
}

fn epoch() -> NaiveDate {
    NaiveDate::from_ymd_opt(1970, 1, 1).expect("valid date")
}

impl Builder {
    fn new(k: Kind) -> Self {
        match k {
            Kind::Bool => Self::Bool(BooleanBuilder::new()),
            Kind::Int => Self::Int(Int64Builder::new()),
            Kind::Float => Self::Float(Float64Builder::new()),
            Kind::Text => Self::Text(StringBuilder::new()),
            Kind::Date => Self::Date(Date32Builder::new()),
            Kind::Timestamp => Self::Ts(TimestampMicrosecondBuilder::new()),
            Kind::TimestampTz => {
                Self::TsTz(TimestampMicrosecondBuilder::new().with_timezone("+00:00"))
            }
            Kind::Bytes => Self::Bytes(BinaryBuilder::new()),
        }
    }

    fn push(&mut self, v: Value, col: &str) -> Result<(), ConnectorError> {
        let mismatch =
            |v: &Value| ConnectorError::Source(format!("column {col}: unexpected value {v:?}"));
        match (self, v) {
            (Self::Bool(b), Value::Null) => b.append_null(),
            (Self::Int(b), Value::Null) => b.append_null(),
            (Self::Float(b), Value::Null) => b.append_null(),
            (Self::Text(b), Value::Null) => b.append_null(),
            (Self::Date(b), Value::Null) => b.append_null(),
            (Self::Ts(b) | Self::TsTz(b), Value::Null) => b.append_null(),
            (Self::Bytes(b), Value::Null) => b.append_null(),
            (Self::Bool(b), Value::Bool(x)) => b.append_value(x),
            (Self::Int(b), Value::Int(x)) => b.append_value(x),
            (Self::Float(b), Value::Float(x)) => b.append_value(x),
            (Self::Float(b), Value::Int(x)) => b.append_value(x as f64),
            (Self::Text(b), Value::Text(x)) => b.append_value(x),
            (Self::Text(b), v) => b.append_value(match v {
                Value::Bool(x) => x.to_string(),
                Value::Int(x) => x.to_string(),
                Value::Float(x) => x.to_string(),
                Value::Date(x) => x.to_string(),
                Value::Timestamp(x) => x.to_string(),
                Value::TimestampTz(x) => x.to_rfc3339(),
                Value::Bytes(x) => String::from_utf8_lossy(&x).into_owned(),
                Value::Null | Value::Text(_) => unreachable!("handled above"),
            }),
            (Self::Date(b), Value::Date(x)) => b.append_value((x - epoch()).num_days() as i32),
            (Self::Ts(b), Value::Timestamp(x)) => b.append_value(x.and_utc().timestamp_micros()),
            (Self::TsTz(b), Value::TimestampTz(x)) => b.append_value(x.timestamp_micros()),
            (Self::TsTz(b), Value::Timestamp(x)) => b.append_value(x.and_utc().timestamp_micros()),
            (Self::Bytes(b), Value::Bytes(x)) => b.append_value(x),
            (_, v) => return Err(mismatch(&v)),
        }
        Ok(())
    }

    fn finish(&mut self) -> ArrayRef {
        match self {
            Self::Bool(b) => Arc::new(b.finish()),
            Self::Int(b) => Arc::new(b.finish()),
            Self::Float(b) => Arc::new(b.finish()),
            Self::Text(b) => Arc::new(b.finish()),
            Self::Date(b) => Arc::new(b.finish()),
            Self::Ts(b) | Self::TsTz(b) => Arc::new(b.finish()),
            Self::Bytes(b) => Arc::new(b.finish()),
        }
    }
}

fn data_type(k: Kind) -> DataType {
    match k {
        Kind::Bool => DataType::Boolean,
        Kind::Int => DataType::Int64,
        Kind::Float => DataType::Float64,
        Kind::Text => DataType::Utf8,
        Kind::Date => DataType::Date32,
        Kind::Timestamp => DataType::Timestamp(TimeUnit::Microsecond, None),
        Kind::TimestampTz => DataType::Timestamp(TimeUnit::Microsecond, Some("+00:00".into())),
        Kind::Bytes => DataType::Binary,
    }
}

pub struct Sink {
    columns: Vec<Column>,
    schema: SchemaRef,
    builders: Vec<Builder>,
    writer: ArrowWriter<BufWriter<File>>,
    pending: usize,
    rows: u64,
    max_rows: u64,
    max_bytes: u64,
}

impl Sink {
    pub fn create(
        path: &Path,
        columns: Vec<Column>,
        max_rows: u64,
        max_bytes: u64,
    ) -> Result<Self, ConnectorError> {
        if columns.is_empty() {
            return Err(ConnectorError::Source("the table has no columns".into()));
        }
        let schema: SchemaRef = Arc::new(Schema::new(
            columns
                .iter()
                .map(|c| Field::new(&c.name, data_type(c.kind), true))
                .collect::<Vec<_>>(),
        ));
        let props = WriterProperties::builder()
            .set_compression(Compression::ZSTD(ZstdLevel::try_new(3).map_err(io)?))
            .set_created_by(format!("rdl-connectors {}", env!("CARGO_PKG_VERSION")))
            .build();
        let writer = ArrowWriter::try_new(
            BufWriter::new(File::create(path).map_err(io)?),
            schema.clone(),
            Some(props),
        )
        .map_err(io)?;
        let builders = columns.iter().map(|c| Builder::new(c.kind)).collect();
        Ok(Self {
            columns,
            schema,
            builders,
            writer,
            pending: 0,
            rows: 0,
            max_rows,
            max_bytes,
        })
    }

    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    pub fn push_row(&mut self, row: Vec<Value>) -> Result<(), ConnectorError> {
        if self.rows >= self.max_rows {
            return Err(ConnectorError::TooLarge(format!(
                "The table has more than {} rows, this deployment's limit for one import. Use an incremental import.",
                self.max_rows
            )));
        }
        for ((b, v), c) in self.builders.iter_mut().zip(row).zip(&self.columns) {
            b.push(v, &c.name)?;
        }
        self.pending += 1;
        self.rows += 1;
        if self.pending >= BATCH_ROWS {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), ConnectorError> {
        if self.pending == 0 {
            return Ok(());
        }
        let arrays: Vec<ArrayRef> = self.builders.iter_mut().map(Builder::finish).collect();
        let batch = RecordBatch::try_new(self.schema.clone(), arrays).map_err(io)?;
        self.writer.write(&batch).map_err(io)?;
        self.pending = 0;
        let size = self.writer.bytes_written() as u64 + self.writer.in_progress_size() as u64;
        if size > self.max_bytes {
            return Err(ConnectorError::TooLarge(format!(
                "The table is larger than {} MB, this deployment's limit for one import. Use an incremental import.",
                self.max_bytes / (1024 * 1024)
            )));
        }
        Ok(())
    }

    /// Close the file; returns the number of rows written.
    pub fn finish(mut self) -> Result<u64, ConnectorError> {
        self.flush()?;
        self.writer.close().map_err(io)?;
        Ok(self.rows)
    }
}

fn io(e: impl std::fmt::Display) -> ConnectorError {
    ConnectorError::Io(e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arrow::array::{Array, AsArray};
    use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;

    #[test]
    fn writes_typed_parquet_and_enforces_limits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.parquet");
        let cols = vec![
            Column {
                name: "id".into(),
                kind: Kind::Int,
            },
            Column {
                name: "score".into(),
                kind: Kind::Float,
            },
            Column {
                name: "name".into(),
                kind: Kind::Text,
            },
            Column {
                name: "born".into(),
                kind: Kind::Date,
            },
            Column {
                name: "seen".into(),
                kind: Kind::TimestampTz,
            },
            Column {
                name: "ok".into(),
                kind: Kind::Bool,
            },
        ];
        let mut s = Sink::create(&path, cols, 20_000, 1 << 30).unwrap();
        let day = NaiveDate::from_ymd_opt(2001, 2, 3).unwrap();
        for i in 0..10_000 {
            s.push_row(vec![
                Value::Int(i),
                if i % 7 == 0 {
                    Value::Null
                } else {
                    Value::Int(i * 2)
                },
                Value::Text(format!("n{i}")),
                Value::Date(day),
                Value::TimestampTz(day.and_hms_opt(4, 5, 6).unwrap().and_utc()),
                Value::Bool(i % 2 == 0),
            ])
            .unwrap();
        }
        assert_eq!(s.finish().unwrap(), 10_000);
        let r = ParquetRecordBatchReaderBuilder::try_new(File::open(&path).unwrap()).unwrap();
        let schema = r.schema().clone();
        assert_eq!(schema.field(0).data_type(), &DataType::Int64);
        assert_eq!(
            schema.field(4).data_type(),
            &DataType::Timestamp(TimeUnit::Microsecond, Some("+00:00".into()))
        );
        let batches: Vec<_> = r.build().unwrap().map(Result::unwrap).collect();
        assert_eq!(
            batches.iter().map(RecordBatch::num_rows).sum::<usize>(),
            10_000
        );
        let score = batches[0]
            .column(1)
            .as_primitive::<arrow::datatypes::Float64Type>();
        assert!(score.is_null(0));
        assert_eq!(score.value(1), 2.0);

        let mut s = Sink::create(
            &dir.path().join("u.parquet"),
            vec![Column {
                name: "x".into(),
                kind: Kind::Int,
            }],
            3,
            1 << 30,
        )
        .unwrap();
        for i in 0..3 {
            s.push_row(vec![Value::Int(i)]).unwrap();
        }
        assert!(matches!(
            s.push_row(vec![Value::Int(9)]),
            Err(ConnectorError::TooLarge(_))
        ));

        let mut s = Sink::create(
            &dir.path().join("v.parquet"),
            vec![Column {
                name: "x".into(),
                kind: Kind::Int,
            }],
            10,
            1 << 30,
        )
        .unwrap();
        assert!(matches!(
            s.push_row(vec![Value::Text("a".into())]),
            Err(ConnectorError::Source(_))
        ));
    }
}
