//! Organisation members (TD-050): list members and pending invitations, change a
//! role, remove a member, withdraw an invitation. All require `membership.manage`.
//! Invitations are created by `POST /v1/tenants/{tenant_id}/members` (routes.rs, which
//! also mounts the list handler on the same path).

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{post, put};
use axum::{Json, Router};
use rdl_core::{Action, Role};
use rdl_db::{TenantMember, TenantMembers};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/members/{user_id}",
            put(set_tenant_member_role).delete(remove_tenant_member),
        )
        .route(
            "/v1/tenants/{tenant_id}/invitations/revoke",
            post(revoke_invitation),
        )
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/members", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, description = "Members and pending invitations (admins only)", body = TenantMembers),
              (status = 401, body = crate::error::ErrorBody), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_tenant_members(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<TenantMembers>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    Ok(Json(s.db.list_tenant_members(&scope).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct SetMemberRole {
    role: String,
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/members/{user_id}", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("user_id" = Uuid, Path, description = "Member's user id")),
    request_body = SetMemberRole,
    responses((status = 200, description = "Role changed (audited `membership.update`)", body = TenantMember),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Would leave the organisation without an admin", body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn set_tenant_member_role(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, user_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<SetMemberRole>,
) -> ApiResult<Json<TenantMember>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    let role = Role::parse(&b.role).ok_or_else(|| ApiError::Invalid("unknown role".into()))?;
    Ok(Json(
        s.db.set_tenant_member_role(&scope, user_id, role).await?,
    ))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/members/{user_id}", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("user_id" = Uuid, Path, description = "Member's user id")),
    responses((status = 204, description = "Removed (audited `membership.remove`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Would remove the last admin", body = crate::error::ErrorBody)))]
pub async fn remove_tenant_member(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, user_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    s.db.remove_tenant_member(&scope, user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The email travels in the body, never the URL, so it stays out of access logs.
#[derive(Deserialize, ToSchema)]
pub struct RevokeInvitation {
    email: String,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/invitations/revoke", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = RevokeInvitation,
    responses((status = 204, description = "Invitation withdrawn (audited `invitation.revoke`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, description = "No pending invitation for that email", body = crate::error::ErrorBody)))]
pub async fn revoke_invitation(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<RevokeInvitation>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    s.db.revoke_invitation(&scope, &b.email).await?;
    Ok(StatusCode::NO_CONTENT)
}
