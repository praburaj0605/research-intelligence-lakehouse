//! Archive, retention and deletion of projects (US-10.3; TD-032).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use rdl_core::{ProjectId, TenantId, TenantScope, UserId};
use uuid::Uuid;

/// Job kind that erases a project's tables, objects and rows.
pub const PROJECT_DELETE_JOB: &str = "project.delete";
/// Builds a project's export archive (US-10.3).
pub const PROJECT_EXPORT_JOB: &str = "project.export";

/// An archived project past its tenant's retention period.
#[derive(Debug, Clone, PartialEq)]
pub struct DueDeletion {
    pub tenant_id: TenantId,
    pub project_id: ProjectId,
    pub archived_by: Option<UserId>,
}

impl Db {
    /// Archive: the project becomes read-only. Refused while its jobs run.
    pub async fn archive_project(&self, scope: &TenantScope, project: ProjectId) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let active: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM jobs WHERE tenant_id = $1 AND project_id = $2 AND status IN ('queued', 'running')",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_one(&mut *tx)
        .await?;
        if active > 0 {
            return Err(DbError::Conflict(format!(
                "has {active} job(s) still running; archive it when they finish"
            )));
        }
        let n = sqlx::query(
            "UPDATE projects SET archived_at = now(), archived_by = $3, updated_at = now()
             WHERE tenant_id = $1 AND id = $2 AND archived_at IS NULL",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(scope.actor.as_uuid())
        .execute(&mut *tx)
        .await?;
        if n.rows_affected() == 0 {
            return Err(self
                .archive_state_error(&mut tx, scope, project, "is already archived")
                .await);
        }
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &AuditEvent::success("project.archive", "project", project.as_uuid()),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Restore an archived project (not once deletion was requested).
    pub async fn restore_project(&self, scope: &TenantScope, project: ProjectId) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE projects SET archived_at = NULL, archived_by = NULL, updated_at = now()
             WHERE tenant_id = $1 AND id = $2 AND archived_at IS NOT NULL AND deletion_requested_at IS NULL",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .execute(&mut *tx)
        .await?;
        if n.rows_affected() == 0 {
            return Err(self
                .archive_state_error(
                    &mut tx,
                    scope,
                    project,
                    "is not archived, or is being deleted",
                )
                .await);
        }
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &AuditEvent::success("project.restore", "project", project.as_uuid()),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn archive_state_error(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
        scope: &TenantScope,
        project: ProjectId,
        msg: &str,
    ) -> DbError {
        let exists: Result<Option<(Uuid,)>, _> =
            sqlx::query_as("SELECT id FROM projects WHERE tenant_id = $1 AND id = $2")
                .bind(scope.tenant_id.as_uuid())
                .bind(project.as_uuid())
                .fetch_optional(&mut **tx)
                .await;
        match exists {
            Ok(Some(_)) => DbError::Conflict(msg.into()),
            Ok(None) => DbError::NotFound,
            Err(e) => e.into(),
        }
    }

    /// Request erasure of an archived project: mark it and queue the deletion
    /// job. The job is tenant-level (no project id) so it outlives the project.
    pub async fn request_project_deletion(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        reason: &str,
    ) -> DbResult<Uuid> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE projects SET deletion_requested_at = now(), updated_at = now()
             WHERE tenant_id = $1 AND id = $2 AND archived_at IS NOT NULL AND deletion_requested_at IS NULL",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .execute(&mut *tx)
        .await?;
        if n.rows_affected() == 0 {
            return Err(self
                .archive_state_error(
                    &mut tx,
                    scope,
                    project,
                    "must be archived first (and not already being deleted)",
                )
                .await);
        }
        let job_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO jobs (id, tenant_id, project_id, actor_id, kind, idempotency_key, payload, max_attempts)
             VALUES ($1, $2, NULL, $3, $4, $5, $6, 10)",
        )
        .bind(job_id)
        .bind(scope.tenant_id.as_uuid())
        .bind(scope.actor.as_uuid())
        .bind(PROJECT_DELETE_JOB)
        .bind(format!("project-delete:{}", project.as_uuid()))
        .bind(serde_json::json!({ "project_id": project.as_uuid() }))
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("project.delete_request", "project", project.as_uuid())
            .with_metadata(serde_json::json!({ "job_id": job_id, "reason": reason }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(job_id)
    }

    /// Whether a project is marked for deletion (bypasses visibility: the
    /// deletion job must finish even if the requester has since lost access).
    pub async fn project_marked_for_deletion(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<bool> {
        let mut tx = self.tenant_tx(scope).await?;
        let v: Option<bool> = sqlx::query_scalar("SELECT deletion_requested_at IS NOT NULL FROM projects WHERE tenant_id = $1 AND id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(project.as_uuid())
            .fetch_optional(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(v.unwrap_or(false))
    }

    /// The final step of deletion: the project row and, by cascade, every row
    /// of the project. The audit trail is kept. Audited `project.delete`.
    pub async fn delete_project_rows(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        detail: serde_json::Value,
    ) -> DbResult<bool> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query("DELETE FROM projects WHERE tenant_id = $1 AND id = $2 AND deletion_requested_at IS NOT NULL")
            .bind(scope.tenant_id.as_uuid())
            .bind(project.as_uuid())
            .execute(&mut *tx)
            .await?;
        if n.rows_affected() > 0 {
            let ev = AuditEvent::success("project.delete", "project", project.as_uuid())
                .with_metadata(detail);
            audit::record(
                &mut tx,
                scope.tenant_id.as_uuid(),
                scope.actor.as_uuid(),
                &ev,
            )
            .await?;
        }
        tx.commit().await?;
        Ok(n.rows_affected() > 0)
    }

    /// Archived projects past retention, across tenants (worker sweep).
    pub async fn projects_due_for_deletion(&self, limit: i32) -> DbResult<Vec<DueDeletion>> {
        let rows: Vec<(Uuid, Uuid, Option<Uuid>)> = sqlx::query_as(
            "SELECT tenant_id, project_id, archived_by FROM app_projects_due_for_deletion($1)",
        )
        .bind(limit.clamp(1, 1000))
        .fetch_all(self.pool())
        .await?;
        Ok(rows
            .into_iter()
            .map(|(t, p, a)| DueDeletion {
                tenant_id: TenantId(t),
                project_id: ProjectId(p),
                archived_by: a.map(UserId),
            })
            .collect())
    }
}

impl Db {
    /// A project's whole history for its export archive (US-10.3): query
    /// runs, statistics runs, copilot runs (without internal drafts) and
    /// reports, oldest first, read in one transaction.
    pub async fn project_export_records(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<serde_json::Value> {
        let mut tx = self.tenant_tx(scope).await?;
        let v: serde_json::Value = sqlx::query_scalar(concat!(
            "SELECT jsonb_build_object(",
            " 'queries', COALESCE((SELECT jsonb_agg(to_jsonb(q) ORDER BY q.created_at) FROM query_runs q WHERE q.tenant_id = $1 AND q.project_id = $2), '[]'),",
            " 'stats_runs', COALESCE((SELECT jsonb_agg(to_jsonb(s) ORDER BY s.created_at) FROM stats_runs s WHERE s.tenant_id = $1 AND s.project_id = $2), '[]'),",
            " 'copilot_runs', COALESCE((SELECT jsonb_agg(to_jsonb(a) - 'draft' ORDER BY a.created_at) FROM ai_runs a WHERE a.tenant_id = $1 AND a.project_id = $2), '[]'),",
            " 'reports', COALESCE((SELECT jsonb_agg(to_jsonb(r) ORDER BY r.created_at) FROM reports r WHERE r.tenant_id = $1 AND r.project_id = $2), '[]'),",
            " 'design', COALESCE((SELECT jsonb_agg(to_jsonb(d) ORDER BY d.kind, d.position, d.created_at) FROM project_design_items d WHERE d.tenant_id = $1 AND d.project_id = $2), '[]'))"
        ))
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }
}

/// An organisation whose deletion grace period is over (AM-1.8).
#[derive(Debug, Clone, PartialEq)]
pub struct DueErasure {
    pub tenant_id: TenantId,
    /// A tenant admin to act as while erasing projects.
    pub admin_id: Option<UserId>,
}

impl Db {
    pub async fn tenants_due_for_erasure(&self, limit: i32) -> DbResult<Vec<DueErasure>> {
        let rows: Vec<(Uuid, Option<Uuid>)> =
            sqlx::query_as("SELECT tenant_id, admin_id FROM app_tenants_due_for_erasure($1)")
                .bind(limit.clamp(1, 100))
                .fetch_all(self.pool())
                .await?;
        Ok(rows
            .into_iter()
            .map(|(t, a)| DueErasure {
                tenant_id: TenantId(t),
                admin_id: a.map(UserId),
            })
            .collect())
    }

    /// Ids of every project of the organisation (scope must be an admin).
    pub async fn erasure_project_ids(&self, scope: &TenantScope) -> DbResult<Vec<ProjectId>> {
        let mut tx = self.tenant_tx(scope).await?;
        let ids: Vec<Uuid> = sqlx::query_scalar("SELECT id FROM projects WHERE tenant_id = $1")
            .bind(scope.tenant_id.as_uuid())
            .fetch_all(&mut *tx)
            .await?;
        sqlx::query("UPDATE projects SET archived_at = COALESCE(archived_at, now()), archived_by = COALESCE(archived_by, $2), deletion_requested_at = now() WHERE tenant_id = $1 AND deletion_requested_at IS NULL")
            .bind(scope.tenant_id.as_uuid())
            .bind(scope.actor.as_uuid())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(ids.into_iter().map(ProjectId).collect())
    }

    /// Final step: remove every remaining row of the organisation and leave a
    /// tombstone. Returns the number of rows removed.
    pub async fn erase_tenant_rows(&self, tenant: TenantId) -> DbResult<i32> {
        let n: i32 = sqlx::query_scalar("SELECT tenant_erase_rows($1)")
            .bind(tenant.as_uuid())
            .fetch_one(self.pool())
            .await
            .map_err(DbError::from_sqlx)?;
        Ok(n)
    }
}
