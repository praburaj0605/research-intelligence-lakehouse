//! Parquet and Delta Lake folders in object storage (EN-2.2, TD-057).
//!
//! A *table* is a folder under the connection's prefix holding `.parquet`
//! files (a Hive-style dataset; `key=value` folders become columns) or a
//! `_delta_log` (a Delta table: the log is replayed, JSON commits and a
//! single-file checkpoint, to find the live files; partition values become
//! columns). Tables are copied in whole into one Parquet file. Delta tables
//! that need reader features this code does not implement (deletion vectors,
//! column mapping, ...) are refused rather than read wrongly.

use super::safety::Policy;
use super::{ConnectorError, Exported, Limits, Source, SourceTable, Tls};
use arrow::array::{ArrayRef, RecordBatch, StringArray, new_null_array};
use arrow::datatypes::{DataType, Field, Schema, SchemaRef};
use bytes::Bytes;
use futures::TryStreamExt;
use object_store::path::Path as ObjPath;
use object_store::{ObjectStore, ObjectStoreExt};
use parquet::arrow::ArrowWriter;
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use parquet::basic::{Compression, ZstdLevel};
use parquet::file::properties::WriterProperties;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

/// Folders looked at when listing, and files in one table.
const MAX_FOLDERS: usize = 500;
const MAX_FILES: usize = 10_000;
/// Delta reader features this reader implements (none beyond the basics).
const SUPPORTED_READER_FEATURES: [&str; 2] = ["timestampNtz", "vacuumProtocolCheck"];

fn src_err(e: impl std::fmt::Display) -> ConnectorError {
    ConnectorError::Source(e.to_string())
}

/// Partition column → value (`None` for a null partition).
type Partitions = BTreeMap<String, Option<String>>;

/// One data file and the partition values it carries.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DataFile {
    pub path: ObjPath,
    pub partitions: BTreeMap<String, Option<String>>,
}

/// The store for a connection, with every host checked against the policy.
pub(crate) async fn store(
    src: &Source,
    policy: &Policy,
) -> Result<Arc<dyn ObjectStore>, ConnectorError> {
    policy
        .check(&src.host, src.port, src.tls == Tls::Disable)
        .await
        .map_err(ConnectorError::NotAllowed)?;
    let options = object_store::ClientOptions::new()
        .with_dns_resolver(Arc::new(PolicyDns(Arc::new(policy.clone()))))
        .with_allow_http(src.tls == Tls::Disable);
    let built: Result<Arc<dyn ObjectStore>, object_store::Error> = match src.kind.as_str() {
        "s3_files" => {
            let scheme = if src.tls == Tls::Disable {
                "http"
            } else {
                "https"
            };
            // `s3.<region>.amazonaws.com` names its region; others (RustFS, MinIO) take the default.
            let region = src
                .host
                .strip_prefix("s3.")
                .and_then(|h| h.strip_suffix(".amazonaws.com"))
                .unwrap_or("us-east-1");
            object_store::aws::AmazonS3Builder::new()
                .with_endpoint(format!("{scheme}://{}:{}", src.host, src.port))
                .with_region(region)
                .with_bucket_name(&src.database)
                .with_access_key_id(&src.username)
                .with_secret_access_key(&src.password)
                .with_virtual_hosted_style_request(false)
                .with_client_options(options)
                .build()
                .map(|s| Arc::new(s) as Arc<dyn ObjectStore>)
        }
        "azure_files" => object_store::azure::MicrosoftAzureBuilder::new()
            .with_account(&src.username)
            .with_container_name(&src.database)
            .with_access_key(&src.password)
            .with_client_options(options)
            .build()
            .map(|s| Arc::new(s) as Arc<dyn ObjectStore>),
        "gcs_files" => object_store::gcp::GoogleCloudStorageBuilder::new()
            .with_bucket_name(&src.database)
            .with_service_account_key(&src.password)
            .with_client_options(options)
            .build()
            .map(|s| Arc::new(s) as Arc<dyn ObjectStore>),
        other => {
            return Err(ConnectorError::Unsupported(format!(
                "{other} is not a file connection."
            )));
        }
    };
    built.map_err(|e| ConnectorError::Connect(format!("Could not open the storage: {e}")))
}

/// Resolves every host through the connector policy.
#[derive(Debug)]
struct PolicyDns(Arc<Policy>);

impl object_store::client::DnsResolver for PolicyDns {
    fn resolve(&self, host: &str) -> object_store::client::DnsFuture {
        let (policy, host) = (self.0.clone(), host.to_string());
        Box::pin(async move {
            let addrs = policy
                .check(&host, 443, false)
                .await
                .map_err(|e| -> object_store::client::DnsError { e.into() })?;
            Ok(addrs.into_iter().map(|a| a.ip()).collect())
        })
    }
}

/// The prefix as an object path (`/data/x/` → `data/x`).
fn prefix(src: &Source) -> ObjPath {
    ObjPath::from(src.path.trim_matches('/'))
}

/// Tables under the prefix: `delta.<folder>` or `parquet.<folder>` (schema = format).
pub(crate) async fn list(
    store: &dyn ObjectStore,
    root: &ObjPath,
) -> Result<Vec<SourceTable>, ConnectorError> {
    let mut out = Vec::new();
    let mut folders = vec![root.clone()];
    let top = store
        .list_with_delimiter(Some(root))
        .await
        .map_err(src_err)?;
    folders.extend(top.common_prefixes.into_iter().take(MAX_FOLDERS));
    for folder in folders {
        let name = folder
            .as_ref()
            .strip_prefix(root.as_ref())
            .unwrap_or("")
            .trim_start_matches('/');
        let name = if name.is_empty() { "." } else { name };
        let here = store
            .list_with_delimiter(Some(&folder))
            .await
            .map_err(src_err)?;
        let is_root = folder == *root;
        let direct = here
            .objects
            .iter()
            .any(|m| m.location.as_ref().ends_with(".parquet"));
        let format = if here
            .common_prefixes
            .iter()
            .any(|p| p.filename() == Some("_delta_log"))
        {
            "delta"
        } else if (is_root && direct) || (!is_root && contains_parquet(store, &folder).await?) {
            "parquet"
        } else {
            continue;
        };
        out.push(SourceTable {
            schema: format.into(),
            name: name.into(),
            columns: vec![],
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

async fn contains_parquet(
    store: &dyn ObjectStore,
    folder: &ObjPath,
) -> Result<bool, ConnectorError> {
    let mut s = store.list(Some(folder));
    let mut seen = 0;
    while let Some(m) = s.try_next().await.map_err(src_err)? {
        if m.location.as_ref().ends_with(".parquet")
            && !m.location.as_ref().contains("/_delta_log/")
        {
            return Ok(true);
        }
        seen += 1;
        if seen > 1000 {
            break;
        }
    }
    Ok(false)
}

/// The folder for a table name, which must stay under the prefix.
fn folder(root: &ObjPath, table: &str) -> Result<ObjPath, ConnectorError> {
    if table == "." {
        return Ok(root.clone());
    }
    let bad = table.is_empty()
        || table
            .split('/')
            .any(|p| p.is_empty() || p == "." || p == "..");
    if bad {
        return Err(ConnectorError::NotFound(format!(
            "{table} is not a folder under this connection."
        )));
    }
    Ok(ObjPath::from(
        format!("{}/{table}", root.as_ref()).trim_start_matches('/'),
    ))
}

/// Parquet files of a Hive-style folder, with `key=value` partitions.
pub(crate) async fn parquet_files(
    store: &dyn ObjectStore,
    dir: &ObjPath,
) -> Result<Vec<DataFile>, ConnectorError> {
    let mut files = Vec::new();
    let mut s = store.list(Some(dir));
    while let Some(m) = s.try_next().await.map_err(src_err)? {
        let rel = m
            .location
            .as_ref()
            .strip_prefix(dir.as_ref())
            .unwrap_or(m.location.as_ref())
            .trim_start_matches('/');
        let hidden = rel
            .split('/')
            .any(|p| p.starts_with('_') || p.starts_with('.'));
        if hidden || !rel.ends_with(".parquet") {
            continue;
        }
        let partitions = rel
            .split('/')
            .filter_map(|seg| seg.split_once('='))
            .map(|(k, v)| {
                (
                    k.to_string(),
                    (v != "__HIVE_DEFAULT_PARTITION__").then(|| v.to_string()),
                )
            })
            .collect();
        files.push(DataFile {
            path: m.location,
            partitions,
        });
        if files.len() > MAX_FILES {
            return Err(ConnectorError::TooLarge(format!(
                "The folder has more than {MAX_FILES} files."
            )));
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    if files.is_empty() {
        return Err(ConnectorError::NotFound(
            "The folder has no Parquet files.".into(),
        ));
    }
    Ok(files)
}

/// Live files of a Delta table, by replaying its log.
pub(crate) async fn delta_files(
    store: &dyn ObjectStore,
    dir: &ObjPath,
) -> Result<Vec<DataFile>, ConnectorError> {
    let log = ObjPath::from(format!("{}/_delta_log", dir.as_ref()).trim_start_matches('/'));
    let mut commits: Vec<(u64, ObjPath)> = Vec::new();
    let mut checkpoints: Vec<(u64, ObjPath)> = Vec::new();
    let mut s = store.list(Some(&log));
    while let Some(m) = s.try_next().await.map_err(src_err)? {
        let Some(name) = m.location.filename() else {
            continue;
        };
        let Some(version) = name.split('.').next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        if name.ends_with(".json") && name.split('.').count() == 2 {
            commits.push((version, m.location));
        } else if name.ends_with(".checkpoint.parquet") {
            checkpoints.push((version, m.location));
        } else if name.contains(".checkpoint.") {
            return Err(ConnectorError::Unsupported(
                "Multi-part or V2 Delta checkpoints are not supported yet.".into(),
            ));
        }
    }
    commits.sort();
    checkpoints.sort();
    let mut live: BTreeMap<String, Partitions> = BTreeMap::new();
    let start = match checkpoints.last() {
        Some((v, path)) => {
            let bytes = store
                .get(path)
                .await
                .map_err(src_err)?
                .bytes()
                .await
                .map_err(src_err)?;
            for (p, parts) in checkpoint_adds(bytes)? {
                live.insert(p, parts);
            }
            v + 1
        }
        None => 0,
    };
    let mut expected = start;
    for (v, path) in commits.into_iter().filter(|(v, _)| *v >= start) {
        if v != expected {
            return Err(ConnectorError::Source(format!(
                "The Delta log is missing version {expected}."
            )));
        }
        expected += 1;
        let text = store
            .get(&path)
            .await
            .map_err(src_err)?
            .bytes()
            .await
            .map_err(src_err)?;
        for line in std::str::from_utf8(&text)
            .map_err(src_err)?
            .lines()
            .filter(|l| !l.trim().is_empty())
        {
            let action: serde_json::Value = serde_json::from_str(line).map_err(src_err)?;
            if let Some(p) = action.get("protocol") {
                check_protocol(p)?;
            } else if let Some(a) = action.get("add") {
                let path = a["path"]
                    .as_str()
                    .ok_or_else(|| src_err("add without a path"))?;
                live.insert(path.to_string(), partitions_of(&a["partitionValues"]));
            } else if let Some(path) = action.get("remove").and_then(|r| r["path"].as_str()) {
                live.remove(path);
            }
        }
    }
    if expected == 0 {
        return Err(ConnectorError::NotFound(
            "The Delta log has no commits.".into(),
        ));
    }
    if live.len() > MAX_FILES {
        return Err(ConnectorError::TooLarge(format!(
            "The table has more than {MAX_FILES} files."
        )));
    }
    live.into_iter()
        .map(|(p, partitions)| {
            if p.contains("://") {
                return Err(ConnectorError::Unsupported(
                    "Delta files outside the table folder are not supported.".into(),
                ));
            }
            let decoded = percent_decode(&p);
            if decoded.split('/').any(|s| s == "..") {
                return Err(ConnectorError::Source(
                    "A Delta file path leaves the table folder.".into(),
                ));
            }
            Ok(DataFile {
                path: ObjPath::from(format!("{}/{decoded}", dir.as_ref()).trim_start_matches('/')),
                partitions,
            })
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

fn partitions_of(v: &serde_json::Value) -> BTreeMap<String, Option<String>> {
    v.as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), v.as_str().map(str::to_string)))
                .collect()
        })
        .unwrap_or_default()
}

fn check_protocol(p: &serde_json::Value) -> Result<(), ConnectorError> {
    let version = p["minReaderVersion"].as_u64().unwrap_or(1);
    if version > 3 {
        return Err(ConnectorError::Unsupported(format!(
            "Delta reader version {version} is not supported."
        )));
    }
    let unsupported: Vec<&str> = p["readerFeatures"]
        .as_array()
        .map(|f| {
            f.iter()
                .filter_map(|x| x.as_str())
                .filter(|f| !SUPPORTED_READER_FEATURES.contains(f))
                .collect()
        })
        .unwrap_or_default();
    if version == 2 {
        // Reader version 2 means column mapping.
        return Err(ConnectorError::Unsupported(
            "Delta tables with column mapping are not supported yet.".into(),
        ));
    }
    if !unsupported.is_empty() {
        return Err(ConnectorError::Unsupported(format!(
            "This Delta table needs reader features that are not supported yet: {}.",
            unsupported.join(", ")
        )));
    }
    Ok(())
}

/// `add` actions (path, partition values) from a single-file checkpoint.
fn checkpoint_adds(bytes: Bytes) -> Result<Vec<(String, Partitions)>, ConnectorError> {
    use arrow::array::{Array, AsArray};
    let reader = ParquetRecordBatchReaderBuilder::try_new(bytes)
        .map_err(src_err)?
        .build()
        .map_err(src_err)?;
    let mut out = Vec::new();
    for batch in reader {
        let batch = batch.map_err(src_err)?;
        if let Some(p) = batch.column_by_name("protocol").map(|c| c.as_struct()) {
            let version = p
                .column_by_name("minReaderVersion")
                .map(|c| c.as_primitive::<arrow::datatypes::Int32Type>());
            let features = p
                .column_by_name("readerFeatures")
                .map(|c| c.as_list::<i32>());
            for i in 0..p.len() {
                if p.is_null(i) {
                    continue;
                }
                let feats: Vec<serde_json::Value> = features
                    .filter(|f| f.is_valid(i))
                    .map(|f| {
                        let v = f.value(i);
                        let v = v.as_string::<i32>();
                        (0..v.len())
                            .map(|j| serde_json::Value::from(v.value(j)))
                            .collect()
                    })
                    .unwrap_or_default();
                check_protocol(&serde_json::json!({
                    "minReaderVersion": version.map(|v| v.value(i)).unwrap_or(1),
                    "readerFeatures": feats,
                }))?;
            }
        }
        let Some(add) = batch.column_by_name("add").map(|c| c.as_struct()) else {
            continue;
        };
        let paths = add
            .column_by_name("path")
            .ok_or_else(|| src_err("checkpoint add without path"))?
            .as_string::<i32>();
        let parts = add.column_by_name("partitionValues").map(|c| c.as_map());
        for i in 0..add.len() {
            if add.is_null(i) {
                continue;
            }
            let mut pv = BTreeMap::new();
            if let Some(m) = parts
                && m.is_valid(i)
            {
                let entry = m.value(i);
                let keys = entry.column(0).as_string::<i32>();
                let vals = entry.column(1).as_string::<i32>();
                for j in 0..entry.len() {
                    pv.insert(
                        keys.value(j).to_string(),
                        vals.is_valid(j).then(|| vals.value(j).to_string()),
                    );
                }
            }
            out.push((paths.value(i).to_string(), pv));
        }
    }
    Ok(out)
}

/// Copy the files into one Parquet file. Columns are the union, in order of
/// first appearance (missing ones are null), then the partition columns as text.
pub(crate) async fn copy(
    store: &dyn ObjectStore,
    files: &[DataFile],
    limits: Limits,
    out: &std::path::Path,
) -> Result<Exported, ConnectorError> {
    let mut data = Vec::with_capacity(files.len());
    let mut fields: Vec<Field> = Vec::new();
    let mut names = HashSet::new();
    let mut fetched = 0u64;
    for f in files {
        let bytes = store
            .get(&f.path)
            .await
            .map_err(src_err)?
            .bytes()
            .await
            .map_err(src_err)?;
        fetched += bytes.len() as u64;
        if fetched > limits.max_bytes.saturating_mul(4) {
            return Err(ConnectorError::TooLarge(format!(
                "The table is larger than {} MB.",
                limits.max_bytes / (1024 * 1024)
            )));
        }
        let b = ParquetRecordBatchReaderBuilder::try_new(bytes.clone()).map_err(src_err)?;
        for field in b.schema().fields() {
            if names.insert(field.name().clone()) {
                fields.push(field.as_ref().clone().with_nullable(true));
            } else if let Some(prev) = fields.iter().find(|x| x.name() == field.name())
                && prev.data_type() != field.data_type()
            {
                return Err(ConnectorError::Source(format!(
                    "Column {} is {} in one file and {} in another.",
                    field.name(),
                    prev.data_type(),
                    field.data_type()
                )));
            }
        }
        data.push(bytes);
    }
    let part_cols: Vec<String> = files
        .iter()
        .flat_map(|f| f.partitions.keys().cloned())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter(|k| !names.contains(k))
        .collect();
    fields.extend(
        part_cols
            .iter()
            .map(|k| Field::new(k, DataType::Utf8, true)),
    );
    let schema: SchemaRef = Arc::new(Schema::new(fields));
    let props = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .build();
    let file = std::fs::File::create(out).map_err(|e| ConnectorError::Io(e.to_string()))?;
    let mut writer = ArrowWriter::try_new(file, schema.clone(), Some(props))
        .map_err(|e| ConnectorError::Io(e.to_string()))?;
    let mut rows = 0u64;
    for (f, bytes) in files.iter().zip(data) {
        let reader = ParquetRecordBatchReaderBuilder::try_new(bytes)
            .map_err(src_err)?
            .with_batch_size(8192)
            .build()
            .map_err(src_err)?;
        for batch in reader {
            let batch = batch.map_err(src_err)?;
            rows += batch.num_rows() as u64;
            if rows > limits.max_rows {
                return Err(ConnectorError::TooLarge(format!(
                    "The table has more than {} rows.",
                    limits.max_rows
                )));
            }
            let columns: Vec<ArrayRef> = schema
                .fields()
                .iter()
                .map(|field| match batch.column_by_name(field.name()) {
                    Some(c) => c.clone(),
                    None => match f.partitions.get(field.name()) {
                        Some(v) => Arc::new(StringArray::from(vec![v.clone(); batch.num_rows()]))
                            as ArrayRef,
                        None => new_null_array(field.data_type(), batch.num_rows()),
                    },
                })
                .collect();
            let aligned = RecordBatch::try_new(schema.clone(), columns).map_err(src_err)?;
            writer
                .write(&aligned)
                .map_err(|e| ConnectorError::Io(e.to_string()))?;
            if writer.bytes_written() as u64 + writer.in_progress_size() as u64 > limits.max_bytes {
                return Err(ConnectorError::TooLarge(format!(
                    "The table is larger than {} MB.",
                    limits.max_bytes / (1024 * 1024)
                )));
            }
        }
    }
    writer
        .close()
        .map_err(|e| ConnectorError::Io(e.to_string()))?;
    Ok(Exported {
        rows,
        max_cursor: None,
    })
}

/// List the tables of a file connection.
pub async fn list_tables(
    src: &Source,
    policy: &Policy,
) -> Result<Vec<SourceTable>, ConnectorError> {
    let store = store(src, policy).await?;
    list(store.as_ref(), &prefix(src)).await
}

/// Copy `format`/`table` (as listed) to Parquet at `out`.
pub async fn export(
    src: &Source,
    policy: &Policy,
    format: &str,
    table: &str,
    limits: Limits,
    out: &std::path::Path,
) -> Result<Exported, ConnectorError> {
    let store = store(src, policy).await?;
    export_from(store.as_ref(), &prefix(src), format, table, limits, out).await
}

pub(crate) async fn export_from(
    store: &dyn ObjectStore,
    root: &ObjPath,
    format: &str,
    table: &str,
    limits: Limits,
    out: &std::path::Path,
) -> Result<Exported, ConnectorError> {
    let dir = folder(root, table)?;
    let files = match format {
        "delta" => delta_files(store, &dir).await?,
        "parquet" => parquet_files(store, &dir).await?,
        other => {
            return Err(ConnectorError::NotFound(format!(
                "{other} is not a file format (delta or parquet)."
            )));
        }
    };
    copy(store, &files, limits, out).await
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use arrow::array::{Array, Int64Array, MapBuilder, StringBuilder, StructArray};
    use object_store::PutPayload;
    use object_store::memory::InMemory;

    fn parquet(batch: &RecordBatch) -> Bytes {
        let mut buf = Vec::new();
        let mut w = ArrowWriter::try_new(&mut buf, batch.schema(), None).unwrap();
        w.write(batch).unwrap();
        w.close().unwrap();
        Bytes::from(buf)
    }

    fn ids(v: &[i64]) -> RecordBatch {
        RecordBatch::try_from_iter([("id", Arc::new(Int64Array::from(v.to_vec())) as ArrayRef)])
            .unwrap()
    }

    async fn put(s: &InMemory, path: &str, b: impl Into<Bytes>) {
        s.put(&ObjPath::from(path), PutPayload::from_bytes(b.into()))
            .await
            .unwrap();
    }

    fn limits() -> Limits {
        Limits {
            max_rows: 1000,
            max_bytes: 1 << 20,
            timeout: std::time::Duration::from_secs(10),
        }
    }

    /// Rows of the copied file as (column, values) pairs, values as text.
    fn read(out: &std::path::Path) -> Vec<(String, Vec<String>)> {
        let r = ParquetRecordBatchReaderBuilder::try_new(std::fs::File::open(out).unwrap())
            .unwrap()
            .build()
            .unwrap();
        let batches: Vec<RecordBatch> = r.map(|b| b.unwrap()).collect();
        let schema = batches[0].schema();
        schema
            .fields()
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let vals = batches
                    .iter()
                    .flat_map(|b| {
                        let c = b.column(i);
                        (0..c.len())
                            .map(|j| arrow::util::display::array_value_to_string(c, j).unwrap())
                            .collect::<Vec<_>>()
                    })
                    .collect();
                (f.name().clone(), vals)
            })
            .collect()
    }

    fn commit(actions: &[serde_json::Value]) -> String {
        actions
            .iter()
            .map(|a| a.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[tokio::test]
    async fn hive_parquet_folders_union_columns_and_add_partitions() {
        let s = InMemory::new();
        put(
            &s,
            "lake/visits/site=North/a.parquet",
            parquet(&ids(&[1, 2])),
        )
        .await;
        let with_score = RecordBatch::try_from_iter([
            ("id", Arc::new(Int64Array::from(vec![3])) as ArrayRef),
            ("score", Arc::new(StringArray::from(vec!["9"])) as ArrayRef),
        ])
        .unwrap();
        put(&s, "lake/visits/site=South/b.parquet", parquet(&with_score)).await;
        put(&s, "lake/visits/_SUCCESS", "").await;
        put(&s, "lake/visits/.hidden.parquet", parquet(&ids(&[99]))).await;

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("o.parquet");
        let e = export_from(
            &s,
            &ObjPath::from("lake"),
            "parquet",
            "visits",
            limits(),
            &out,
        )
        .await
        .unwrap();
        assert_eq!(e.rows, 3);
        assert_eq!(
            read(&out),
            vec![
                ("id".into(), vec!["1".into(), "2".into(), "3".into()]),
                ("score".into(), vec!["".into(), "".into(), "9".into()]),
                (
                    "site".into(),
                    vec!["North".into(), "North".into(), "South".into()]
                ),
            ]
        );
    }

    #[tokio::test]
    async fn delta_logs_are_replayed() {
        let s = InMemory::new();
        let protocol =
            serde_json::json!({"protocol": {"minReaderVersion": 1, "minWriterVersion": 2}});
        let add = |p: &str, year: &str| serde_json::json!({"add": {"path": p, "partitionValues": {"year": year}, "size": 1, "modificationTime": 0, "dataChange": true}});
        put(&s, "t/events/year=2024/a.parquet", parquet(&ids(&[1]))).await;
        put(&s, "t/events/year=2024/b.parquet", parquet(&ids(&[2]))).await;
        put(&s, "t/events/year=2025/c%20d.parquet", parquet(&ids(&[3]))).await;
        put(
            &s,
            "t/events/_delta_log/00000000000000000000.json",
            commit(&[
                protocol,
                add("year=2024/a.parquet", "2024"),
                add("year=2024/b.parquet", "2024"),
            ]),
        )
        .await;
        put(
            &s,
            "t/events/_delta_log/00000000000000000001.json",
            commit(&[
                serde_json::json!({"remove": {"path": "year=2024/a.parquet"}}),
                add("year=2025/c%2520d.parquet", "2025"),
            ]),
        )
        .await;

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("o.parquet");
        let e = export_from(&s, &ObjPath::from("t"), "delta", "events", limits(), &out)
            .await
            .unwrap();
        assert_eq!(e.rows, 2, "a.parquet was removed");
        assert_eq!(
            read(&out),
            vec![
                ("id".into(), vec!["2".into(), "3".into()]),
                ("year".into(), vec!["2024".into(), "2025".into()])
            ]
        );

        // Listing shows both formats by folder.
        put(&s, "t/visits/x.parquet", parquet(&ids(&[1]))).await;
        put(&s, "t/notes/readme.txt", "hi").await;
        let tables: Vec<_> = list(&s, &ObjPath::from("t"))
            .await
            .unwrap()
            .into_iter()
            .map(|t| (t.schema, t.name))
            .collect();
        assert_eq!(
            tables,
            vec![
                ("delta".into(), "events".into()),
                ("parquet".into(), "visits".into())
            ]
        );
    }

    #[tokio::test]
    async fn delta_checkpoints_then_later_commits() {
        let s = InMemory::new();
        for (f, v) in [("b", 2), ("c", 3), ("d", 4)] {
            put(&s, &format!("t/x/{f}.parquet"), parquet(&ids(&[v]))).await;
        }
        // A checkpoint at version 1 with b and c (commits 0 and 1 were cleaned up).
        let paths = StringArray::from(vec![Some("b.parquet"), Some("c.parquet"), None]);
        let mut parts = MapBuilder::new(None, StringBuilder::new(), StringBuilder::new());
        for _ in 0..3 {
            parts.append(true).unwrap();
        }
        let parts = parts.finish();
        let add = StructArray::try_new(
            vec![
                Field::new("path", DataType::Utf8, true),
                Field::new("partitionValues", parts.data_type().clone(), true),
            ]
            .into(),
            vec![Arc::new(paths) as ArrayRef, Arc::new(parts) as ArrayRef],
            Some(vec![true, true, false].into()),
        )
        .unwrap();
        let cp = RecordBatch::try_from_iter([("add", Arc::new(add) as ArrayRef)]).unwrap();
        put(
            &s,
            "t/x/_delta_log/00000000000000000001.checkpoint.parquet",
            parquet(&cp),
        )
        .await;
        put(
            &s,
            "t/x/_delta_log/00000000000000000002.json",
            serde_json::json!({"add": {"path": "d.parquet", "partitionValues": {}}}).to_string(),
        )
        .await;
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("o.parquet");
        assert_eq!(
            export_from(&s, &ObjPath::from("t"), "delta", "x", limits(), &out)
                .await
                .unwrap()
                .rows,
            3
        );
        assert_eq!(
            read(&out),
            vec![("id".into(), vec!["2".into(), "3".into(), "4".into()])]
        );
    }

    #[tokio::test]
    async fn refuses_what_it_cannot_read_correctly() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("o.parquet");
        let root = ObjPath::from("t");
        let delta = |actions: Vec<serde_json::Value>| async move {
            let s = InMemory::new();
            put(&s, "t/x/a.parquet", parquet(&ids(&[1]))).await;
            for (i, a) in actions.into_iter().enumerate() {
                put(&s, &format!("t/x/_delta_log/{i:020}.json"), a.to_string()).await;
            }
            s
        };
        for (actions, needle) in [
            (
                vec![
                    serde_json::json!({"protocol": {"minReaderVersion": 3, "readerFeatures": ["deletionVectors"]}}),
                ],
                "deletionVectors",
            ),
            (
                vec![serde_json::json!({"protocol": {"minReaderVersion": 2}})],
                "column mapping",
            ),
            (
                vec![serde_json::json!({"add": {"path": "../../secret.parquet"}})],
                "leaves the table folder",
            ),
            (
                vec![serde_json::json!({"add": {"path": "s3://other/x.parquet"}})],
                "outside the table folder",
            ),
        ] {
            let s = delta(actions).await;
            let e = export_from(&s, &root, "delta", "x", limits(), &out)
                .await
                .unwrap_err()
                .to_string();
            assert!(e.contains(needle), "{e}");
        }
        // A gap in the log.
        let s = InMemory::new();
        put(
            &s,
            "t/x/_delta_log/00000000000000000000.json",
            serde_json::json!({"add": {"path": "a.parquet"}}).to_string(),
        )
        .await;
        put(
            &s,
            "t/x/_delta_log/00000000000000000002.json",
            serde_json::json!({"add": {"path": "a.parquet"}}).to_string(),
        )
        .await;
        assert!(
            export_from(&s, &root, "delta", "x", limits(), &out)
                .await
                .unwrap_err()
                .to_string()
                .contains("missing version 1")
        );

        // Folders cannot leave the prefix; formats are delta or parquet.
        for bad in ["../other", "a/../../b", "", "/abs"] {
            assert!(
                matches!(
                    export_from(&s, &root, "parquet", bad, limits(), &out).await,
                    Err(ConnectorError::NotFound(_))
                ),
                "{bad}"
            );
        }
        assert!(
            export_from(&s, &root, "csv", "x", limits(), &out)
                .await
                .is_err()
        );

        // Conflicting column types and the row limit.
        let s = InMemory::new();
        put(&s, "t/y/a.parquet", parquet(&ids(&[1]))).await;
        put(
            &s,
            "t/y/b.parquet",
            parquet(
                &RecordBatch::try_from_iter([(
                    "id",
                    Arc::new(StringArray::from(vec!["x"])) as ArrayRef,
                )])
                .unwrap(),
            ),
        )
        .await;
        assert!(
            export_from(&s, &root, "parquet", "y", limits(), &out)
                .await
                .unwrap_err()
                .to_string()
                .contains("Column id is Int64")
        );
        let s = InMemory::new();
        put(
            &s,
            "t/z/a.parquet",
            parquet(&ids(&(0..50).collect::<Vec<_>>())),
        )
        .await;
        let small = Limits {
            max_rows: 10,
            ..limits()
        };
        assert!(matches!(
            export_from(&s, &root, "parquet", "z", small, &out).await,
            Err(ConnectorError::TooLarge(_))
        ));
    }

    #[tokio::test]
    async fn storage_endpoints_must_pass_the_policy() {
        let src = Source {
            kind: "s3_files".into(),
            host: "169.254.169.254".into(),
            port: 80,
            database: "b".into(),
            username: "k".into(),
            password: "s".into(),
            tls: Tls::Disable,
            path: "/".into(),
            oauth_scope: String::new(),
            warehouse: String::new(),
            role_name: String::new(),
            catalogs: None,
            agent: None,
        };
        let plain = Policy {
            allow_plaintext: true,
            ..Policy::default()
        };
        assert!(matches!(
            store(&src, &plain).await,
            Err(ConnectorError::NotAllowed(_))
        ));
        let mut tls = src.clone();
        tls.host = "8.8.8.8".into();
        tls.port = 443;
        assert!(
            matches!(
                store(&tls, &Policy::default()).await,
                Err(ConnectorError::NotAllowed(_))
            ),
            "plain http needs allow_plaintext"
        );
        tls.tls = Tls::VerifyFull;
        assert!(store(&tls, &Policy::default()).await.is_ok());
    }
}
