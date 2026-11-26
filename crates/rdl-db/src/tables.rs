//! Silver table registry (US-6.2).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DatasetTable {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    pub dataset_file_id: Uuid,
    /// Iceberg namespace in the catalog.
    pub catalog_namespace: String,
    pub table_name: String,
    /// Storage location; internal (clients reach data through the API).
    #[serde(skip)]
    pub location: String,
    /// Current Iceberg snapshot id, as a decimal string: Iceberg ids use the
    /// full 64-bit range, beyond what JSON numbers keep exactly in browsers.
    #[serde(serialize_with = "as_string")]
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub snapshot_id: i64,
    pub row_count: i64,
    pub column_count: i32,
    /// Iceberg schema (field ids, names, types).
    #[cfg_attr(feature = "openapi", schema(value_type = std::collections::HashMap<String, serde_json::Value>))]
    pub schema: serde_json::Value,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub job_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Input for [`Db::save_dataset_table`].
#[derive(Debug, Clone, Copy)]
pub struct NewDatasetTable<'a> {
    pub file_id: Uuid,
    pub namespace: &'a str,
    pub table_name: &'a str,
    pub location: &'a str,
    pub snapshot_id: i64,
    pub rows: i64,
    pub cols: i32,
    pub schema: &'a serde_json::Value,
    pub job_id: Option<Uuid>,
}

impl Db {
    /// Record (or update after a re-run) the table of a dataset file. The
    /// project comes from the file row, never from the caller.
    pub async fn save_dataset_table(
        &self,
        scope: &TenantScope,
        t: &NewDatasetTable<'_>,
    ) -> DbResult<DatasetTable> {
        let mut tx = self.tenant_tx(scope).await?;
        let project: Option<Uuid> = sqlx::query_scalar(
            "SELECT project_id FROM dataset_files WHERE tenant_id = $1 AND id = $2 AND status = 'ready'",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(t.file_id)
        .fetch_optional(&mut *tx)
        .await?;
        let project = project.ok_or(DbError::NotFound)?;
        let (row, created) = sqlx::query_as::<_, (Uuid, bool)>(
            "INSERT INTO dataset_tables (id, tenant_id, project_id, dataset_file_id, catalog_namespace, table_name,
                                         location, snapshot_id, row_count, column_count, schema, job_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
             ON CONFLICT (tenant_id, dataset_file_id) DO UPDATE SET
                 catalog_namespace = EXCLUDED.catalog_namespace, table_name = EXCLUDED.table_name,
                 location = EXCLUDED.location, snapshot_id = EXCLUDED.snapshot_id,
                 row_count = EXCLUDED.row_count, column_count = EXCLUDED.column_count,
                 schema = EXCLUDED.schema, job_id = EXCLUDED.job_id, updated_at = now()
             RETURNING id, (xmax = 0)",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(project)
        .bind(t.file_id)
        .bind(t.namespace)
        .bind(t.table_name)
        .bind(t.location)
        .bind(t.snapshot_id)
        .bind(t.rows)
        .bind(t.cols)
        .bind(t.schema)
        .bind(t.job_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let action = if created {
            "dataset_table.create"
        } else {
            "dataset_table.update"
        };
        let ev =
            AuditEvent::success(action, "dataset_table", row).with_metadata(serde_json::json!({
                "dataset_file_id": t.file_id,
                "snapshot_id": t.snapshot_id.to_string(),
                "rows": t.rows,
            }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        let saved = sqlx::query_as::<_, DatasetTable>(
            "SELECT * FROM dataset_tables WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(row)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(saved)
    }

    pub async fn list_dataset_tables(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Vec<DatasetTable>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, DatasetTable>(
            "SELECT * FROM dataset_tables WHERE tenant_id = $1 AND project_id = $2 ORDER BY created_at DESC LIMIT 500",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    /// The table of a dataset file, or NotFound.
    pub async fn file_table(&self, scope: &TenantScope, file_id: Uuid) -> DbResult<DatasetTable> {
        let mut tx = self.tenant_tx(scope).await?;
        let t = sqlx::query_as::<_, DatasetTable>(
            "SELECT * FROM dataset_tables WHERE tenant_id = $1 AND dataset_file_id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(file_id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        t.ok_or(DbError::NotFound)
    }
}

fn as_string<S: serde::Serializer>(v: &i64, s: S) -> Result<S::Ok, S::Error> {
    s.collect_str(v)
}
