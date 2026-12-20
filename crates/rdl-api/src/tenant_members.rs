//! Organisation members (TD-050): list members and pending invitations, change a
//! role, remove a member, withdraw an invitation. All require `membership.manage`.
//! Invitations are created by `POST /v1/tenants/{tenant_id}/members` (routes.rs, which
//! also mounts the list handler on the same path).

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::{enqueue_invitation_email, scope_for, scope_owner};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use rdl_core::{Action, Role};
use rdl_db::{TenantMember, TenantMembers};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

#[derive(Deserialize, ToSchema)]
pub struct Offboard {
    /// Who takes over the projects the member owns; required when they own any.
    transfer_to: Option<Uuid>,
}

#[derive(Serialize, ToSchema)]
pub struct Offboarded {
    projects_transferred: usize,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/members/{user_id}/offboard", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("user_id" = Uuid, Path, description = "User id")),
    request_body = Offboard,
    responses((status = 200, description = "Removed; owned projects handed over (audited `membership.offboard`)", body = Offboarded),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Owns projects and no successor named, an owner, or the last admin", body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn offboard_member(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, user_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<Offboard>,
) -> ApiResult<Json<Offboarded>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    let n = s.db.offboard_member(&scope, user_id, b.transfer_to).await?;
    Ok(Json(Offboarded {
        projects_transferred: n,
    }))
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/members/{user_id}",
            put(set_tenant_member_role).delete(remove_tenant_member),
        )
        .route(
            "/v1/tenants/{tenant_id}/members/{user_id}/offboard",
            post(offboard_member),
        )
        .route(
            "/v1/tenants/{tenant_id}/members/{user_id}/owner",
            put(set_member_owner),
        )
        .route(
            "/v1/tenants/{tenant_id}/owner-requests",
            get(list_owner_requests),
        )
        .route(
            "/v1/tenants/{tenant_id}/owner-requests/{user_id}",
            delete(cancel_owner_request),
        )
        .route(
            "/v1/tenants/{tenant_id}/owner-requests/{user_id}/confirm",
            post(confirm_owner_request),
        )
        .route(
            "/v1/tenants/{tenant_id}/members/{user_id}/expiry",
            put(set_member_expiry),
        )
        .route("/v1/tenants/{tenant_id}/members/bulk", post(bulk_invite))
        .route(
            "/v1/tenants/{tenant_id}/deletion-request",
            post(request_deletion),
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

#[derive(Deserialize, ToSchema)]
pub struct SetOwner {
    owner: bool,
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/members/{user_id}/owner", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("user_id" = Uuid, Path, description = "Member's user id")),
    request_body = SetOwner,
    responses((status = 200, description = "Ownership set (audited `membership.owner`)", body = TenantMember),
              (status = 202, description = "Another owner has to confirm (audited `membership.owner_requested`); the body is the member as it stands", body = TenantMember),
              (status = 403, description = "Caller is not an owner", body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Target is not an admin, or this is the last owner", body = crate::error::ErrorBody)))]
pub async fn set_member_owner(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, user_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<SetOwner>,
) -> ApiResult<(StatusCode, Json<TenantMember>)> {
    u.require_fresh(&s)?;
    let scope = scope_owner(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    let (m, pending) = s.db.set_member_owner(&scope, user_id, b.owner).await?;
    Ok((
        if pending {
            StatusCode::ACCEPTED
        } else {
            StatusCode::OK
        },
        Json(m),
    ))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/owner-requests", operation_id = "owner_requests_list", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = Vec<rdl_db::OwnerRequest>), (status = 403, body = crate::error::ErrorBody)))]
pub async fn list_owner_requests(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<Vec<rdl_db::OwnerRequest>>> {
    let scope = scope_owner(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    Ok(Json(s.db.list_owner_requests(&scope).await?))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/owner-requests/{user_id}/confirm", operation_id = "owner_requests_confirm", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("user_id" = Uuid, Path, description = "Requested owner's user id")),
    responses((status = 200, description = "Confirmed (audited `membership.owner`)", body = TenantMember),
              (status = 403, body = crate::error::ErrorBody), (status = 404, description = "No open request", body = crate::error::ErrorBody),
              (status = 409, description = "The proposer cannot confirm their own request", body = crate::error::ErrorBody)))]
pub async fn confirm_owner_request(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, user_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<TenantMember>> {
    u.require_fresh(&s)?;
    let scope = scope_owner(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    Ok(Json(s.db.confirm_owner_request(&scope, user_id).await?))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/owner-requests/{user_id}", operation_id = "owner_requests_cancel", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("user_id" = Uuid, Path, description = "Requested owner's user id")),
    responses((status = 204, description = "Cancelled (audited)"), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn cancel_owner_request(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, user_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_owner(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    s.db.cancel_owner_request(&scope, user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct SetExpiry {
    /// When access ends; null clears the end date.
    valid_until: Option<DateTime<Utc>>,
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/members/{user_id}/expiry", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("user_id" = Uuid, Path, description = "Member's user id")),
    request_body = SetExpiry,
    responses((status = 200, description = "End date set (audited `membership.expiry`)", body = TenantMember),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Owners and the last admin do not expire", body = crate::error::ErrorBody),
              (status = 422, description = "Date is in the past", body = crate::error::ErrorBody)))]
pub async fn set_member_expiry(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, user_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<SetExpiry>,
) -> ApiResult<Json<TenantMember>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    Ok(Json(
        s.db.set_member_expiry(&scope, user_id, b.valid_until)
            .await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct BulkEntry {
    email: String,
    role: String,
}

#[derive(Deserialize, ToSchema)]
pub struct BulkInvite {
    /// Up to 200 invitations.
    invitations: Vec<BulkEntry>,
    expires_in_days: Option<i64>,
    valid_until: Option<DateTime<Utc>>,
    /// Invite all as guests (needs `valid_until`).
    guest: Option<bool>,
}

#[derive(serde::Serialize, ToSchema)]
pub struct BulkRejected {
    /// Position in the request, from 0.
    index: usize,
    reason: String,
}

#[derive(serde::Serialize, ToSchema)]
pub struct BulkResult {
    invited: usize,
    rejected: Vec<BulkRejected>,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/members/bulk", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = BulkInvite,
    responses((status = 200, description = "Each valid entry is invited; the rest are listed by position", body = BulkResult),
              (status = 403, body = crate::error::ErrorBody), (status = 422, description = "More than 200 entries, or bad options", body = crate::error::ErrorBody)))]
pub async fn bulk_invite(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<BulkInvite>,
) -> ApiResult<Json<BulkResult>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    if b.invitations.is_empty() || b.invitations.len() > 200 {
        return Err(ApiError::Invalid("between 1 and 200 invitations".into()));
    }
    let opts = rdl_db::InviteOptions {
        expires_in_days: b.expires_in_days,
        valid_until: b.valid_until,
        guest: b.guest.unwrap_or(false),
    };
    let (mut invited, mut rejected) = (0, Vec::new());
    for (index, e) in b.invitations.iter().enumerate() {
        let Some(role) = Role::parse(&e.role) else {
            rejected.push(BulkRejected {
                index,
                reason: "unknown role".into(),
            });
            continue;
        };
        match s.db.invite_member_with(&scope, &e.email, role, opts).await {
            Ok(id) => {
                enqueue_invitation_email(&s, &scope, id).await?;
                invited += 1;
            }
            // Bad options apply to every entry: fail the request, not each row.
            Err(rdl_db::DbError::Invalid(m)) if m == "expires_in_days" || m == "valid_until" => {
                return Err(ApiError::Invalid(m));
            }
            Err(rdl_db::DbError::Invalid(m)) => rejected.push(BulkRejected { index, reason: m }),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(Json(BulkResult { invited, rejected }))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/deletion-request", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 202, description = "The platform operator is notified through the platform log (audited `tenant.deletion_requested`)"),
              (status = 403, description = "Caller is not an owner", body = crate::error::ErrorBody),
              (status = 409, description = "Organisation is not active", body = crate::error::ErrorBody)))]
pub async fn request_deletion(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    u.require_fresh(&s)?;
    let scope = scope_owner(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    s.db.request_tenant_deletion(&scope).await?;
    Ok(StatusCode::ACCEPTED)
}
