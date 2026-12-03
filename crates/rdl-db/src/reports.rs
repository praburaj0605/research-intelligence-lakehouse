//! Reports (M6: US-9.4, US-9.5).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use sqlx::AssertSqlSafe;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Report {
    pub id: Uuid,
    pub project_id: Uuid,
    pub created_by: Uuid,
    pub title: String,
    /// `research_report` or `blank`.
    pub template: String,
    /// `draft` (editable) or `final` (frozen).
    pub status: String,
    /// Ordered blocks: `{type: "text", heading, body}` or `{type: "stats_run" | "query_run" | "copilot", id, note}`.
    #[cfg_attr(feature = "openapi", schema(value_type = Vec<std::collections::HashMap<String, serde_json::Value>>))]
    pub blocks: serde_json::Value,
    /// SHA-256 of the frozen document (final reports).
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub document_sha256: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub finalized_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    pub frozen: Option<serde_json::Value>,
}

impl Db {
    pub async fn create_report(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        title: &str,
        template: &str,
        blocks: &serde_json::Value,
    ) -> DbResult<Report> {
        let mut tx = self.tenant_tx(scope).await?;
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO reports (id, tenant_id, project_id, created_by, title, template, blocks) VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(scope.actor.as_uuid())
        .bind(title)
        .bind(template)
        .bind(blocks)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("report.create", "report", id)
            .with_metadata(serde_json::json!({ "template": template }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.get_report(scope, id).await
    }

    pub async fn get_report(&self, scope: &TenantScope, id: Uuid) -> DbResult<Report> {
        let mut tx = self.tenant_tx(scope).await?;
        let r =
            sqlx::query_as::<_, Report>("SELECT * FROM reports WHERE tenant_id = $1 AND id = $2")
                .bind(scope.tenant_id.as_uuid())
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;
        tx.commit().await?;
        r.ok_or(DbError::NotFound)
    }

    pub async fn list_reports(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Vec<Report>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, Report>(
            "SELECT * FROM reports WHERE tenant_id = $1 AND project_id = $2 ORDER BY updated_at DESC, id DESC LIMIT 100",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    /// Change a draft's title and blocks. A final report cannot change (409).
    pub async fn update_report(
        &self,
        scope: &TenantScope,
        id: Uuid,
        title: &str,
        blocks: &serde_json::Value,
    ) -> DbResult<Report> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE reports SET title = $3, blocks = $4, updated_at = now() WHERE tenant_id = $1 AND id = $2 AND status = 'draft'",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(title)
        .bind(blocks)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        if n.rows_affected() == 0 {
            tx.commit().await?;
            self.get_report(scope, id).await?;
            return Err(DbError::Conflict(
                "report is final and cannot be changed".into(),
            ));
        }
        let ev = AuditEvent::success("report.update", "report", id)
            .with_metadata(serde_json::json!({ "blocks": blocks.as_array().map(|a| a.len()) }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.get_report(scope, id).await
    }

    /// Freeze a draft with its resolved document.
    pub async fn finalize_report(
        &self,
        scope: &TenantScope,
        id: Uuid,
        frozen: &serde_json::Value,
        sha256: &str,
    ) -> DbResult<Report> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE reports SET status = 'final', frozen = $3, document_sha256 = $4, finalized_at = now(), updated_at = now()
             WHERE tenant_id = $1 AND id = $2 AND status = 'draft'",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(frozen)
        .bind(sha256)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        if n.rows_affected() == 0 {
            tx.commit().await?;
            self.get_report(scope, id).await?;
            return Err(DbError::Conflict("report is already final".into()));
        }
        let ev = AuditEvent::success("report.finalize", "report", id)
            .with_metadata(serde_json::json!({ "document_sha256": sha256 }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.get_report(scope, id).await
    }
}

// ── Sharing final reports (TD-067) ──────────────────────────────────────

/// A link to a final report's frozen document. The token itself is never stored.
#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ReportShare {
    pub id: Uuid,
    pub report_id: Uuid,
    /// `organisation` (members sign in) or `link` (anyone with the link).
    pub audience: String,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub revoked_at: Option<DateTime<Utc>>,
    pub view_count: i32,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub last_viewed_at: Option<DateTime<Utc>>,
}

/// What a live share opens.
#[derive(Debug, Clone)]
pub struct OpenedShare {
    pub tenant_id: Uuid,
    pub report_id: Uuid,
    pub audience: String,
    pub title: String,
    pub frozen: serde_json::Value,
    pub document_sha256: String,
    /// The report read a table now labelled sensitive or restricted: never shown publicly.
    pub public_blocked: bool,
}

const SHARE_COLUMNS: &str = "id, report_id, audience, created_by, created_at, expires_at, revoked_at, view_count, last_viewed_at";

impl Db {
    /// Share a final report for `days` days. Audited `report.share`.
    pub async fn create_report_share(
        &self,
        scope: &TenantScope,
        report_id: Uuid,
        audience: &str,
        days: i64,
        token: &str,
    ) -> DbResult<ReportShare> {
        if !matches!(audience, "organisation" | "link") {
            return Err(DbError::Invalid("audience".into()));
        }
        if !(1..=365).contains(&days) {
            return Err(DbError::Invalid("expires_in_days must be 1 to 365".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let (project, status): (Uuid, String) = sqlx::query_as(
            "SELECT project_id, status FROM reports WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(report_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        if status != "final" {
            return Err(DbError::Conflict(
                "Only a final report can be shared: finalize it first.".into(),
            ));
        }
        let share = sqlx::query_as::<_, ReportShare>(AssertSqlSafe(format!(
            "INSERT INTO report_shares (id, tenant_id, project_id, report_id, token_sha256, audience, created_by, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, now() + make_interval(days => $8)) RETURNING {SHARE_COLUMNS}"
        )))
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(project)
        .bind(report_id)
        .bind(crate::agents::token_hash(token))
        .bind(audience)
        .bind(scope.actor.as_uuid())
        .bind(days as i32)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("report.share", "report", report_id)
            .with_metadata(serde_json::json!({ "share_id": share.id, "audience": audience, "expires_at": share.expires_at }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(share)
    }

    pub async fn list_report_shares(
        &self,
        scope: &TenantScope,
        report_id: Uuid,
    ) -> DbResult<Vec<ReportShare>> {
        let mut tx = self.tenant_tx(scope).await?;
        let rows = sqlx::query_as::<_, ReportShare>(AssertSqlSafe(format!(
            "SELECT {SHARE_COLUMNS} FROM report_shares WHERE tenant_id = $1 AND report_id = $2 ORDER BY created_at DESC"
        )))
        .bind(scope.tenant_id.as_uuid())
        .bind(report_id)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    /// Stop a share at once. Audited `report.unshare`.
    pub async fn revoke_report_share(
        &self,
        scope: &TenantScope,
        report_id: Uuid,
        share_id: Uuid,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE report_shares SET revoked_at = now()
              WHERE tenant_id = $1 AND report_id = $2 AND id = $3 AND revoked_at IS NULL",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(report_id)
        .bind(share_id)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?
        .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("report.unshare", "report", report_id)
            .with_metadata(serde_json::json!({ "share_id": share_id }));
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

    /// The frozen report a live share token opens (counting the view), or `None`.
    pub async fn open_report_share(&self, token: &str) -> DbResult<Option<OpenedShare>> {
        let row: Option<(Uuid, Uuid, String, String, serde_json::Value, String, bool)> = sqlx::query_as(
            "SELECT tenant_id, report_id, audience, title, frozen, document_sha256, public_blocked \
             FROM app_open_report_share($1)",
        )
        .bind(crate::agents::token_hash(token))
        .fetch_optional(self.pool())
        .await?;
        Ok(row.map(
            |(tenant_id, report_id, audience, title, frozen, document_sha256, public_blocked)| {
                OpenedShare {
                    tenant_id,
                    report_id,
                    audience,
                    title,
                    frozen,
                    document_sha256,
                    public_blocked,
                }
            },
        ))
    }
}
