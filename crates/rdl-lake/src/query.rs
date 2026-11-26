//! Read-only SQL over a project's tables (US-6.3; design TD-020).
//!
//! Every query gets a fresh DataFusion context containing only the tables
//! the caller was authorized for, each pinned to its registered snapshot.
//! The catalog itself is never registered (it exposes every namespace).
//!
//! Layers, each sufficient on its own for writes:
//! 1. AST policy: exactly one statement, and it must be a query (`SELECT`/`WITH`/`VALUES`).
//! 2. `SQLOptions`: DDL, DML and statements (`SET`, …) disabled.
//! 3. Read-only providers (`IcebergStaticTableProvider` refuses writes).
//!
//! Limits: memory pool per query (no spill files), deadline, row cap.

use crate::Lake;
use datafusion::arrow::array::{Array, ArrayRef, AsArray, RecordBatch};
use datafusion::arrow::datatypes::DataType;
use datafusion::arrow::util::display::{ArrayFormatter, FormatOptions};
use datafusion::catalog::{
    CatalogProvider, MemoryCatalogProvider, MemorySchemaProvider, SchemaProvider,
};
use datafusion::error::DataFusionError;
use datafusion::execution::disk_manager::{DiskManagerBuilder, DiskManagerMode};
use datafusion::execution::memory_pool::GreedyMemoryPool;
use datafusion::execution::runtime_env::RuntimeEnvBuilder;
use datafusion::prelude::{SQLOptions, SessionConfig, SessionContext};
use datafusion::sql::sqlparser::ast::Statement;
use datafusion::sql::sqlparser::dialect::GenericDialect;
use datafusion::sql::sqlparser::parser::Parser;
use futures::StreamExt;
use iceberg::TableIdent;
use iceberg_datafusion::IcebergStaticTableProvider;
use serde::Serialize;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Maximum SQL text accepted (bytes).
pub const MAX_SQL_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct QueryLimits {
    pub max_memory_bytes: usize,
    pub timeout: Duration,
    pub max_rows: usize,
}

impl Default for QueryLimits {
    fn default() -> Self {
        Self {
            max_memory_bytes: 256 << 20,
            timeout: Duration::from_secs(30),
            max_rows: 10_000,
        }
    }
}

/// A table the caller may query, as `data.<alias>` (or just `<alias>`).
#[derive(Debug, Clone)]
pub struct QueryTable {
    pub alias: String,
    pub ident: TableIdent,
    pub snapshot_id: i64,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct ResultColumn {
    pub name: String,
    /// Arrow type name, e.g. `Int64`, `Utf8`, `Timestamp(µs, "+00:00")`.
    pub data_type: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct QueryResult {
    pub columns: Vec<ResultColumn>,
    /// Row-major values. 64-bit integers and decimals are strings (exact in
    /// browsers); non-finite floats are strings; nested values are text.
    pub rows: Vec<Vec<serde_json::Value>>,
    /// True when more rows existed than `max_rows`.
    pub truncated: bool,
    pub elapsed_ms: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum QueryError {
    /// The SQL is not allowed or not valid for these tables (caller's fault).
    #[error("{0}")]
    Rejected(String),
    /// Write or DDL attempt, multiple statements, or other policy breach.
    #[error("{0}")]
    Forbidden(String),
    #[error("the query needs more memory than its limit allows")]
    MemoryLimit,
    #[error("the query did not finish within its time limit")]
    Timeout,
    /// Catalog or storage trouble.
    #[error("the query could not be run: {0}")]
    Internal(String),
}

/// Check the SQL text before planning: one statement, and it must be a query.
pub fn check_sql(sql: &str) -> Result<(), QueryError> {
    if sql.len() > MAX_SQL_BYTES {
        return Err(QueryError::Rejected(format!(
            "the query is longer than {MAX_SQL_BYTES} bytes"
        )));
    }
    let statements = Parser::parse_sql(&GenericDialect {}, sql)
        .map_err(|e| QueryError::Rejected(format!("the query could not be parsed: {e}")))?;
    match statements.as_slice() {
        [] => Err(QueryError::Rejected("the query is empty".into())),
        [Statement::Query(_)] => Ok(()),
        [_] => Err(QueryError::Forbidden(
            "only read-only queries (SELECT, WITH, VALUES) are allowed".into(),
        )),
        _ => Err(QueryError::Forbidden("send one statement at a time".into())),
    }
}

fn read_only() -> SQLOptions {
    SQLOptions::new()
        .with_allow_ddl(false)
        .with_allow_dml(false)
        .with_allow_statements(false)
}

impl Lake {
    /// Run a read-only query over exactly `tables`.
    pub async fn query(
        &self,
        tables: &[QueryTable],
        sql: &str,
        limits: QueryLimits,
    ) -> Result<QueryResult, QueryError> {
        check_sql(sql)?;
        let started = Instant::now();
        let run = async {
            let ctx = self.query_context(tables, limits).await?;
            let df = ctx
                .sql_with_options(sql, read_only())
                .await
                .map_err(classify)?;
            let df = df.limit(0, Some(limits.max_rows + 1)).map_err(classify)?;
            let schema = df.schema().as_arrow().clone();
            let mut stream = df.execute_stream().await.map_err(classify)?;
            // The plan stops at max_rows + 1, so the extra row only signals truncation.
            let mut rows = Vec::new();
            while let Some(batch) = stream.next().await {
                let batch = batch.map_err(classify)?;
                let take = (limits.max_rows + 1 - rows.len()).min(batch.num_rows());
                rows.extend(to_rows(&batch, take)?);
                if rows.len() > limits.max_rows {
                    break;
                }
            }
            let truncated = rows.len() > limits.max_rows;
            rows.truncate(limits.max_rows);
            let columns = schema
                .fields()
                .iter()
                .map(|f| ResultColumn {
                    name: f.name().clone(),
                    data_type: f.data_type().to_string(),
                })
                .collect();
            Ok::<_, QueryError>((columns, rows, truncated))
        };
        let (columns, rows, truncated) = tokio::time::timeout(limits.timeout, run)
            .await
            .map_err(|_| QueryError::Timeout)??;
        Ok(QueryResult {
            columns,
            rows,
            truncated,
            elapsed_ms: started.elapsed().as_millis() as u64,
        })
    }

    /// Run a query and write every result row (up to `limits.max_rows`) to
    /// a Parquet file at `out` (background runs, US-6.4).
    pub async fn query_to_parquet(
        &self,
        tables: &[QueryTable],
        sql: &str,
        limits: QueryLimits,
        out: &std::path::Path,
    ) -> Result<StoredResult, QueryError> {
        check_sql(sql)?;
        let started = Instant::now();
        let run = async {
            let ctx = self.query_context(tables, limits).await?;
            let df = ctx
                .sql_with_options(sql, read_only())
                .await
                .map_err(classify)?;
            let df = df.limit(0, Some(limits.max_rows + 1)).map_err(classify)?;
            let schema = Arc::new(df.schema().as_arrow().clone());
            let mut stream = df.execute_stream().await.map_err(classify)?;
            let file =
                std::fs::File::create(out).map_err(|e| QueryError::Internal(e.to_string()))?;
            let props = datafusion::parquet::file::properties::WriterProperties::builder()
                .set_compression(datafusion::parquet::basic::Compression::ZSTD(
                    Default::default(),
                ))
                .build();
            let mut w =
                datafusion::parquet::arrow::ArrowWriter::try_new(file, schema.clone(), Some(props))
                    .map_err(|e| QueryError::Internal(e.to_string()))?;
            let mut rows = 0usize;
            let mut truncated = false;
            while let Some(batch) = stream.next().await {
                let batch = batch.map_err(classify)?;
                let take = (limits.max_rows - rows).min(batch.num_rows());
                if take < batch.num_rows() {
                    truncated = true;
                }
                if take > 0 {
                    w.write(&batch.slice(0, take))
                        .map_err(|e| QueryError::Internal(e.to_string()))?;
                    rows += take;
                }
                if truncated {
                    break;
                }
            }
            w.close().map_err(|e| QueryError::Internal(e.to_string()))?;
            let columns = schema
                .fields()
                .iter()
                .map(|f| ResultColumn {
                    name: f.name().clone(),
                    data_type: f.data_type().to_string(),
                })
                .collect();
            Ok::<_, QueryError>(StoredResult {
                columns,
                rows: rows as u64,
                truncated,
                elapsed_ms: 0,
            })
        };
        let mut r = tokio::time::timeout(limits.timeout, run)
            .await
            .map_err(|_| QueryError::Timeout)??;
        r.elapsed_ms = started.elapsed().as_millis() as u64;
        Ok(r)
    }

    /// The logical and physical plan of a query, without running it.
    pub async fn explain(
        &self,
        tables: &[QueryTable],
        sql: &str,
        limits: QueryLimits,
    ) -> Result<String, QueryError> {
        check_sql(sql)?;
        let ctx = self.query_context(tables, limits).await?;
        let df = ctx
            .sql_with_options(sql, read_only())
            .await
            .map_err(classify)?;
        let plan = df
            .explain(false, false)
            .map_err(classify)?
            .collect()
            .await
            .map_err(classify)?;
        let mut out = String::new();
        for b in &plan {
            let kinds = b.column(0).as_string::<i32>();
            let plans = b.column(1).as_string::<i32>();
            for i in 0..b.num_rows() {
                out.push_str(&format!("{}:\n{}\n\n", kinds.value(i), plans.value(i)));
            }
        }
        Ok(out.trim_end().to_string())
    }

    async fn query_context(
        &self,
        tables: &[QueryTable],
        limits: QueryLimits,
    ) -> Result<SessionContext, QueryError> {
        let runtime = RuntimeEnvBuilder::new()
            .with_memory_pool(Arc::new(GreedyMemoryPool::new(limits.max_memory_bytes)))
            .with_disk_manager_builder(
                DiskManagerBuilder::default().with_mode(DiskManagerMode::Disabled),
            )
            .build_arc()
            .map_err(|e| QueryError::Internal(e.to_string()))?;
        let config = SessionConfig::new()
            .with_default_catalog_and_schema("lake", "data")
            .with_create_default_catalog_and_schema(false)
            .with_information_schema(false)
            .with_target_partitions(4);
        let ctx = SessionContext::new_with_config_rt(config, runtime);
        let schema = Arc::new(MemorySchemaProvider::new());
        for t in tables {
            let table = self.catalog().load_table(&t.ident).await.map_err(|e| {
                QueryError::Internal(format!("could not load table {}: {e}", t.alias))
            })?;
            let provider =
                IcebergStaticTableProvider::try_new_from_table_snapshot(table, t.snapshot_id)
                    .await
                    .map_err(|e| {
                        QueryError::Internal(format!("could not open table {}: {e}", t.alias))
                    })?;
            schema
                .register_table(t.alias.clone(), Arc::new(provider))
                .map_err(|e| QueryError::Internal(e.to_string()))?;
        }
        let catalog = Arc::new(MemoryCatalogProvider::new());
        catalog
            .register_schema("data", schema)
            .map_err(|e| QueryError::Internal(e.to_string()))?;
        ctx.register_catalog("lake", catalog);
        Ok(ctx)
    }
}

/// A result written to Parquet by [`Lake::query_to_parquet`].
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StoredResult {
    pub columns: Vec<ResultColumn>,
    pub rows: u64,
    pub truncated: bool,
    pub elapsed_ms: u64,
}

fn reader(
    path: &std::path::Path,
) -> Result<
    datafusion::parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder<std::fs::File>,
    QueryError,
> {
    let f = std::fs::File::open(path).map_err(|e| QueryError::Internal(e.to_string()))?;
    datafusion::parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(f)
        .map_err(|e| QueryError::Internal(e.to_string()))
}

/// Read rows `offset..offset+limit` of a stored result as JSON values.
pub fn read_result_page(
    path: &std::path::Path,
    offset: usize,
    limit: usize,
) -> Result<Vec<Vec<serde_json::Value>>, QueryError> {
    let r = reader(path)?
        .with_offset(offset)
        .with_limit(limit)
        .with_batch_size(1024)
        .build()
        .map_err(|e| QueryError::Internal(e.to_string()))?;
    let mut rows = Vec::new();
    for batch in r {
        let batch = batch.map_err(|e| QueryError::Internal(e.to_string()))?;
        rows.extend(to_rows(&batch, batch.num_rows())?);
    }
    Ok(rows)
}

/// Write a stored result as CSV (header row first).
pub fn write_result_csv(
    path: &std::path::Path,
    out: impl std::io::Write,
) -> Result<(), QueryError> {
    let r = reader(path)?
        .with_batch_size(8192)
        .build()
        .map_err(|e| QueryError::Internal(e.to_string()))?;
    let mut w = datafusion::arrow::csv::WriterBuilder::new()
        .with_header(true)
        .build(out);
    for batch in r {
        let batch = batch.map_err(|e| QueryError::Internal(e.to_string()))?;
        w.write(&batch)
            .map_err(|e| QueryError::Internal(e.to_string()))?;
    }
    Ok(())
}

fn classify(e: DataFusionError) -> QueryError {
    match e.find_root() {
        DataFusionError::ResourcesExhausted(_) => QueryError::MemoryLimit,
        DataFusionError::Plan(m) | DataFusionError::SQL(_, Some(m)) => {
            QueryError::Rejected(first_line(m))
        }
        DataFusionError::SchemaError(..)
        | DataFusionError::NotImplemented(_)
        | DataFusionError::SQL(..) => QueryError::Rejected(first_line(&e.find_root().to_string())),
        DataFusionError::Execution(m) => QueryError::Rejected(first_line(m)),
        other => {
            let m = other.to_string();
            // SQLOptions refusals arrive as plan errors in some paths.
            if m.contains("not supported")
                && (m.contains("DDL") || m.contains("DML") || m.contains("Statement"))
            {
                QueryError::Forbidden(first_line(&m))
            } else {
                QueryError::Internal(first_line(&m))
            }
        }
    }
}

fn first_line(m: &str) -> String {
    m.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(500)
        .collect()
}

fn to_rows(batch: &RecordBatch, take: usize) -> Result<Vec<Vec<serde_json::Value>>, QueryError> {
    let opts = FormatOptions::default();
    let columns: Vec<(&ArrayRef, ArrayFormatter<'_>)> = batch
        .columns()
        .iter()
        .map(|c| ArrayFormatter::try_new(c.as_ref(), &opts).map(|f| (c, f)))
        .collect::<Result<_, _>>()
        .map_err(|e| QueryError::Internal(e.to_string()))?;
    Ok((0..take)
        .map(|i| columns.iter().map(|(c, f)| value(c, f, i)).collect())
        .collect())
}

fn value(col: &ArrayRef, f: &ArrayFormatter<'_>, i: usize) -> serde_json::Value {
    use datafusion::arrow::datatypes as t;
    use serde_json::Value;
    if col.is_null(i) {
        return Value::Null;
    }
    match col.data_type() {
        DataType::Boolean => Value::Bool(col.as_boolean().value(i)),
        DataType::Int8 => col.as_primitive::<t::Int8Type>().value(i).into(),
        DataType::Int16 => col.as_primitive::<t::Int16Type>().value(i).into(),
        DataType::Int32 => col.as_primitive::<t::Int32Type>().value(i).into(),
        DataType::UInt8 => col.as_primitive::<t::UInt8Type>().value(i).into(),
        DataType::UInt16 => col.as_primitive::<t::UInt16Type>().value(i).into(),
        DataType::UInt32 => col.as_primitive::<t::UInt32Type>().value(i).into(),
        DataType::Float32 | DataType::Float64 => {
            let v = match col.data_type() {
                DataType::Float32 => col.as_primitive::<t::Float32Type>().value(i) as f64,
                _ => col.as_primitive::<t::Float64Type>().value(i),
            };
            serde_json::Number::from_f64(v)
                .map(Value::Number)
                .unwrap_or_else(|| Value::String(v.to_string()))
        }
        // Int64/UInt64/decimals, dates, timestamps, strings, nested: exact text.
        _ => Value::String(f.value(i).to_string()),
    }
}
