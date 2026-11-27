//! A project's activity feed (US-3.4, TD-042).

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::routes::scope_for;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use rdl_core::{Action, ProjectId};
use rdl_db::ActivityEvent;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/v1/tenants/{tenant_id}/projects/{project_id}/activity",
        get(project_activity),
    )
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct ActivityQuery {
    /// Events strictly before this time (the previous page's `next_before`).
    pub before: Option<chrono::DateTime<chrono::Utc>>,
    /// 1 to 100; default 30.
    pub limit: Option<i64>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ActivityPage {
    pub events: Vec<ActivityEvent>,
    /// Pass as `before` for the next page; null on the last page.
    #[schema(required = true)]
    pub next_before: Option<chrono::DateTime<chrono::Utc>>,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/activity", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id"), ActivityQuery),
    responses((status = 200, description = "What was done in the project, newest first", body = ActivityPage),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn project_activity(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Query(q): Query<ActivityQuery>,
) -> ApiResult<Json<ActivityPage>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    let limit = q.limit.unwrap_or(30).clamp(1, 100);
    let events =
        s.db.project_activity(&scope, project, q.before, limit)
            .await?;
    // Events sharing the last timestamp could straddle pages; such ties are
    // rare (microsecond timestamps) and only repeat or skip within that instant.
    let next_before = (events.len() as i64 == limit)
        .then(|| events.last().map(|e| e.at))
        .flatten();
    Ok(Json(ActivityPage {
        events,
        next_before,
    }))
}
