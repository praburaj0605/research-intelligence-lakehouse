//! A project's activity feed (US-3.4, TD-042): what was done in the project,
//! newest first, read from the project's own records. RLS and project
//! visibility apply as for every table it reads. Reads (previews, profile
//! views) are not activity; they stay in the audit log for admins.

use crate::{Db, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ActivityEvent {
    /// `upload`, `query`, `analysis`, `copilot`, `report`, `design` or `export`.
    pub kind: String,
    /// The record the event is about (file, run, report, item or export).
    pub id: Uuid,
    pub title: String,
    /// The record's status, where it has one.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub status: Option<String>,
    pub actor_id: Uuid,
    /// The actor's display name, or email when there is none.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub actor: Option<String>,
    pub at: DateTime<Utc>,
}

impl Db {
    /// Up to `limit` events before `before` (exclusive), newest first.
    pub async fn project_activity(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        before: Option<DateTime<Utc>>,
        limit: i64,
    ) -> DbResult<Vec<ActivityEvent>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, ActivityEvent>(concat!(
            "SELECT e.kind, e.id, e.title, e.status, e.actor_id, COALESCE(u.display_name, u.email) AS actor, e.at FROM (",
            " SELECT 'upload'::text AS kind, f.id, f.original_name AS title, f.status, f.created_by AS actor_id, f.created_at AS at",
            "   FROM dataset_files f WHERE f.tenant_id = $1 AND f.project_id = $2",
            " UNION ALL SELECT 'query', q.id, left(q.sql_text, 200), q.status, q.actor_id, q.created_at",
            "   FROM query_runs q WHERE q.tenant_id = $1 AND q.project_id = $2",
            " UNION ALL SELECT 'analysis', s.id, s.analysis || ' on ' || s.table_alias, s.status, s.actor_id, s.created_at",
            "   FROM stats_runs s WHERE s.tenant_id = $1 AND s.project_id = $2",
            " UNION ALL SELECT 'copilot', a.id, left(a.question, 200), a.status, a.actor_id, a.created_at",
            "   FROM ai_runs a WHERE a.tenant_id = $1 AND a.project_id = $2",
            " UNION ALL SELECT 'report', r.id, r.title, r.status, r.created_by, r.updated_at",
            "   FROM reports r WHERE r.tenant_id = $1 AND r.project_id = $2",
            " UNION ALL SELECT 'design', d.id, d.title, d.kind, d.updated_by, d.updated_at",
            "   FROM project_design_items d WHERE d.tenant_id = $1 AND d.project_id = $2",
            " UNION ALL SELECT 'export', j.id, 'Project export', j.status, j.actor_id, j.created_at",
            "   FROM jobs j WHERE j.tenant_id = $1 AND j.project_id = $2 AND j.kind = 'project.export'",
            ") e LEFT JOIN users u ON u.id = e.actor_id",
            " WHERE ($3::timestamptz IS NULL OR e.at < $3)",
            " ORDER BY e.at DESC, e.id DESC LIMIT $4"
        ))
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(before)
        .bind(limit.clamp(1, 100))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }
}
