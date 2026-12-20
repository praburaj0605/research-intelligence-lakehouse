//! Workspace owners (AM-3.4, TD-087): an organisation admin names people who
//! manage the member lists and team grants of one workspace's projects.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json, Router};
use rdl_core::Action;
use rdl_db::WorkspaceOwner;
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/workspaces/{workspace_id}/owners",
            get(list).post(add),
        )
        .route(
            "/v1/tenants/{tenant_id}/workspaces/{workspace_id}/owners/{user_id}",
            delete(remove),
        )
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/workspaces/{workspace_id}/owners", operation_id = "workspace_owners_list", tag = "workspaces",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("workspace_id" = Uuid, Path, description = "Workspace id")),
    responses((status = 200, body = Vec<WorkspaceOwner>), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<WorkspaceOwner>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    Ok(Json(
        s.db.list_workspace_owners(&scope, workspace_id).await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct AddWorkspaceOwner {
    user_id: Uuid,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/workspaces/{workspace_id}/owners", operation_id = "workspace_owners_add", tag = "workspaces",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("workspace_id" = Uuid, Path, description = "Workspace id")),
    request_body = AddWorkspaceOwner,
    responses((status = 204, description = "Added (audited `workspace.owner_add`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 422, description = "Not a member, a guest, or read-only or auditor", body = crate::error::ErrorBody)))]
pub async fn add(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<AddWorkspaceOwner>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    s.db.add_workspace_owner(&scope, workspace_id, b.user_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/workspaces/{workspace_id}/owners/{user_id}", operation_id = "workspace_owners_remove", tag = "workspaces",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("workspace_id" = Uuid, Path, description = "Workspace id"), ("user_id" = Uuid, Path, description = "User id")),
    responses((status = 204, description = "Removed (audited `workspace.owner_remove`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn remove(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, workspace_id, user_id)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    s.db.remove_workspace_owner(&scope, workspace_id, user_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
