//! Reports (M6: US-9.4, US-9.5).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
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
