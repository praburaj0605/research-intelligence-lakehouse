//! Lakehouse tables (US-6.2; TD-018, TD-019).
//!
//! Turns an ingested file's bronze Parquet into a silver Iceberg table:
//!
//! bronze Parquet ──read (Parquet 58)──▶ Iceberg-compatible Arrow types
//!   ──Iceberg Parquet writer──▶ data files under the tenant's silver prefix
//!   ──fast append (one snapshot, tagged with the dataset file id)──▶ table
//!
//! Isolation: namespaces and table locations are derived only from a
//! [`TenantScope`] and a project id, never from request input. The catalog is
//! not a tenant boundary on its own (TD-018 finding 4).

pub mod config;
pub mod external;
pub mod job;
pub mod query;
pub mod retention;
pub mod runs;
pub mod suggest;
pub mod types;

pub use config::LakeSettings;
pub use iceberg::{NamespaceIdent, TableIdent};

use futures::StreamExt;
use iceberg::spec::DataFileFormat;
use iceberg::table::Table;
use iceberg::transaction::{ApplyTransactionAction, Transaction};
use iceberg::writer::base_writer::data_file_writer::DataFileWriterBuilder;
use iceberg::writer::file_writer::ParquetWriterBuilder;
use iceberg::writer::file_writer::location_generator::{
    DefaultFileNameGenerator, DefaultLocationGenerator,
};
use iceberg::writer::file_writer::rolling_writer::RollingFileWriterBuilder;
use iceberg::writer::{IcebergWriter, IcebergWriterBuilder};
use iceberg::{Catalog, TableCreation};
use rdl_core::{ProjectId, TenantId, TenantScope};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use uuid::Uuid;

/// Snapshot summary property naming the dataset file a snapshot was written
/// from. Makes the write idempotent across job retries.
pub const FILE_PROPERTY: &str = "rdl.dataset-file-id";
/// Snapshot summary property naming the job that wrote it.
pub const JOB_PROPERTY: &str = "rdl.job-id";

#[derive(Debug, thiserror::Error)]
pub enum LakeError {
    /// The input can't become a table (bad file, unsupported type). Retrying won't help.
    #[error("{0}")]
    Invalid(String),
    /// Catalog or storage trouble; retrying may help.
    #[error("lake operation failed: {0}")]
    Iceberg(#[from] iceberg::Error),
    #[error("could not read the bronze file: {0}")]
    Read(String),
    #[error("lake configuration: {0}")]
    Config(String),
}

pub type LakeResult<T> = Result<T, LakeError>;

/// The outcome of writing a dataset file's table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableWrite {
    pub namespace: String,
    pub table: String,
    pub location: String,
    pub snapshot_id: i64,
    pub rows: i64,
    pub columns: i32,
    /// Iceberg schema (field ids, names, types) as JSON.
    pub schema: serde_json::Value,
    /// True when an earlier attempt had already committed this file.
    pub reused: bool,
}

/// A connected lake: catalog plus the root under which tenant data lives.
#[derive(Clone)]
pub struct Lake {
    catalog: Arc<dyn Catalog>,
    /// e.g. `s3://rdl` or `file:///var/lib/rdl`; tables go under
    /// `{root}/tenants/{t}/projects/{p}/silver/tables/{name}`.
    table_root: Option<String>,
}

impl std::fmt::Debug for Lake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lake")
            .field("table_root", &self.table_root)
            .finish_non_exhaustive()
    }
}

/// Flat namespace per tenant and project (portable across catalogs, DG-1 C1).
pub fn namespace_for(tenant: TenantId, project: ProjectId) -> NamespaceIdent {
    NamespaceIdent::new(format!(
        "t_{}__p_{}",
        tenant.as_uuid().simple(),
        project.as_uuid().simple()
    ))
}

/// One silver table per dataset file.
pub fn table_name_for(file_id: Uuid) -> String {
    format!("ds_{}", file_id.simple())
}

impl Lake {
    pub fn new(catalog: Arc<dyn Catalog>, table_root: Option<String>) -> Self {
        let table_root = table_root.map(|r| r.trim_end_matches('/').to_string());
        Self {
            catalog,
            table_root,
        }
    }

    pub fn catalog(&self) -> Arc<dyn Catalog> {
        self.catalog.clone()
    }

    /// Table location under the tenant's silver prefix, if a root is set.
    pub fn table_location(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        name: &str,
    ) -> Option<String> {
        self.table_root.as_ref().map(|root| {
            format!(
                "{root}/tenants/{}/projects/{}/silver/tables/{name}",
                scope.tenant_id.as_uuid(),
                project.as_uuid()
            )
        })
    }

    /// Load a table in the caller's tenant. The identifier is built from the
    /// scope, so a caller can never name another tenant's table.
    pub async fn load_file_table(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        file_id: Uuid,
    ) -> LakeResult<Table> {
        let ident = TableIdent::new(
            namespace_for(scope.tenant_id, project),
            table_name_for(file_id),
        );
        Ok(self.catalog.load_table(&ident).await?)
    }

    /// Write (or, after a retry, find) the silver table for a dataset file.
    pub async fn write_file_table(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        file_id: Uuid,
        job_id: Uuid,
        bronze: &Path,
    ) -> LakeResult<TableWrite> {
        let file = tokio::fs::File::open(bronze)
            .await
            .map_err(|e| LakeError::Read(e.to_string()))?;
        let builder = parquet::arrow::ParquetRecordBatchStreamBuilder::new(file)
            .await
            .map_err(|e| LakeError::Read(e.to_string()))?
            .with_batch_size(8192);
        let source = builder.schema().clone();
        let compatible = types::compatible_schema(&source)?;
        let iceberg_schema = iceberg::arrow::arrow_schema_to_schema_auto_assign_ids(&compatible)
            .map_err(|e| LakeError::Invalid(format!("unsupported schema: {e}")))?;

        let ns = namespace_for(scope.tenant_id, project);
        let name = table_name_for(file_id);
        let ident = TableIdent::new(ns.clone(), name.clone());
        if !self.catalog.namespace_exists(&ns).await? {
            match self.catalog.create_namespace(&ns, HashMap::new()).await {
                Ok(_) => {}
                // Created concurrently by another job: fine.
                Err(_) if self.catalog.namespace_exists(&ns).await? => {}
                Err(e) => return Err(e.into()),
            }
        }
        let table = if self.catalog.table_exists(&ident).await? {
            self.catalog.load_table(&ident).await?
        } else {
            let mut creation = TableCreation::builder()
                .name(name.clone())
                .schema(iceberg_schema)
                .properties(HashMap::from([(
                    "write.parquet.compression-codec".to_string(),
                    "zstd".to_string(),
                )]))
                .build();
            creation.location = self.table_location(scope, project, &name);
            self.catalog.create_table(&ns, creation).await?
        };

        // Idempotency: an earlier attempt may have committed before failing.
        if let Some(existing) = committed_for(&table, file_id) {
            return Ok(describe(&table, existing, true));
        }

        let schema = table.metadata().current_schema().clone();
        let target = Arc::new(
            iceberg::arrow::schema_to_arrow_schema(&schema)
                .map_err(|e| LakeError::Invalid(format!("unsupported schema: {e}")))?,
        );
        let props = parquet::file::properties::WriterProperties::builder()
            .set_compression(parquet::basic::Compression::ZSTD(
                parquet::basic::ZstdLevel::try_new(3)
                    .map_err(|e| LakeError::Config(e.to_string()))?,
            ))
            .build();
        let rolling = RollingFileWriterBuilder::new_with_default_file_size(
            ParquetWriterBuilder::new(props, schema.clone()),
            table.file_io().clone(),
            DefaultLocationGenerator::new(table.metadata())?,
            DefaultFileNameGenerator::new(
                file_id.simple().to_string(),
                None,
                DataFileFormat::Parquet,
            ),
        );
        let mut writer = DataFileWriterBuilder::new(rolling).build(None).await?;
        let mut stream = builder
            .build()
            .map_err(|e| LakeError::Read(e.to_string()))?;
        let mut rows: i64 = 0;
        while let Some(batch) = stream.next().await {
            let batch = batch.map_err(|e| LakeError::Read(e.to_string()))?;
            rows += batch.num_rows() as i64;
            writer.write(types::conform(&batch, &target)?).await?;
        }
        let files = writer.close().await?;
        if files.is_empty() && rows > 0 {
            return Err(LakeError::Invalid(
                "the writer produced no data files".into(),
            ));
        }

        let tx = Transaction::new(&table);
        let tx = tx
            .fast_append()
            .set_snapshot_properties(HashMap::from([
                (FILE_PROPERTY.to_string(), file_id.to_string()),
                (JOB_PROPERTY.to_string(), job_id.to_string()),
            ]))
            .add_data_files(files)
            .apply(tx)?;
        let table = tx.commit(&*self.catalog).await?;
        let snapshot = committed_for(&table, file_id)
            .ok_or_else(|| LakeError::Invalid("commit left no tagged snapshot".into()))?;
        let mut w = describe(&table, snapshot, false);
        w.rows = rows;
        Ok(w)
    }
}

/// The outcome of appending a file to an existing table (US-6.7).
#[derive(Debug, Clone, PartialEq)]
pub struct AppendWrite {
    pub snapshot_id: i64,
    pub rows_added: i64,
    pub total_rows: i64,
    pub columns: i32,
    pub added_columns: Vec<String>,
    pub schema: serde_json::Value,
    pub reused: bool,
}

impl Lake {
    /// Append a file's bronze Parquet to an existing table of the caller's
    /// tenant and project, adding new columns as optional (schema
    /// evolution). Idempotent: a retry finds the snapshot tagged with the file.
    pub async fn append_file_to_table(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        table_name: &str,
        file_id: Uuid,
        job_id: Uuid,
        bronze: &Path,
    ) -> LakeResult<AppendWrite> {
        // The namespace comes from the scope: a registry row can never point
        // the append at another tenant's table.
        let ident = TableIdent::new(
            namespace_for(scope.tenant_id, project),
            table_name.to_string(),
        );
        let mut table = self.catalog.load_table(&ident).await?;
        if let Some(existing) = committed_for(&table, file_id) {
            return Ok(append_result(&table, existing, Vec::new(), true));
        }
        let file = tokio::fs::File::open(bronze)
            .await
            .map_err(|e| LakeError::Read(e.to_string()))?;
        let builder = parquet::arrow::ParquetRecordBatchStreamBuilder::new(file)
            .await
            .map_err(|e| LakeError::Read(e.to_string()))?
            .with_batch_size(8192);
        let incoming = types::compatible_schema(builder.schema())?;

        // Schema evolution: add the file's new columns.
        let current = table.metadata().current_schema().clone();
        let mut added = Vec::new();
        let tx = Transaction::new(&table);
        let mut update = tx.update_schema();
        for f in incoming.fields() {
            if current.field_by_name(f.name()).is_none() {
                let one = arrow::datatypes::Schema::new(vec![f.as_ref().clone()]);
                let ty = iceberg::arrow::arrow_schema_to_schema_auto_assign_ids(&one)
                    .map_err(|e| LakeError::Invalid(format!("column {:?}: {e}", f.name())))?
                    .as_struct()
                    .fields()[0]
                    .field_type
                    .as_ref()
                    .clone();
                update = update.add_column(iceberg::transaction::AddColumn::optional(f.name(), ty));
                added.push(f.name().clone());
            }
        }
        if !added.is_empty() {
            let tx = update.apply(tx)?;
            table = tx.commit(&*self.catalog).await?;
        }

        let schema = table.metadata().current_schema().clone();
        let target = Arc::new(
            iceberg::arrow::schema_to_arrow_schema(&schema)
                .map_err(|e| LakeError::Invalid(format!("unsupported schema: {e}")))?,
        );
        let props = parquet::file::properties::WriterProperties::builder()
            .set_compression(parquet::basic::Compression::ZSTD(
                parquet::basic::ZstdLevel::try_new(3)
                    .map_err(|e| LakeError::Config(e.to_string()))?,
            ))
            .build();
        let rolling = RollingFileWriterBuilder::new_with_default_file_size(
            ParquetWriterBuilder::new(props, schema.clone()),
            table.file_io().clone(),
            DefaultLocationGenerator::new(table.metadata())?,
            DefaultFileNameGenerator::new(
                file_id.simple().to_string(),
                None,
                DataFileFormat::Parquet,
            ),
        );
        let mut writer = DataFileWriterBuilder::new(rolling).build(None).await?;
        let mut stream = builder
            .build()
            .map_err(|e| LakeError::Read(e.to_string()))?;
        while let Some(batch) = stream.next().await {
            let batch = batch.map_err(|e| LakeError::Read(e.to_string()))?;
            writer
                .write(types::conform_by_name(&batch, &target)?)
                .await?;
        }
        let files = writer.close().await?;
        let tx = Transaction::new(&table);
        let tx = tx
            .fast_append()
            .set_snapshot_properties(HashMap::from([
                (FILE_PROPERTY.to_string(), file_id.to_string()),
                (JOB_PROPERTY.to_string(), job_id.to_string()),
            ]))
            .add_data_files(files)
            .apply(tx)?;
        let table = tx.commit(&*self.catalog).await?;
        let snapshot = committed_for(&table, file_id)
            .ok_or_else(|| LakeError::Invalid("commit left no tagged snapshot".into()))?;
        Ok(append_result(&table, snapshot, added, false))
    }
}

fn append_result(
    table: &Table,
    snapshot_id: i64,
    added_columns: Vec<String>,
    reused: bool,
) -> AppendWrite {
    let snap = table.metadata().snapshot_by_id(snapshot_id);
    let prop = |k: &str| -> i64 {
        snap.and_then(|s| s.summary().additional_properties.get(k).cloned())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    };
    let schema = table.metadata().current_schema();
    AppendWrite {
        snapshot_id,
        rows_added: prop("added-records"),
        total_rows: prop("total-records"),
        columns: schema.as_struct().fields().len() as i32,
        added_columns,
        schema: serde_json::to_value(schema.as_ref()).unwrap_or_default(),
        reused,
    }
}

/// The snapshot id that holds this file's data, if committed.
fn committed_for(table: &Table, file_id: Uuid) -> Option<i64> {
    let id = file_id.to_string();
    table
        .metadata()
        .snapshots()
        .find(|s| s.summary().additional_properties.get(FILE_PROPERTY) == Some(&id))
        .map(|s| s.snapshot_id())
}

fn describe(table: &Table, snapshot_id: i64, reused: bool) -> TableWrite {
    let schema = table.metadata().current_schema();
    let rows = table
        .metadata()
        .snapshot_by_id(snapshot_id)
        .and_then(|s| {
            s.summary()
                .additional_properties
                .get("total-records")
                .cloned()
        })
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    TableWrite {
        namespace: table.identifier().namespace().to_url_string(),
        table: table.identifier().name().to_string(),
        location: table.metadata().location().to_string(),
        snapshot_id,
        rows,
        columns: schema.as_struct().fields().len() as i32,
        schema: serde_json::to_value(schema.as_ref()).unwrap_or_default(),
        reused,
    }
}
