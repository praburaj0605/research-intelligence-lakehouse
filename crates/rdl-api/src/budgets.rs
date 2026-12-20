//! Fair share, project budgets and usage (AM-4.2, AM-4.3, TD-083).

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::project_members::can_manage;
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId};
use rdl_db::Usage;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/fair-share",
            get(get_share).put(set_share),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/budget",
            put(set_budget),
        )
        .route("/v1/tenants/{tenant_id}/usage", get(usage))
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct Limit {
    /// Queries per UTC day; null removes the limit.
    #[schema(required = true)]
    queries_per_day: Option<i32>,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/fair-share", operation_id = "fair_share_get", tag = "usage",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = Limit), (status = 403, body = crate::error::ErrorBody)))]
pub async fn get_share(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
) -> ApiResult<Json<Limit>> {
    let scope = scope_for(&s, &u, t, Action::TenantManageSettings).await?;
    Ok(Json(Limit {
        queries_per_day: s.db.fair_share(&scope).await?,
    }))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/fair-share", operation_id = "fair_share_set", tag = "usage",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = Limit,
    responses((status = 200, description = "Per-person daily limit set (audited `tenant_quotas.fair_share`)", body = Limit),
              (status = 403, body = crate::error::ErrorBody), (status = 422, description = "Above the organisation's own limit", body = crate::error::ErrorBody)))]
pub async fn set_share(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
    Json(b): Json<Limit>,
) -> ApiResult<Json<Limit>> {
    let scope = scope_for(&s, &u, t, Action::TenantManageSettings).await?;
    s.db.set_fair_share(&scope, b.queries_per_day).await?;
    Ok(Json(b))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/projects/{project_id}/budget", operation_id = "project_budget_set", tag = "usage",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = Limit,
    responses((status = 200, description = "Daily query budget for the project (audited `project.budget`); project owners and admins", body = Limit),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn set_budget(
    State(s): State<AppState>,
    u: AuthUser,
    Path((t, p)): Path<(Uuid, Uuid)>,
    Json(b): Json<Limit>,
) -> ApiResult<Json<Limit>> {
    let scope = scope_for(&s, &u, t, Action::ProjectUpdate).await?;
    let (ok, _) = can_manage(&s, &scope, ProjectId(p)).await?;
    if !ok {
        return Err(ApiError::Forbidden);
    }
    s.db.set_project_budget(&scope, ProjectId(p), b.queries_per_day)
        .await?;
    Ok(Json(b))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/usage", operation_id = "usage_get", tag = "usage",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, description = "Today's queries (UTC) against the organisation limit, with per-person and per-project lines; `alert` is true at 80 percent", body = Usage),
              (status = 403, body = crate::error::ErrorBody)))]
pub async fn usage(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
) -> ApiResult<Json<Usage>> {
    let scope = scope_for(&s, &u, t, Action::TenantManageSettings).await?;
    Ok(Json(s.db.usage(&scope).await?))
}

pub(crate) fn breach(msg: String) -> ApiError {
    ApiError::Status(StatusCode::TOO_MANY_REQUESTS, "quota_exceeded", msg)
}
