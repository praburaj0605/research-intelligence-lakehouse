//! Support break-glass (AM-5.1, TD-081). Organisation side: the switch and the
//! owner's decisions. Platform side: staff ask, and see their own requests.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::routes::{scope_for, scope_owner};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rdl_core::Action;
use rdl_db::{MySupportRequest, SupportDecision, SupportRequest};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/support-access",
            get(get_switch).put(set_switch),
        )
        .route(
            "/v1/tenants/{tenant_id}/support-requests",
            get(list_requests),
        )
        .route(
            "/v1/tenants/{tenant_id}/support-requests/{id}/approve",
            post(approve),
        )
        .route(
            "/v1/tenants/{tenant_id}/support-requests/{id}/deny",
            post(deny),
        )
        .route(
            "/v1/tenants/{tenant_id}/support-requests/{id}/revoke",
            post(revoke),
        )
        .route(
            "/v1/platform/support-requests",
            get(my_requests).post(request_access),
        )
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct SupportSwitch {
    /// When on, platform support staff may ask for time-boxed, read-only access.
    enabled: bool,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/support-access", operation_id = "support_get_switch", tag = "support",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = SupportSwitch), (status = 403, body = crate::error::ErrorBody)))]
pub async fn get_switch(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
) -> ApiResult<Json<SupportSwitch>> {
    let scope = scope_for(&s, &u, t, Action::TenantManageSettings).await?;
    Ok(Json(SupportSwitch {
        enabled: s.db.support_access_enabled(&scope).await?,
    }))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/support-access", operation_id = "support_set_switch", tag = "support",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = SupportSwitch,
    responses((status = 200, description = "Set (audited `tenant.support_access`; owners only; off revokes open grants)", body = SupportSwitch),
              (status = 403, body = crate::error::ErrorBody)))]
pub async fn set_switch(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
    Json(b): Json<SupportSwitch>,
) -> ApiResult<Json<SupportSwitch>> {
    let scope = scope_owner(&s, &u, t, Action::TenantManageSettings).await?;
    s.db.set_support_access(&scope, b.enabled).await?;
    Ok(Json(b))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/support-requests", operation_id = "support_list_requests", tag = "support",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = Vec<SupportRequest>), (status = 403, body = crate::error::ErrorBody)))]
pub async fn list_requests(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
) -> ApiResult<Json<Vec<SupportRequest>>> {
    let scope = scope_for(&s, &u, t, Action::TenantManageSettings).await?;
    Ok(Json(s.db.list_support_requests(&scope).await?))
}

async fn decide(
    s: AppState,
    u: AuthUser,
    t: Uuid,
    id: Uuid,
    d: SupportDecision,
) -> ApiResult<StatusCode> {
    let scope = scope_owner(&s, &u, t, Action::TenantManageSettings).await?;
    s.db.decide_support_request(&scope, id, d).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/support-requests/{id}/approve", operation_id = "support_approve", tag = "support",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("id" = Uuid, Path, description = "Request id")),
    responses((status = 204, description = "Approved: a read-only membership ends when the window does (audited `support.approve`; owners only)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody)))]
pub async fn approve(
    State(s): State<AppState>,
    u: AuthUser,
    Path((t, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    decide(s, u, t, id, SupportDecision::Approve).await
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/support-requests/{id}/deny", operation_id = "support_deny", tag = "support",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("id" = Uuid, Path, description = "Request id")),
    responses((status = 204, description = "Denied (audited `support.deny`; owners only)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody)))]
pub async fn deny(
    State(s): State<AppState>,
    u: AuthUser,
    Path((t, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    decide(s, u, t, id, SupportDecision::Deny).await
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/support-requests/{id}/revoke", operation_id = "support_revoke", tag = "support",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("id" = Uuid, Path, description = "Request id")),
    responses((status = 204, description = "Revoked at once (audited `support.revoke`; owners only)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody)))]
pub async fn revoke(
    State(s): State<AppState>,
    u: AuthUser,
    Path((t, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    decide(s, u, t, id, SupportDecision::Revoke).await
}

#[derive(Deserialize, ToSchema)]
pub struct NewSupportRequest {
    tenant_id: Uuid,
    /// 10 to 500 characters; shown to the organisation's owners.
    reason: String,
    /// How long access lasts once approved: 15 to 240.
    minutes: i32,
}

#[derive(Serialize, ToSchema)]
pub struct SupportRequestCreated {
    id: Uuid,
}

#[utoipa::path(post, path = "/v1/platform/support-requests", operation_id = "platform_request_support", tag = "support",
    request_body = NewSupportRequest,
    responses((status = 201, description = "Requested (audited in both logs); an owner must approve", body = SupportRequestCreated),
              (status = 403, body = crate::error::ErrorBody), (status = 404, description = "Organisation does not allow support access", body = crate::error::ErrorBody),
              (status = 409, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn request_access(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<NewSupportRequest>,
) -> ApiResult<(StatusCode, Json<SupportRequestCreated>)> {
    let id =
        s.db.platform_support_request(u.user_id, b.tenant_id, &b.reason, b.minutes)
            .await?;
    Ok((StatusCode::CREATED, Json(SupportRequestCreated { id })))
}

#[utoipa::path(get, path = "/v1/platform/support-requests", operation_id = "platform_my_support_requests", tag = "support",
    responses((status = 200, body = Vec<MySupportRequest>), (status = 403, body = crate::error::ErrorBody)))]
pub async fn my_requests(
    State(s): State<AppState>,
    u: AuthUser,
) -> ApiResult<Json<Vec<MySupportRequest>>> {
    Ok(Json(s.db.platform_support_mine(u.user_id).await?))
}
