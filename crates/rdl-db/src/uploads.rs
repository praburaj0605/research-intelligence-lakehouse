//! Upload sessions and dataset files (US-4.1, 4.2, 4.5, 4.7).

use crate::audit::{self, AuditEvent};
use crate::jobs::Job;
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UploadSession {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    pub actor_id: Uuid,
    pub original_name: String,
    pub file_name: String,
    pub declared_size: i64,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub completed_at: Option<DateTime<Utc>>,
    /// Table the upload will be appended to (US-6.7).
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub target_table_id: Option<Uuid>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct UploadPart {
    #[serde(skip)]
    pub tenant_id: Uuid,
    #[serde(skip)]
    pub session_id: Uuid,
    pub part_number: i32,
    pub size: i64,
    pub sha256: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DatasetFile {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    pub upload_id: Uuid,
    pub original_name: String,
    #[serde(skip)]
    pub file_name: String,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub format: Option<String>,
    pub size: i64,
    pub sha256: String,
    #[serde(skip)]
    pub quarantine_key: String,
    #[serde(skip)]
    pub raw_key: Option<String>,
    #[serde(skip)]
    pub bronze_key: Option<String>,
    #[cfg_attr(feature = "openapi", schema(value_type = DatasetFileStatus))]
    pub status: String,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub rejection_reason: Option<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub row_count: Option<i64>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub column_count: Option<i32>,
    #[cfg_attr(feature = "openapi", schema(required = true, value_type = Option<Vec<std::collections::HashMap<String, serde_json::Value>>>))]
    pub schema: Option<serde_json::Value>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub ingest_job_id: Option<Uuid>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// Table this file is appended to as a new version (US-6.7); null when
    /// the file becomes its own table.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub target_table_id: Option<Uuid>,
    /// `dataset` (becomes a table) or `document` (kept as uploaded, US-3.3).
    #[cfg_attr(feature = "openapi", schema(value_type = DatasetFileKind))]
    pub kind: String,
    /// `append` (rows added) or `replace` (a full refresh, TD-051) for a target table.
    pub target_mode: String,
    /// Where the file came from when not uploaded by hand, e.g. a database
    /// import: `{"type": "database", "connection": …, "table": …, "rows": …}`.
    #[cfg_attr(feature = "openapi", schema(required = true, value_type = Option<Object>))]
    pub source: Option<serde_json::Value>,
}

/// Documentation-only enum for `dataset_files.status`.
#[cfg(feature = "openapi")]
#[derive(utoipa::ToSchema)]
#[schema(rename_all = "snake_case")]
pub enum DatasetFileStatus {
    Quarantined,
    Processing,
    Ready,
    Rejected,
    Failed,
}

/// Documentation-only enum for `dataset_files.kind`.
#[cfg(feature = "openapi")]
#[derive(utoipa::ToSchema)]
#[schema(rename_all = "snake_case")]
pub enum DatasetFileKind {
    Dataset,
    Document,
}

/// Outcome of ingestion written back by the worker.
#[derive(Debug, Clone)]
pub struct IngestResult {
    pub format: String,
    pub raw_key: String,
    pub bronze_key: String,
    pub row_count: i64,
    pub column_count: i32,
    pub schema: serde_json::Value,
}

impl Db {
    pub async fn create_upload_session(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        original_name: &str,
        file_name: &str,
        declared_size: i64,
        ttl_hours: i64,
    ) -> DbResult<UploadSession> {
        self.create_upload_session_for(
            scope,
            project,
            original_name,
            file_name,
            declared_size,
            ttl_hours,
            None,
        )
        .await
    }

    /// As [`Db::create_upload_session`], optionally appending to `target`, a
    /// table of the same project (US-6.7).
    #[allow(clippy::too_many_arguments)]
    pub async fn create_upload_session_for(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        original_name: &str,
        file_name: &str,
        declared_size: i64,
        ttl_hours: i64,
        target: Option<Uuid>,
    ) -> DbResult<UploadSession> {
        if original_name.trim().is_empty() || original_name.chars().count() > 255 {
            return Err(DbError::Invalid("file name".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        if let Some(t) = target {
            let same_project: Option<Uuid> = sqlx::query_scalar(
                "SELECT id FROM dataset_tables WHERE tenant_id = $1 AND id = $2 AND project_id = $3",
            )
            .bind(scope.tenant_id.as_uuid())
            .bind(t)
            .bind(project.as_uuid())
            .fetch_optional(&mut *tx)
            .await?;
            same_project.ok_or(DbError::NotFound)?;
        }
        let s = sqlx::query_as::<_, UploadSession>(
            "INSERT INTO upload_sessions (id, tenant_id, project_id, actor_id, original_name, file_name, declared_size, expires_at,
                                          target_table_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, now() + make_interval(hours => $8), $9) RETURNING *",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(scope.actor.as_uuid())
        .bind(original_name.trim())
        .bind(file_name)
        .bind(declared_size)
        .bind(ttl_hours as i32)
        .bind(target)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        tx.commit().await?;
        Ok(s)
    }

    /// An upload session that is still open and unexpired, or NotFound.
    pub async fn open_upload_session(
        &self,
        scope: &TenantScope,
        id: Uuid,
    ) -> DbResult<UploadSession> {
        let mut tx = self.tenant_tx(scope).await?;
        let s = sqlx::query_as::<_, UploadSession>(
            "SELECT * FROM upload_sessions WHERE tenant_id = $1 AND id = $2 AND status = 'open' AND expires_at > now()",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        s.ok_or(DbError::NotFound)
    }

    /// Record (or replace, when re-sent) an uploaded part.
    pub async fn record_upload_part(
        &self,
        scope: &TenantScope,
        session: Uuid,
        part_number: i32,
        size: i64,
        sha256: &str,
    ) -> DbResult<UploadPart> {
        let mut tx = self.tenant_tx(scope).await?;
        let p = sqlx::query_as::<_, UploadPart>(
            "INSERT INTO upload_parts (tenant_id, session_id, part_number, size, sha256) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (session_id, part_number) DO UPDATE SET size = EXCLUDED.size, sha256 = EXCLUDED.sha256, created_at = now()
             RETURNING *",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(session)
        .bind(part_number)
        .bind(size)
        .bind(sha256)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        tx.commit().await?;
        Ok(p)
    }

    pub async fn list_upload_parts(
        &self,
        scope: &TenantScope,
        session: Uuid,
    ) -> DbResult<Vec<UploadPart>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, UploadPart>(
            "SELECT * FROM upload_parts WHERE tenant_id = $1 AND session_id = $2 ORDER BY part_number",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(session)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    /// Atomically: close the session, record the quarantined file, enqueue its
    /// ingestion job (idempotency key = upload id) and audit the upload.
    #[allow(clippy::too_many_arguments)]
    pub async fn complete_upload(
        &self,
        scope: &TenantScope,
        session: &UploadSession,
        quarantine_key: &str,
        size: i64,
        sha256: &str,
        job_kind: &str,
    ) -> DbResult<(DatasetFile, Job)> {
        let mut tx = self.tenant_tx(scope).await?;
        let closed = sqlx::query(
            "UPDATE upload_sessions SET status = 'completed', completed_at = now()
             WHERE tenant_id = $1 AND id = $2 AND status = 'open'",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(session.id)
        .execute(&mut *tx)
        .await?;
        if closed.rows_affected() == 0 {
            return Err(DbError::Conflict("upload already completed".into()));
        }
        let file_id = Uuid::now_v7();
        let job = sqlx::query_as::<_, Job>(
            "INSERT INTO jobs (id, tenant_id, project_id, actor_id, kind, idempotency_key, payload, max_attempts)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 3) RETURNING *",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(session.project_id)
        .bind(scope.actor.as_uuid())
        .bind(job_kind)
        .bind(format!("upload:{}", session.id))
        .bind(serde_json::json!({ "dataset_file_id": file_id }))
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let file = sqlx::query_as::<_, DatasetFile>(
            "INSERT INTO dataset_files (id, tenant_id, project_id, upload_id, original_name, file_name, size, sha256,
                                        quarantine_key, ingest_job_id, created_by, target_table_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) RETURNING *",
        )
        .bind(file_id)
        .bind(scope.tenant_id.as_uuid())
        .bind(session.project_id)
        .bind(session.id)
        .bind(&session.original_name)
        .bind(&session.file_name)
        .bind(size)
        .bind(sha256)
        .bind(quarantine_key)
        .bind(job.id)
        .bind(scope.actor.as_uuid())
        .bind(session.target_table_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("dataset_file.upload", "dataset_file", file.id).with_metadata(
            serde_json::json!({ "project_id": file.project_id, "size": size, "sha256": sha256 }),
        );
        audit::record(&mut tx, file.tenant_id, scope.actor.as_uuid(), &ev).await?;
        let ev = AuditEvent::success("job.enqueue", "job", job.id)
            .with_metadata(serde_json::json!({ "kind": job.kind }));
        audit::record(&mut tx, job.tenant_id, scope.actor.as_uuid(), &ev).await?;
        tx.commit().await?;
        Ok((file, job))
    }

    pub async fn abort_upload(&self, scope: &TenantScope, id: Uuid) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let r = sqlx::query("UPDATE upload_sessions SET status = 'aborted' WHERE tenant_id = $1 AND id = $2 AND status = 'open'")
            .bind(scope.tenant_id.as_uuid())
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if r.rows_affected() == 0 {
            return Err(DbError::NotFound);
        }
        Ok(())
    }

    pub async fn get_dataset_file(&self, scope: &TenantScope, id: Uuid) -> DbResult<DatasetFile> {
        let mut tx = self.tenant_tx(scope).await?;
        let f = sqlx::query_as::<_, DatasetFile>(
            "SELECT * FROM dataset_files WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        f.ok_or(DbError::NotFound)
    }

    pub async fn list_dataset_files(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Vec<DatasetFile>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, DatasetFile>(
            "SELECT * FROM dataset_files WHERE tenant_id = $1 AND project_id = $2 ORDER BY created_at DESC LIMIT 500",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    pub async fn mark_file_processing(&self, scope: &TenantScope, id: Uuid) -> DbResult<()> {
        self.update_file_status(scope, id, "processing", None).await
    }

    /// Validation rejected the file (wrong type, unparseable…). Not retried.
    pub async fn mark_file_rejected(
        &self,
        scope: &TenantScope,
        id: Uuid,
        reason: &str,
    ) -> DbResult<()> {
        self.update_file_status(scope, id, "rejected", Some(reason))
            .await?;
        let mut tx = self.tenant_tx(scope).await?;
        let ev = AuditEvent {
            action: "dataset_file.reject",
            resource_type: "dataset_file",
            resource_id: Some(id),
            outcome: audit::Outcome::Failure,
            metadata: serde_json::json!({}),
        };
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn update_file_status(
        &self,
        scope: &TenantScope,
        id: Uuid,
        status: &str,
        reason: Option<&str>,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let r = sqlx::query(
            "UPDATE dataset_files SET status = $3, rejection_reason = $4, updated_at = now() WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(status)
        .bind(reason.map(|r| r.chars().take(1000).collect::<String>()))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if r.rows_affected() == 0 {
            return Err(DbError::NotFound);
        }
        Ok(())
    }

    /// Audit a malware detection (signature name only).
    pub async fn record_malware_detection(
        &self,
        scope: &TenantScope,
        id: Uuid,
        signature: &str,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let ev = AuditEvent {
            action: "dataset_file.malware",
            resource_type: "dataset_file",
            resource_id: Some(id),
            outcome: audit::Outcome::Denied,
            metadata: serde_json::json!({ "signature": signature.chars().take(200).collect::<String>() }),
        };
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// A scanned document is ready: its original is in the raw zone (US-3.3).
    pub async fn mark_document_ready(
        &self,
        scope: &TenantScope,
        id: Uuid,
        format: &str,
        raw_key: &str,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE dataset_files SET status = 'ready', kind = 'document', format = $3, raw_key = $4, bronze_key = NULL,
                    row_count = NULL, column_count = NULL, schema = NULL, rejection_reason = NULL, updated_at = now()
             WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(format)
        .bind(raw_key)
        .execute(&mut *tx)
        .await?;
        if n.rows_affected() == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("dataset_file.ingest", "dataset_file", id)
            .with_metadata(serde_json::json!({ "format": format, "kind": "document" }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn mark_file_ready(
        &self,
        scope: &TenantScope,
        id: Uuid,
        r: &IngestResult,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE dataset_files SET status = 'ready', format = $3, raw_key = $4, bronze_key = $5, row_count = $6,
                    column_count = $7, schema = $8, rejection_reason = NULL, updated_at = now()
             WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(&r.format)
        .bind(&r.raw_key)
        .bind(&r.bronze_key)
        .bind(r.row_count)
        .bind(r.column_count)
        .bind(&r.schema)
        .execute(&mut *tx)
        .await?;
        if n.rows_affected() == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("dataset_file.ingest", "dataset_file", id)
            .with_metadata(serde_json::json!({ "format": r.format, "rows": r.row_count, "columns": r.column_count }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

/// An abandoned upload found by the maintenance task (KI-017).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiredUpload {
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    pub session_id: Uuid,
    pub actor_id: Uuid,
    pub part_numbers: Vec<i32>,
}

impl Db {
    /// Worker role: expired, still-open upload sessions across tenants.
    pub async fn find_expired_uploads(&self, limit: i64) -> DbResult<Vec<ExpiredUpload>> {
        let sessions: Vec<(Uuid, Uuid, Uuid, Uuid)> = sqlx::query_as(
            "SELECT tenant_id, project_id, id, actor_id FROM upload_sessions
              WHERE status = 'open' AND expires_at < now() ORDER BY expires_at LIMIT $1",
        )
        .bind(limit.clamp(1, 1000))
        .fetch_all(self.pool())
        .await?;
        let mut out = Vec::with_capacity(sessions.len());
        for (tenant_id, project_id, session_id, actor_id) in sessions {
            let part_numbers: Vec<i32> = sqlx::query_scalar(
                "SELECT part_number FROM upload_parts WHERE session_id = $1 ORDER BY part_number",
            )
            .bind(session_id)
            .fetch_all(self.pool())
            .await?;
            out.push(ExpiredUpload {
                tenant_id,
                project_id,
                session_id,
                actor_id,
                part_numbers,
            });
        }
        Ok(out)
    }

    /// Worker role: close an expired session (after its parts were deleted)
    /// and audit it in the owning tenant. Returns false if it was no longer
    /// open and expired.
    pub async fn mark_upload_expired(&self, u: &ExpiredUpload) -> DbResult<bool> {
        let mut tx = self.pool().begin().await?;
        let n = sqlx::query(
            "UPDATE upload_sessions SET status = 'aborted' WHERE id = $1 AND status = 'open' AND expires_at < now()",
        )
        .bind(u.session_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n == 1 {
            crate::set_context(&mut tx, Some(u.tenant_id), Some(u.actor_id)).await?;
            let ev = AuditEvent::success("upload.expire", "upload_session", u.session_id)
                .with_metadata(serde_json::json!({ "parts_deleted": u.part_numbers.len() }));
            audit::record(&mut tx, u.tenant_id, u.actor_id, &ev).await?;
        }
        tx.commit().await?;
        Ok(n == 1)
    }
}
