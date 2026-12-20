//! Job queue repository (JOB-1). Tenant-facing functions take a `TenantScope`;
//! worker functions run on a connection whose role is a member of
//! `rdl_worker` and are *fenced* by `lease_owner`: a worker that lost its
//! lease (expired, reclaimed by another worker) can no longer change the job.

use crate::audit::{self, AuditEvent, Outcome};
use crate::{Db, DbError, DbResult, set_context};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Job {
    pub id: Uuid,
    pub tenant_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub project_id: Option<Uuid>,
    pub actor_id: Uuid,
    pub kind: String,
    #[serde(skip)]
    pub idempotency_key: String,
    #[cfg_attr(feature = "openapi", schema(value_type = JobStatus))]
    pub status: String,
    pub attempts: i32,
    pub max_attempts: i32,
    pub run_after: DateTime<Utc>,
    #[serde(skip)]
    pub lease_owner: Option<String>,
    #[serde(skip)]
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub cancel_requested: bool,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub progress: Option<f32>,
    #[serde(skip)]
    pub payload: serde_json::Value,
    #[cfg_attr(feature = "openapi", schema(required = true, value_type = Option<std::collections::HashMap<String, serde_json::Value>>))]
    pub result: Option<serde_json::Value>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub finished_at: Option<DateTime<Utc>>,
}

/// Documentation-only enum for `jobs.status`.
#[cfg(feature = "openapi")]
#[derive(utoipa::ToSchema)]
#[schema(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl Job {
    pub fn is_terminal(&self) -> bool {
        matches!(self.status.as_str(), "succeeded" | "failed" | "cancelled")
    }
}

#[derive(Debug, Clone)]
pub struct NewJob {
    pub kind: String,
    /// Same key + tenant returns the existing job instead of creating another.
    pub idempotency_key: String,
    pub project_id: Option<ProjectId>,
    pub payload: serde_json::Value,
    pub max_attempts: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailOutcome {
    Retrying { run_after: DateTime<Utc> },
    Failed,
}

/// Retry delay after `attempts` failed attempts: 5 s, 10 s, 20 s … capped at 10 min.
pub fn backoff_secs(attempts: i32) -> i64 {
    let exp = attempts.clamp(1, 20) - 1;
    (5_i64 << exp.min(10)).min(600)
}

impl Db {
    /// Idempotent enqueue. Returns the job and whether it was newly created.
    pub async fn enqueue_job(&self, scope: &TenantScope, j: NewJob) -> DbResult<(Job, bool)> {
        if !(1..=20).contains(&j.max_attempts) {
            return Err(DbError::Invalid("max_attempts".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let created = sqlx::query_as::<_, Job>(
            "INSERT INTO jobs (id, tenant_id, project_id, actor_id, kind, idempotency_key, payload, max_attempts)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (tenant_id, idempotency_key) DO NOTHING
             RETURNING *",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(j.project_id.map(|p| p.as_uuid()))
        .bind(scope.actor.as_uuid())
        .bind(&j.kind)
        .bind(&j.idempotency_key)
        .bind(&j.payload)
        .bind(j.max_attempts)
        .fetch_optional(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let (job, is_new) = match created {
            Some(job) => {
                let ev = AuditEvent::success("job.enqueue", "job", job.id)
                    .with_metadata(serde_json::json!({ "kind": job.kind }));
                audit::record(&mut tx, job.tenant_id, scope.actor.as_uuid(), &ev).await?;
                (job, true)
            }
            None => {
                let existing = sqlx::query_as::<_, Job>(
                    "SELECT * FROM jobs WHERE tenant_id = $1 AND idempotency_key = $2",
                )
                .bind(scope.tenant_id.as_uuid())
                .bind(&j.idempotency_key)
                .fetch_one(&mut *tx)
                .await?;
                (existing, false)
            }
        };
        tx.commit().await?;
        Ok((job, is_new))
    }

    pub async fn get_job(&self, scope: &TenantScope, id: Uuid) -> DbResult<Job> {
        let mut tx = self.tenant_tx(scope).await?;
        let j = sqlx::query_as::<_, Job>("SELECT * FROM jobs WHERE tenant_id = $1 AND id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
        tx.commit().await?;
        j.ok_or(DbError::NotFound)
    }

    pub async fn list_jobs(&self, scope: &TenantScope, limit: i64) -> DbResult<Vec<Job>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, Job>(
            "SELECT * FROM jobs WHERE tenant_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(limit.clamp(1, 200))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    /// A project's jobs of one kind, newest first.
    pub async fn list_project_jobs(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        kind: &str,
        limit: i64,
    ) -> DbResult<Vec<Job>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, Job>(
            "SELECT * FROM jobs WHERE tenant_id = $1 AND project_id = $2 AND kind = $3
             ORDER BY created_at DESC, id DESC LIMIT $4",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(kind)
        .bind(limit.clamp(1, 200))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    /// Cancel a job. Queued jobs are cancelled immediately; running jobs are
    /// flagged and stopped by their worker at the next heartbeat. Terminal
    /// jobs are returned unchanged (idempotent).
    pub async fn cancel_job(&self, scope: &TenantScope, id: Uuid) -> DbResult<Job> {
        let mut tx = self.tenant_tx(scope).await?;
        let job = sqlx::query_as::<_, Job>(
            "UPDATE jobs SET
                status = CASE WHEN status = 'queued' THEN 'cancelled' ELSE status END,
                finished_at = CASE WHEN status = 'queued' THEN now() ELSE finished_at END,
                cancel_requested = (status IN ('queued', 'running')) OR cancel_requested,
                updated_at = now()
             WHERE tenant_id = $1 AND id = $2
             RETURNING *",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        let ev = AuditEvent::success("job.cancel", "job", job.id)
            .with_metadata(serde_json::json!({ "status": job.status }));
        audit::record(&mut tx, job.tenant_id, scope.actor.as_uuid(), &ev).await?;
        tx.commit().await?;
        Ok(job)
    }

    // ---- worker side (rdl_worker role) ------------------------------------

    /// Re-queue (or fail, when out of attempts) jobs whose lease expired —
    /// i.e. whose worker crashed or stalled. Returns the number of jobs touched.
    pub async fn recover_expired_leases(&self) -> DbResult<u64> {
        let r = sqlx::query(
            "UPDATE jobs SET
                status = CASE WHEN attempts >= max_attempts THEN 'failed' ELSE 'queued' END,
                finished_at = CASE WHEN attempts >= max_attempts THEN now() ELSE NULL END,
                error = 'worker lease expired',
                lease_owner = NULL, lease_expires_at = NULL, run_after = now(), updated_at = now()
             WHERE status = 'running' AND lease_expires_at < now()",
        )
        .execute(self.pool())
        .await?;
        Ok(r.rows_affected())
    }

    /// Claim the next runnable job of one of `kinds`. `SKIP LOCKED` lets many
    /// workers poll concurrently without ever claiming the same job twice.
    pub async fn claim_job(
        &self,
        owner: &str,
        kinds: &[String],
        lease_secs: i64,
    ) -> DbResult<Option<Job>> {
        self.recover_expired_leases().await?;
        let job = sqlx::query_as::<_, Job>(
            "UPDATE jobs SET status = 'running', attempts = attempts + 1, lease_owner = $1,
                    lease_expires_at = now() + make_interval(secs => $2), updated_at = now(), error = NULL
             WHERE id = (
                 SELECT id FROM jobs
                  WHERE status = 'queued' AND run_after <= now() AND kind = ANY($3)
                    AND jobs_tenant_active(tenant_id)
                  ORDER BY run_after, id
                  FOR UPDATE SKIP LOCKED
                  LIMIT 1)
             RETURNING *",
        )
        .bind(owner)
        .bind(lease_secs as f64)
        .bind(kinds)
        .fetch_optional(self.pool())
        .await?;
        Ok(job)
    }

    /// Extend the lease and record progress. Returns `cancel_requested`.
    pub async fn heartbeat_job(
        &self,
        id: Uuid,
        owner: &str,
        lease_secs: i64,
        progress: Option<f32>,
    ) -> DbResult<bool> {
        let r: Option<bool> = sqlx::query_scalar(
            "UPDATE jobs SET lease_expires_at = now() + make_interval(secs => $3),
                    progress = COALESCE($4, progress), updated_at = now()
             WHERE id = $1 AND lease_owner = $2 AND status = 'running'
             RETURNING cancel_requested",
        )
        .bind(id)
        .bind(owner)
        .bind(lease_secs as f64)
        .bind(progress.map(|p| p.clamp(0.0, 1.0)))
        .fetch_optional(self.pool())
        .await?;
        r.ok_or(DbError::LeaseLost)
    }

    pub async fn complete_job(
        &self,
        id: Uuid,
        owner: &str,
        result: &serde_json::Value,
    ) -> DbResult<()> {
        let r = sqlx::query(
            "UPDATE jobs SET status = 'succeeded', result = $3, progress = 1, finished_at = now(), updated_at = now(),
                    lease_owner = NULL, lease_expires_at = NULL
             WHERE id = $1 AND lease_owner = $2 AND status = 'running'",
        )
        .bind(id)
        .bind(owner)
        .bind(result)
        .execute(self.pool())
        .await
        .map_err(DbError::from_sqlx)?;
        if r.rows_affected() == 0 {
            return Err(DbError::LeaseLost);
        }
        Ok(())
    }

    pub async fn mark_job_cancelled(&self, id: Uuid, owner: &str) -> DbResult<()> {
        let r = sqlx::query(
            "UPDATE jobs SET status = 'cancelled', finished_at = now(), updated_at = now(),
                    lease_owner = NULL, lease_expires_at = NULL
             WHERE id = $1 AND lease_owner = $2 AND status = 'running'",
        )
        .bind(id)
        .bind(owner)
        .execute(self.pool())
        .await?;
        if r.rows_affected() == 0 {
            return Err(DbError::LeaseLost);
        }
        Ok(())
    }

    /// Record a failed attempt. Retries with backoff while attempts remain and
    /// the error is retryable; otherwise fails terminally and audits it in the
    /// job's tenant.
    pub async fn fail_job(
        &self,
        job: &Job,
        owner: &str,
        error: &str,
        retryable: bool,
    ) -> DbResult<FailOutcome> {
        let error: String = error.chars().take(2000).collect();
        let mut tx = self.pool().begin().await?;
        let terminal = !retryable || job.attempts >= job.max_attempts;
        let row: Option<(String, DateTime<Utc>)> = sqlx::query_as(
            "UPDATE jobs SET
                status = CASE WHEN $4 THEN 'failed' ELSE 'queued' END,
                finished_at = CASE WHEN $4 THEN now() ELSE NULL END,
                run_after = CASE WHEN $4 THEN run_after ELSE now() + make_interval(secs => $5) END,
                error = $3, lease_owner = NULL, lease_expires_at = NULL, updated_at = now()
             WHERE id = $1 AND lease_owner = $2 AND status = 'running'
             RETURNING status, run_after",
        )
        .bind(job.id)
        .bind(owner)
        .bind(&error)
        .bind(terminal)
        .bind(backoff_secs(job.attempts) as f64)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((status, run_after)) = row else {
            return Err(DbError::LeaseLost);
        };
        if terminal {
            set_context(&mut tx, Some(job.tenant_id), Some(job.actor_id)).await?;
            let ev = AuditEvent {
                action: "job.fail",
                resource_type: "job",
                resource_id: Some(job.id),
                outcome: Outcome::Failure,
                metadata: serde_json::json!({ "kind": job.kind, "attempts": job.attempts }),
            };
            audit::record(&mut tx, job.tenant_id, job.actor_id, &ev).await?;
        }
        tx.commit().await?;
        Ok(if status == "failed" {
            FailOutcome::Failed
        } else {
            FailOutcome::Retrying { run_after }
        })
    }
}
