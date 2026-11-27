//! Reproducible statistical runs (M5: US-8.x, US-9.1–9.3; TD-028).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use uuid::Uuid;

/// Job kind of a statistical run (handled by `rdl-stats`).
pub const STATS_JOB_KIND: &str = "stats.run";

/// The allow-listed analyses (mirrors the migration CHECK and `rdl_stats.ANALYSES`).
pub const STATS_ANALYSES: &[&str] = &[
    "describe",
    "correlation",
    "ttest",
    "chisquare",
    "anova",
    "regression",
];

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct StatsRun {
    pub id: Uuid,
    pub project_id: Uuid,
    pub actor_id: Uuid,
    /// `describe`, `correlation`, `ttest`, `chisquare`, `anova` or `regression`.
    pub analysis: String,
    #[cfg_attr(feature = "openapi", schema(value_type = std::collections::HashMap<String, serde_json::Value>))]
    pub params: serde_json::Value,
    pub table_alias: String,
    /// The SQL that built the input (read-only, snapshot-pinned).
    pub sql_text: String,
    pub sql_sha256: String,
    /// Requested pins (alias → snapshot id); empty means the current version.
    #[cfg_attr(feature = "openapi", schema(value_type = std::collections::HashMap<String, String>))]
    pub pins: serde_json::Value,
    /// Snapshots actually read (alias → snapshot id), once the input was built.
    #[cfg_attr(feature = "openapi", schema(required = true, value_type = Option<std::collections::HashMap<String, String>>))]
    pub snapshots: Option<serde_json::Value>,
    pub seed: i32,
    /// The run this one reruns.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub rerun_of: Option<Uuid>,
    /// `queued`, `running`, `succeeded`, `failed` or `cancelled`.
    pub status: String,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub error_code: Option<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub error_message: Option<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub input_rows: Option<i64>,
    /// The statistical result: method, statistic, p-value, effect size, assumptions, tables, figures.
    #[cfg_attr(feature = "openapi", schema(required = true, value_type = Option<std::collections::HashMap<String, serde_json::Value>>))]
    pub result: Option<serde_json::Value>,
    /// Engine and library versions that produced the result.
    #[cfg_attr(feature = "openapi", schema(required = true, value_type = Option<std::collections::HashMap<String, String>>))]
    pub engine: Option<serde_json::Value>,
    /// SHA-256 of the canonical result JSON; equal on a pinned rerun.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub output_sha256: Option<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub elapsed_ms: Option<i64>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub job_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub input_key: Option<String>,
    #[serde(skip)]
    pub tenant_id: Uuid,
    #[serde(skip)]
    #[sqlx(default)]
    pub job_status: Option<String>,
}

impl StatsRun {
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

#[derive(Debug, Clone)]
pub struct NewStatsRun<'a> {
    pub project: ProjectId,
    pub analysis: &'a str,
    pub params: &'a serde_json::Value,
    pub table_alias: &'a str,
    pub sql: &'a str,
    pub sql_sha256: &'a str,
    pub pins: &'a serde_json::Value,
    pub seed: i32,
    pub rerun_of: Option<Uuid>,
}

#[derive(Debug, Clone, Default)]
pub struct StatsOutcome {
    pub status: &'static str,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
    pub snapshots: Option<serde_json::Value>,
    pub input_rows: Option<i64>,
    pub input_key: Option<String>,
    pub result: Option<serde_json::Value>,
    pub engine: Option<serde_json::Value>,
    pub output_sha256: Option<String>,
    pub elapsed_ms: Option<i64>,
}

macro_rules! select_stats {
    () => {
        "SELECT r.*, j.status AS job_status FROM stats_runs r
         LEFT JOIN jobs j ON j.tenant_id = r.tenant_id AND j.id = r.job_id "
    };
}

impl Db {
    /// Queue a statistical run and its job atomically (audited `stats.run`).
    pub async fn create_stats_run(
        &self,
        scope: &TenantScope,
        r: &NewStatsRun<'_>,
    ) -> DbResult<StatsRun> {
        if !STATS_ANALYSES.contains(&r.analysis) {
            return Err(DbError::Invalid(format!("unknown analysis {}", r.analysis)));
        }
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
        .bind(STATS_JOB_KIND)
        .bind(format!("stats-run:{id}"))
        .bind(serde_json::json!({ "stats_run_id": id }))
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        sqlx::query(
            "INSERT INTO stats_runs (id, tenant_id, project_id, actor_id, analysis, params, table_alias, sql_text, sql_sha256,
                                     pins, seed, rerun_of, status, job_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, 'queued', $13)",
        )
        .bind(id)
        .bind(scope.tenant_id.as_uuid())
        .bind(r.project.as_uuid())
        .bind(scope.actor.as_uuid())
        .bind(r.analysis)
        .bind(r.params)
        .bind(r.table_alias)
        .bind(r.sql)
        .bind(r.sql_sha256)
        .bind(r.pins)
        .bind(r.seed)
        .bind(r.rerun_of)
        .bind(job_id)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("stats.run", "stats_run", id).with_metadata(serde_json::json!({
            "analysis": r.analysis, "table": r.table_alias, "sql_sha256": r.sql_sha256, "pins": r.pins, "rerun_of": r.rerun_of,
        }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.get_stats_run(scope, id).await
    }

    pub async fn get_stats_run(&self, scope: &TenantScope, id: Uuid) -> DbResult<StatsRun> {
        let mut tx = self.tenant_tx(scope).await?;
        let r = sqlx::query_as::<_, StatsRun>(concat!(
            select_stats!(),
            "WHERE r.tenant_id = $1 AND r.id = $2"
        ))
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        r.map(StatsRun::settle).ok_or(DbError::NotFound)
    }

    pub async fn list_stats_runs(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        limit: i64,
    ) -> DbResult<Vec<StatsRun>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, StatsRun>(concat!(
            select_stats!(),
            "WHERE r.tenant_id = $1 AND r.project_id = $2 ORDER BY r.created_at DESC, r.id DESC LIMIT $3"
        ))
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(limit.clamp(1, 200))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v.into_iter().map(StatsRun::settle).collect())
    }

    pub async fn start_stats_run(&self, scope: &TenantScope, id: Uuid) -> DbResult<StatsRun> {
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query("UPDATE stats_runs SET status = 'running' WHERE tenant_id = $1 AND id = $2 AND status IN ('queued', 'running')")
            .bind(scope.tenant_id.as_uuid())
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.get_stats_run(scope, id).await
    }

    pub async fn finish_stats_run(
        &self,
        scope: &TenantScope,
        id: Uuid,
        o: &StatsOutcome,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE stats_runs SET status = $3, error_code = $4, error_message = $5, snapshots = $6, input_rows = $7,
                    input_key = $8, result = $9, engine = $10, output_sha256 = $11, elapsed_ms = $12, finished_at = now()
             WHERE tenant_id = $1 AND id = $2 AND status IN ('queued', 'running')",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(o.status)
        .bind(o.error_code.as_deref())
        .bind(o.error_message.as_deref())
        .bind(&o.snapshots)
        .bind(o.input_rows)
        .bind(o.input_key.as_deref())
        .bind(&o.result)
        .bind(&o.engine)
        .bind(o.output_sha256.as_deref())
        .bind(o.elapsed_ms)
        .execute(&mut *tx)
        .await?;
        if n.rows_affected() == 0 {
            return Err(DbError::Conflict("stats run already finished".into()));
        }
        // The run's outcome (US-10.2); its request is audited as `stats.run`.
        let ev = if o.status == "succeeded" {
            AuditEvent::success("stats.complete", "stats_run", id)
        } else {
            AuditEvent::failure("stats.complete", "stats_run", id)
        };
        let ev = ev.with_metadata(serde_json::json!({
            "status": o.status, "error_code": o.error_code, "input_rows": o.input_rows,
            "output_sha256": o.output_sha256, "snapshots": o.snapshots, "elapsed_ms": o.elapsed_ms,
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
