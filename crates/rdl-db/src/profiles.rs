//! Dataset profiles (US-5.1, 5.2).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::TenantScope;
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DatasetProfile {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub dataset_file_id: Uuid,
    pub version: i32,
    pub row_count: i64,
    pub column_count: i32,
    pub duplicate_rows: i64,
    /// Per-column statistics (see `rdl-ingest` `profile::ColumnProfile`).
    #[cfg_attr(feature = "openapi", schema(value_type = Vec<std::collections::HashMap<String, serde_json::Value>>))]
    pub columns: serde_json::Value,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub job_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
}

/// Input for [`Db::save_profile`].
#[derive(Debug, Clone, Copy)]
pub struct NewProfile<'a> {
    pub file_id: Uuid,
    pub rows: i64,
    pub cols: i32,
    pub duplicate_rows: i64,
    pub columns: &'a serde_json::Value,
    pub job_id: Option<Uuid>,
}

impl Db {
    /// Store a new profile version for a file (version = previous + 1).
    pub async fn save_profile(
        &self,
        scope: &TenantScope,
        p: &NewProfile<'_>,
    ) -> DbResult<DatasetProfile> {
        let NewProfile {
            file_id,
            rows,
            cols,
            duplicate_rows,
            columns,
            job_id,
        } = *p;
        let mut tx = self.tenant_tx(scope).await?;
        let p = sqlx::query_as::<_, DatasetProfile>(
            "INSERT INTO dataset_profiles (id, tenant_id, dataset_file_id, version, row_count, column_count, duplicate_rows, columns, job_id)
             VALUES ($1, $2, $3,
                     COALESCE((SELECT max(version) FROM dataset_profiles WHERE tenant_id = $2 AND dataset_file_id = $3), 0) + 1,
                     $4, $5, $6, $7, $8)
             RETURNING *",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(file_id)
        .bind(rows)
        .bind(cols)
        .bind(duplicate_rows)
        .bind(columns)
        .bind(job_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("dataset_file.profile", "dataset_file", file_id)
            .with_metadata(serde_json::json!({ "version": p.version }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(p)
    }

    /// Latest profile of a file, or NotFound.
    pub async fn latest_profile(
        &self,
        scope: &TenantScope,
        file_id: Uuid,
    ) -> DbResult<DatasetProfile> {
        let mut tx = self.tenant_tx(scope).await?;
        let p = sqlx::query_as::<_, DatasetProfile>(
            "SELECT * FROM dataset_profiles WHERE tenant_id = $1 AND dataset_file_id = $2 ORDER BY version DESC LIMIT 1",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(file_id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        p.ok_or(DbError::NotFound)
    }
}
