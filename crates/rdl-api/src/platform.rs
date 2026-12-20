//! Platform operations (AM-1, TD-072): operator roles, organisation
//! provisioning and lifecycle, and the platform audit log. None of the platform
//! roles reads research data. Each call is checked again inside the database
//! (migration 0041), so a bug here cannot grant a platform privilege.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use rdl_db::{DbError, PlatformAuditEntry, PlatformMember, PlatformTenant};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/platform/me", get(platform_me))
        .route("/v1/platform/bootstrap", post(platform_bootstrap))
        .route("/v1/platform/members", get(list_members).put(set_member))
        .route(
            "/v1/platform/tenants",
            get(list_tenants).post(create_tenant),
        )
        .route("/v1/platform/tenants/{tenant_id}/status", post(set_status))
        .route("/v1/platform/audit", get(list_audit))
        .route("/v1/platform/usage", get(list_usage))
}

/// A platform call by someone without the platform role is a plain 403.
fn deny(e: DbError) -> ApiError {
    match e {
        DbError::Forbidden => ApiError::Forbidden,
        DbError::Conflict(m) => ApiError::Conflict(m),
        e => e.into(),
    }
}

#[derive(Serialize, ToSchema)]
pub struct PlatformMe {
    /// `platform_owner`, `platform_operator`, `platform_auditor`, `support`, or none.
    role: Option<String>,
}

#[utoipa::path(get, path = "/v1/platform/me", tag = "platform",
    responses((status = 200, body = PlatformMe), (status = 401, body = crate::error::ErrorBody)))]
pub async fn platform_me(State(s): State<AppState>, u: AuthUser) -> ApiResult<Json<PlatformMe>> {
    Ok(Json(PlatformMe {
        role: s.db.platform_role(u.user_id).await?,
    }))
}

#[utoipa::path(post, path = "/v1/platform/bootstrap", tag = "platform",
    responses((status = 200, description = "Caller is now the first platform owner (audited `platform_member.set`)", body = PlatformMe),
              (status = 403, description = "Email is not on the bootstrap list", body = crate::error::ErrorBody),
              (status = 409, description = "A platform owner already exists", body = crate::error::ErrorBody)))]
pub async fn platform_bootstrap(
    State(s): State<AppState>,
    u: AuthUser,
) -> ApiResult<Json<PlatformMe>> {
    let listed = u.verified_email.as_deref().is_some_and(|e| {
        s.settings
            .platform
            .bootstrap_owner_emails
            .iter()
            .any(|b| b.trim().eq_ignore_ascii_case(e))
    });
    if !listed {
        return Err(ApiError::Forbidden);
    }
    if !s.db.platform_bootstrap(u.user_id).await.map_err(deny)? {
        return Err(ApiError::Conflict("already has a platform owner".into()));
    }
    Ok(Json(PlatformMe {
        role: s.db.platform_role(u.user_id).await?,
    }))
}

#[utoipa::path(get, path = "/v1/platform/members", operation_id = "platform_list_members", tag = "platform",
    responses((status = 200, body = [PlatformMember]), (status = 403, body = crate::error::ErrorBody)))]
pub async fn list_members(
    State(s): State<AppState>,
    u: AuthUser,
) -> ApiResult<Json<Vec<PlatformMember>>> {
    Ok(Json(s.db.platform_members(u.user_id).await.map_err(deny)?))
}

#[derive(Deserialize, ToSchema)]
pub struct SetPlatformMember {
    email: String,
    /// One of the platform roles, or null to remove the person.
    role: Option<String>,
}

#[utoipa::path(put, path = "/v1/platform/members", operation_id = "platform_set_member", tag = "platform", request_body = SetPlatformMember,
    responses((status = 204, description = "Set (audited `platform_member.set`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, description = "No such user", body = crate::error::ErrorBody),
              (status = 409, description = "Would remove the last platform owner", body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn set_member(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<SetPlatformMember>,
) -> ApiResult<StatusCode> {
    s.db.platform_set_member(u.user_id, &b.email, b.role.as_deref())
        .await
        .map_err(deny)?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/v1/platform/tenants", operation_id = "platform_list_tenants", tag = "platform",
    responses((status = 200, description = "Organisations with plan, status and counts; no research data", body = [PlatformTenant]),
              (status = 403, body = crate::error::ErrorBody)))]
pub async fn list_tenants(
    State(s): State<AppState>,
    u: AuthUser,
) -> ApiResult<Json<Vec<PlatformTenant>>> {
    Ok(Json(s.db.platform_tenants(u.user_id).await.map_err(deny)?))
}

#[utoipa::path(get, path = "/v1/platform/usage", operation_id = "platform_usage", tag = "platform",
    responses((status = 200, description = "Query counts per organisation; no research data", body = [rdl_db::PlatformUsage]),
              (status = 403, body = crate::error::ErrorBody)))]
pub async fn list_usage(
    State(s): State<AppState>,
    u: AuthUser,
) -> ApiResult<Json<Vec<rdl_db::PlatformUsage>>> {
    Ok(Json(s.db.platform_usage(u.user_id).await.map_err(deny)?))
}

#[derive(Deserialize, ToSchema)]
pub struct CreatePlatformTenant {
    name: String,
    /// `standard`, `research` or `enterprise`.
    plan: Option<String>,
    /// The first admin. Joins when they sign in with this verified email.
    owner_email: String,
}

#[derive(Serialize, ToSchema)]
pub struct Created {
    id: Uuid,
}

#[utoipa::path(post, path = "/v1/platform/tenants", operation_id = "platform_create_tenant", tag = "platform", request_body = CreatePlatformTenant,
    responses((status = 201, description = "Organisation created, first admin invited (audited `tenant.provision` in both logs)", body = Created),
              (status = 403, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn create_tenant(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<CreatePlatformTenant>,
) -> ApiResult<(StatusCode, Json<Created>)> {
    let id =
        s.db.platform_create_tenant(
            u.user_id,
            &b.name,
            b.plan.as_deref().unwrap_or("standard"),
            &b.owner_email,
        )
        .await
        .map_err(deny)?;
    // AM-1.9: tell the first admin. A mail problem never undoes the provisioning.
    if s.settings.email.enabled() {
        let scope = rdl_core::TenantScope {
            tenant_id: rdl_core::TenantId(id),
            actor: u.user_id,
            role: rdl_core::Role::TenantAdmin,
        };
        match s
            .db
            .pending_invitation_id(u.user_id, id, &b.owner_email)
            .await
        {
            Ok(Some(inv)) => {
                if let Err(e) =
                    crate::routes::enqueue_invitation_email_as(&s, &scope, inv, true).await
                {
                    tracing::warn!(error = ?e, "first-admin email not queued");
                }
            }
            other => tracing::warn!(?other, "first-admin invitation not found for email"),
        }
    }
    Ok((StatusCode::CREATED, Json(Created { id })))
}

#[derive(Deserialize, ToSchema)]
pub struct SetStatus {
    /// `active`, `suspended` or `pending_deletion` (30-day grace; `active` cancels it).
    status: String,
    /// Required to suspend or schedule deletion; shown to the organisation's admins.
    reason: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct StatusChanged {
    status: String,
}

#[utoipa::path(post, path = "/v1/platform/tenants/{tenant_id}/status", tag = "platform",
    params(("tenant_id" = Uuid, Path, description = "Organisation id")), request_body = SetStatus,
    responses((status = 200, body = StatusChanged), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, description = "Transition not allowed", body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn set_status(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<SetStatus>,
) -> ApiResult<Json<StatusChanged>> {
    let status =
        s.db.platform_set_tenant_status(u.user_id, tenant_id, &b.status, b.reason.as_deref())
            .await
            .map_err(deny)?;
    Ok(Json(StatusChanged { status }))
}

#[derive(Deserialize, IntoParams)]
pub struct AuditQuery {
    limit: Option<i32>,
    before: Option<DateTime<Utc>>,
}

#[utoipa::path(get, path = "/v1/platform/audit", operation_id = "platform_list_audit", tag = "platform", params(AuditQuery),
    responses((status = 200, body = [PlatformAuditEntry]), (status = 403, body = crate::error::ErrorBody)))]
pub async fn list_audit(
    State(s): State<AppState>,
    u: AuthUser,
    Query(q): Query<AuditQuery>,
) -> ApiResult<Json<Vec<PlatformAuditEntry>>> {
    Ok(Json(
        s.db.platform_audit(u.user_id, q.limit.unwrap_or(50), q.before)
            .await
            .map_err(deny)?,
    ))
}
