//! Teams (AM-3, TD-074): named sets of members granted access to projects
//! together. Managing teams needs `membership.manage`; the team source is an
//! owner decision; project grants follow who can manage the project.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::project_members::can_manage;
use crate::routes::{scope_for, scope_owner};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId};
use rdl_db::{Team, TeamGrant, TeamMemberRow};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/teams",
            get(list_teams).post(create_team),
        )
        .route(
            "/v1/tenants/{tenant_id}/teams/{team_id}",
            axum::routing::delete(delete_team),
        )
        .route(
            "/v1/tenants/{tenant_id}/teams/{team_id}/members",
            get(list_team_members).post(add_team_member),
        )
        .route(
            "/v1/tenants/{tenant_id}/teams/{team_id}/members/{user_id}",
            axum::routing::delete(remove_team_member),
        )
        .route(
            "/v1/tenants/{tenant_id}/team-source",
            get(get_team_source).put(set_team_source),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/teams",
            get(list_grants),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/teams/{team_id}",
            put(set_grant).delete(remove_grant),
        )
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/teams", tag = "teams",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = Vec<Team>), (status = 403, body = crate::error::ErrorBody)))]
pub async fn list_teams(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<Vec<Team>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantRead).await?;
    Ok(Json(s.db.list_teams(&scope).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct CreateTeam {
    name: String,
    /// `local` (default) or `idp`.
    source: Option<String>,
    /// The identity-provider group an `idp` team mirrors.
    external_group: Option<String>,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/teams", tag = "teams",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = CreateTeam,
    responses((status = 201, description = "Created (audited `team.create`)", body = Team),
              (status = 403, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody),
              (status = 422, description = "Source not allowed by the organisation's team source", body = crate::error::ErrorBody)))]
pub async fn create_team(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<CreateTeam>,
) -> ApiResult<(StatusCode, Json<Team>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    let t =
        s.db.create_team(
            &scope,
            &b.name,
            b.source.as_deref().unwrap_or("local"),
            b.external_group.as_deref(),
        )
        .await?;
    Ok((StatusCode::CREATED, Json(t)))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/teams/{team_id}", tag = "teams",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("team_id" = Uuid, Path, description = "Team id")),
    responses((status = 204, description = "Deleted with its grants (audited `team.delete`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn delete_team(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, team_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    s.db.delete_team(&scope, team_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/teams/{team_id}/members", tag = "teams",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("team_id" = Uuid, Path, description = "Team id")),
    responses((status = 200, body = Vec<TeamMemberRow>), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_team_members(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, team_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<TeamMemberRow>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    Ok(Json(s.db.list_team_members(&scope, team_id).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct AddTeamMember {
    user_id: Uuid,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/teams/{team_id}/members", tag = "teams",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("team_id" = Uuid, Path, description = "Team id")),
    request_body = AddTeamMember,
    responses((status = 204, description = "Added (audited `team.member_add`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Identity-provider teams are read-only", body = crate::error::ErrorBody),
              (status = 422, description = "Not a member of the organisation", body = crate::error::ErrorBody)))]
pub async fn add_team_member(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, team_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<AddTeamMember>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    s.db.add_team_member(&scope, team_id, b.user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/teams/{team_id}/members/{user_id}", tag = "teams",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("team_id" = Uuid, Path, description = "Team id"), ("user_id" = Uuid, Path, description = "User id")),
    responses((status = 204, description = "Removed (audited `team.member_remove`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Identity-provider teams are read-only", body = crate::error::ErrorBody)))]
pub async fn remove_team_member(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, team_id, user_id)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    s.db.remove_team_member(&scope, team_id, user_id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, Deserialize, ToSchema)]
pub struct TeamSource {
    /// `idp`, `local` or `both`.
    team_source: String,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/team-source", tag = "teams",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = TeamSource), (status = 403, body = crate::error::ErrorBody)))]
pub async fn get_team_source(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<TeamSource>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantRead).await?;
    Ok(Json(TeamSource {
        team_source: s.db.team_source(&scope).await?,
    }))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/team-source", tag = "teams",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = TeamSource,
    responses((status = 200, description = "Set (audited `tenant.team_source`; owners only)", body = TeamSource),
              (status = 403, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn set_team_source(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<TeamSource>,
) -> ApiResult<Json<TeamSource>> {
    let scope = scope_owner(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    s.db.set_team_source(&scope, &b.team_source).await?;
    Ok(Json(b))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/teams", tag = "teams",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, body = Vec<TeamGrant>), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_grants(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<TeamGrant>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    s.db.project_access(&scope, ProjectId(project_id)).await?;
    Ok(Json(
        s.db.list_project_team_grants(&scope, ProjectId(project_id))
            .await?,
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct SetGrant {
    /// `researcher`, `collaborator` or `read_only`; never above the member's organisation role.
    role: String,
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/projects/{project_id}/teams/{team_id}", tag = "teams",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id"), ("team_id" = Uuid, Path, description = "Team id")),
    request_body = SetGrant,
    responses((status = 204, description = "Granted (audited `team.grant`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn set_grant(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id, team_id)): Path<(Uuid, Uuid, Uuid)>,
    Json(b): Json<SetGrant>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    if !can_manage(&s, &scope, ProjectId(project_id)).await?.0 {
        return Err(ApiError::Forbidden);
    }
    s.db.set_team_grant(&scope, ProjectId(project_id), team_id, &b.role)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/projects/{project_id}/teams/{team_id}", tag = "teams",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id"), ("team_id" = Uuid, Path, description = "Team id")),
    responses((status = 204, description = "Revoked (audited `team.revoke`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn remove_grant(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id, team_id)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    if !can_manage(&s, &scope, ProjectId(project_id)).await?.0 {
        return Err(ApiError::Forbidden);
    }
    s.db.remove_team_grant(&scope, ProjectId(project_id), team_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
