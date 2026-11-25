use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId, Role, TenantId, TenantScope, WorkspaceId, authorize};
use rdl_db::{NewProject, Project, Tenant, TenantWithRole, Workspace};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(readyz))
        .route("/v1/me", get(me))
        .route("/v1/tenants", get(list_tenants).post(create_tenant))
        .route("/v1/tenants/{tenant_id}/members", post(add_member))
        .route(
            "/v1/tenants/{tenant_id}/workspaces",
            get(list_workspaces).post(create_workspace),
        )
        .route(
            "/v1/tenants/{tenant_id}/workspaces/{workspace_id}/projects",
            get(list_projects).post(create_project),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}",
            get(get_project),
        )
}

async fn readyz(State(s): State<AppState>) -> Result<&'static str, StatusCode> {
    s.db.ping()
        .await
        .map(|_| "ready")
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

/// Resolve the URL's tenant against the caller's real membership, then check
/// the action. Non-members get 404 (existence is not revealed).
async fn scope_for(
    s: &AppState,
    u: &AuthUser,
    tenant: Uuid,
    action: Action,
) -> ApiResult<TenantScope> {
    let scope =
        s.db.resolve_scope(u.user_id, TenantId(tenant))
            .await?
            .ok_or(ApiError::NotFound)?;
    authorize(scope.role, action)?;
    Ok(scope)
}

#[derive(Serialize)]
struct MeResponse {
    user_id: Uuid,
    subject: String,
    personal_tenant_id: Uuid,
    tenants: Vec<TenantWithRole>,
}

async fn me(State(s): State<AppState>, u: AuthUser) -> ApiResult<Json<MeResponse>> {
    let personal = s.db.ensure_personal_tenant(u.user_id).await?;
    let tenants = s.db.list_my_tenants(u.user_id).await?;
    Ok(Json(MeResponse {
        user_id: u.user_id.as_uuid(),
        subject: u.subject,
        personal_tenant_id: personal.id,
        tenants,
    }))
}

async fn list_tenants(
    State(s): State<AppState>,
    u: AuthUser,
) -> ApiResult<Json<Vec<TenantWithRole>>> {
    Ok(Json(s.db.list_my_tenants(u.user_id).await?))
}

#[derive(Deserialize)]
struct CreateTenant {
    name: String,
}

async fn create_tenant(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<CreateTenant>,
) -> ApiResult<(StatusCode, Json<Tenant>)> {
    Ok((
        StatusCode::CREATED,
        Json(s.db.create_org_tenant(u.user_id, &b.name).await?),
    ))
}

#[derive(Deserialize)]
struct AddMember {
    email: String,
    role: String,
}

async fn add_member(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<AddMember>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    let role = Role::parse(&b.role).ok_or_else(|| ApiError::Invalid("unknown role".into()))?;
    s.db.add_member_by_email(&scope, &b.email, role).await?;
    Ok(StatusCode::CREATED)
}

async fn list_workspaces(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<Vec<Workspace>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::WorkspaceRead).await?;
    Ok(Json(s.db.list_workspaces(&scope).await?))
}

#[derive(Deserialize)]
struct CreateWorkspace {
    name: String,
}

async fn create_workspace(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<CreateWorkspace>,
) -> ApiResult<(StatusCode, Json<Workspace>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::WorkspaceCreate).await?;
    Ok((
        StatusCode::CREATED,
        Json(s.db.create_workspace(&scope, &b.name).await?),
    ))
}

async fn list_projects(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<Project>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    // 404 for a workspace outside this tenant, rather than an empty list.
    s.db.get_workspace(&scope, WorkspaceId(workspace_id))
        .await?;
    Ok(Json(
        s.db.list_projects(&scope, WorkspaceId(workspace_id))
            .await?,
    ))
}

#[derive(Deserialize)]
struct CreateProject {
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    domain: String,
    #[serde(default)]
    questions: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
}

async fn create_project(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, workspace_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<CreateProject>,
) -> ApiResult<(StatusCode, Json<Project>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectCreate).await?;
    let p = NewProject {
        title: b.title,
        description: b.description,
        domain: b.domain,
        questions: b.questions,
        tags: b.tags,
    };
    Ok((
        StatusCode::CREATED,
        Json(
            s.db.create_project(&scope, WorkspaceId(workspace_id), p)
                .await?,
        ),
    ))
}

async fn get_project(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Project>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    Ok(Json(s.db.get_project(&scope, ProjectId(project_id)).await?))
}
