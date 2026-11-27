//! Query history and background query runs (US-6.4, US-6.6).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use uuid::Uuid;

/// Job kind of a background query run (handled by `rdl-lake`).
pub const QUERY_JOB_KIND: &str = "query.run";

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct QueryRun {
    pub id: Uuid,
    pub project_id: Uuid,
    pub actor_id: Uuid,
    /// `interactive` or `job`.
    pub mode: String,
    pub sql_text: String,
    pub sql_sha256: String,
    /// Alias → snapshot id (decimal string) of every table the query could read.
    #[cfg_attr(feature = "openapi", schema(value_type = std::collections::HashMap<String, String>))]
    pub snapshots: serde_json::Value,
    /// `queued`, `running`, `succeeded`, `failed` or `cancelled`.
    pub status: String,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub error_code: Option<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub error_message: Option<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub row_count: Option<i64>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub truncated: Option<bool>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub elapsed_ms: Option<i64>,
    /// Result columns (`[{name, data_type}]`) once finished.
    #[cfg_attr(feature = "openapi", schema(required = true, value_type = Option<Vec<std::collections::HashMap<String, String>>>))]
    pub columns: Option<serde_json::Value>,
    /// Size of the stored result (job runs).
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub result_bytes: Option<i64>,
    #[serde(skip)]
    pub result_key: Option<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub job_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub tenant_id: Uuid,
    /// Status of the backing job; a cancelled or dead job settles the run.
    #[serde(skip)]
    #[sqlx(default)]
    pub job_status: Option<String>,
}

impl QueryRun {
    /// A queued/running run whose job was cancelled or failed for good
    /// reports that outcome (its handler never got to record it).
    fn settle(mut self) -> Self {
        if matches!(self.status.as_str(), "queued" | "running") {
            match self.job_status.as_deref() {
                Some("cancelled") => self.status = "cancelled".into(),
                Some("failed") => {
                    self.status = "failed".into();
                    self.error_code.get_or_insert_with(|| "internal".into());
                }
                _ => {}
            }
        }
        self
    }
}

/// The SQL of a new run.
#[derive(Debug, Clone, Copy)]
pub struct NewQueryRun<'a> {
    pub project: ProjectId,
    pub sql: &'a str,
    pub sql_sha256: &'a str,
    pub snapshots: &'a serde_json::Value,
}

/// How a run ended.
#[derive(Debug, Clone, Default)]
pub struct QueryOutcome {
    pub status: &'static str,
    pub error_code: Option<&'static str>,
    pub error_message: Option<String>,
    pub row_count: Option<i64>,
    pub truncated: Option<bool>,
    pub elapsed_ms: Option<i64>,
    pub columns: Option<serde_json::Value>,
    pub result_key: Option<String>,
    pub result_bytes: Option<i64>,
}

/// Runs joined with their job's status (static SQL, sqlx 0.9 `SqlSafeStr`).
macro_rules! select_runs {
    () => {
        "SELECT r.*, j.status AS job_status FROM query_runs r
         LEFT JOIN jobs j ON j.tenant_id = r.tenant_id AND j.id = r.job_id "
    };
}

impl Db {
    /// Record a finished interactive query.
    pub async fn record_interactive_run(
        &self,
        scope: &TenantScope,
        r: &NewQueryRun<'_>,
        o: &QueryOutcome,
    ) -> DbResult<Uuid> {
        let mut tx = self.tenant_tx(scope).await?;
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO query_runs (id, tenant_id, project_id, actor_id, mode, sql_text, sql_sha256, snapshots, status,
                                     error_code, error_message, row_count, truncated, elapsed_ms, columns, finished_at)
             VALUES ($1, $2, $3, $4, 'interactive', $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, now())",
        )
        .bind(id)
        .bind(scope.tenant_id.as_uuid())
        .bind(r.project.as_uuid())
        .bind(scope.actor.as_uuid())
        .bind(r.sql)
        .bind(r.sql_sha256)
        .bind(r.snapshots)
        .bind(o.status)
        .bind(o.error_code)
        .bind(o.error_message.as_deref())
        .bind(o.row_count)
        .bind(o.truncated)
        .bind(o.elapsed_ms)
        .bind(&o.columns)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        tx.commit().await?;
        Ok(id)
    }

    /// Queue a background run and its job atomically.
    pub async fn create_query_job(
        &self,
        scope: &TenantScope,
        r: &NewQueryRun<'_>,
    ) -> DbResult<QueryRun> {
        let mut tx = self.tenant_tx(scope).await?;
        let (id, job_id) = (Uuid::now_v7(), Uuid::now_v7());
        sqlx::query(
            "INSERT INTO jobs (id, tenant_id, project_id, actor_id, kind, idempotency_key, payload, max_attempts)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 2)",
        )
        .bind(job_id)
        .bind(scope.tenant_id.as_uuid())
        .bind(r.project.as_uuid())
        .bind(scope.actor.as_uuid())
        .bind(QUERY_JOB_KIND)
        .bind(format!("query-run:{id}"))
        .bind(serde_json::json!({ "query_run_id": id }))
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        sqlx::query(
            "INSERT INTO query_runs (id, tenant_id, project_id, actor_id, mode, sql_text, sql_sha256, snapshots, status, job_id)
             VALUES ($1, $2, $3, $4, 'job', $5, $6, $7, 'queued', $8)",
        )
        .bind(id)
        .bind(scope.tenant_id.as_uuid())
        .bind(r.project.as_uuid())
        .bind(scope.actor.as_uuid())
        .bind(r.sql)
        .bind(r.sql_sha256)
        .bind(r.snapshots)
        .bind(job_id)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("job.enqueue", "job", job_id)
            .with_metadata(serde_json::json!({ "kind": QUERY_JOB_KIND, "query_run_id": id }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.get_query_run(scope, id).await
    }

    pub async fn get_query_run(&self, scope: &TenantScope, id: Uuid) -> DbResult<QueryRun> {
        let mut tx = self.tenant_tx(scope).await?;
        let r = sqlx::query_as::<_, QueryRun>(concat!(
            select_runs!(),
            "WHERE r.tenant_id = $1 AND r.id = $2"
        ))
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        r.map(QueryRun::settle).ok_or(DbError::NotFound)
    }

    /// Runs of a project, newest first; `mine_only` limits to the caller's.
    pub async fn list_query_runs(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        mine_only: bool,
        limit: i64,
    ) -> DbResult<Vec<QueryRun>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, QueryRun>(concat!(
            select_runs!(),
            "WHERE r.tenant_id = $1 AND r.project_id = $2 AND (NOT $3 OR r.actor_id = $4) ORDER BY r.created_at DESC, r.id DESC LIMIT $5"
        ))
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(mine_only)
        .bind(scope.actor.as_uuid())
        .bind(limit.clamp(1, 200))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v.into_iter().map(QueryRun::settle).collect())
    }

    /// Move a queued run to running (the worker picked it up).
    pub async fn start_query_run(&self, scope: &TenantScope, id: Uuid) -> DbResult<QueryRun> {
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query(
            "UPDATE query_runs SET status = 'running' WHERE tenant_id = $1 AND id = $2 AND status IN ('queued', 'running')",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.get_query_run(scope, id).await
    }

    /// Record how a background run ended.
    pub async fn finish_query_run(
        &self,
        scope: &TenantScope,
        id: Uuid,
        o: &QueryOutcome,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE query_runs SET status = $3, error_code = $4, error_message = $5, row_count = $6, truncated = $7,
                    elapsed_ms = $8, columns = $9, result_key = $10, result_bytes = $11, finished_at = now()
             WHERE tenant_id = $1 AND id = $2 AND status IN ('queued', 'running')",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(o.status)
        .bind(o.error_code)
        .bind(o.error_message.as_deref())
        .bind(o.row_count)
        .bind(o.truncated)
        .bind(o.elapsed_ms)
        .bind(&o.columns)
        .bind(o.result_key.as_deref())
        .bind(o.result_bytes)
        .execute(&mut *tx)
        .await?;
        if n.rows_affected() == 0 {
            return Err(DbError::Conflict("query run already finished".into()));
        }
        // The background run's outcome (US-10.2); its request is audited as `job.enqueue`.
        let ev = if o.status == "succeeded" {
            AuditEvent::success("query.complete", "query_run", id)
        } else {
            AuditEvent::failure("query.complete", "query_run", id)
        };
        let ev = ev.with_metadata(serde_json::json!({
            "status": o.status, "rows": o.row_count, "truncated": o.truncated, "error_code": o.error_code, "elapsed_ms": o.elapsed_ms,
        }));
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
