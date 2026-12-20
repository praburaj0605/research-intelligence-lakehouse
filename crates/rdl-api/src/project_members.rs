//! Project membership and visibility (ID-005, US-3.5; TD-030).

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::routing::{delete, get, put};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId, Role, TenantScope, UserId};
use rdl_db::ProjectMember;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/members",
            get(list_members).put(set_member),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/members/{user_id}",
            delete(remove_member),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/visibility",
            put(set_visibility),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/archive",
            axum::routing::post(archive_project),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/restore",
            axum::routing::post(restore_project),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/deletion",
            axum::routing::post(delete_project),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/exports",
            get(list_exports).post(create_export),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/exports/{export_id}/download",
            get(download_export),
        )
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ProjectAccessView {
    /// `tenant` (every workspace member, by role) or `members` (project members only).
    pub visibility: String,
    /// The caller's project role, if a member.
    pub my_role: Option<String>,
    /// The caller can change members and visibility.
    pub can_manage: bool,
    pub members: Vec<ProjectMember>,
}

/// Owners of a project: tenant admins, its creator, and members with the owner role.
pub(crate) async fn can_manage(
    s: &AppState,
    scope: &TenantScope,
    project: ProjectId,
) -> ApiResult<(bool, rdl_db::ProjectAccess)> {
    let a = s.db.project_access(scope, project).await?;
    let ok = scope.role == Role::TenantAdmin
        || a.member_role == Some(Role::ProjectOwner)
        || (a.created_by == scope.actor.as_uuid() && a.visibility == "tenant")
        || s.db.is_workspace_owner_of(scope, project).await?;
    Ok((ok, a))
}

async fn view(
    s: &AppState,
    scope: &TenantScope,
    project: ProjectId,
) -> ApiResult<ProjectAccessView> {
    let (manage, a) = can_manage(s, scope, project).await?;
    Ok(ProjectAccessView {
        visibility: a.visibility,
        my_role: a.member_role.map(|r| r.as_str().to_string()),
        can_manage: manage,
        members: s.db.list_project_members(scope, project).await?,
    })
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/members", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, body = ProjectAccessView), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_members(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<ProjectAccessView>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    Ok(Json(view(&s, &scope, ProjectId(project_id)).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SetMember {
    /// Email of an existing workspace member.
    pub email: String,
    /// `project_owner`, `researcher`, `collaborator` or `read_only`.
    pub role: String,
}

fn forbidden() -> ApiError {
    ApiError::Status(
        axum::http::StatusCode::FORBIDDEN,
        "forbidden",
        "Only the project's owners and workspace admins can change who has access.".into(),
    )
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/projects/{project_id}/members", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = SetMember,
    responses((status = 200, body = ProjectAccessView), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 422, description = "Not a workspace member, or an unknown role", body = crate::error::ErrorBody)))]
pub async fn set_member(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<SetMember>,
) -> ApiResult<Json<ProjectAccessView>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let project = ProjectId(project_id);
    if !can_manage(&s, &scope, project).await?.0 {
        return Err(forbidden());
    }
    let user = s
        .db
        .tenant_user_by_email(&scope, b.email.trim())
        .await?
        .ok_or_else(|| {
            ApiError::Invalid(
                "No workspace member has that email. Invite them to the workspace first.".into(),
            )
        })?;
    s.db.set_project_member(&scope, project, UserId(user), &b.role)
        .await?;
    Ok(Json(view(&s, &scope, project).await?))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/projects/{project_id}/members/{user_id}", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id"),
           ("user_id" = Uuid, Path, description = "Member's user id")),
    responses((status = 200, body = ProjectAccessView), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn remove_member(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id, user_id)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<Json<ProjectAccessView>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let project = ProjectId(project_id);
    if !can_manage(&s, &scope, project).await?.0 {
        return Err(forbidden());
    }
    s.db.remove_project_member(&scope, project, UserId(user_id))
        .await?;
    Ok(Json(view(&s, &scope, project).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct SetVisibility {
    /// `tenant` or `members`.
    pub visibility: String,
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/projects/{project_id}/visibility", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = SetVisibility,
    responses((status = 200, description = "Restricting makes the caller a project owner", body = ProjectAccessView),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn set_visibility(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<SetVisibility>,
) -> ApiResult<Json<ProjectAccessView>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let project = ProjectId(project_id);
    if !can_manage(&s, &scope, project).await?.0 {
        return Err(forbidden());
    }
    s.db.set_project_visibility(&scope, project, &b.visibility)
        .await?;
    Ok(Json(view(&s, &scope, project).await?))
}

async fn manage_scope(
    s: &AppState,
    u: &AuthUser,
    tenant_id: Uuid,
    project: ProjectId,
) -> ApiResult<TenantScope> {
    let scope = scope_for(s, u, tenant_id, Action::ProjectUpdate).await?;
    if !can_manage(s, &scope, project).await?.0 {
        return Err(ApiError::Status(
            axum::http::StatusCode::FORBIDDEN,
            "forbidden",
            "Only the project's owners and workspace admins can archive, restore or delete it."
                .into(),
        ));
    }
    Ok(scope)
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/archive", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, description = "Archived: read-only until restored", body = rdl_db::Project), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, description = "Already archived, or jobs still running", body = crate::error::ErrorBody)))]
pub async fn archive_project(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<rdl_db::Project>> {
    let project = ProjectId(project_id);
    let scope = manage_scope(&s, &u, tenant_id, project).await?;
    s.db.archive_project(&scope, project).await?;
    Ok(Json(s.db.get_project(&scope, project).await?))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/restore", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, body = rdl_db::Project), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Not archived, or deletion already requested", body = crate::error::ErrorBody)))]
pub async fn restore_project(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<rdl_db::Project>> {
    let project = ProjectId(project_id);
    let scope = manage_scope(&s, &u, tenant_id, project).await?;
    s.db.restore_project(&scope, project).await?;
    Ok(Json(s.db.get_project(&scope, project).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct DeleteProject {
    /// The project's exact title, retyped to confirm.
    pub confirm_title: String,
    /// Why it is deleted (kept in the audit trail).
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct DeletionQueued {
    /// The erasure job: tables, files, then rows.
    pub job_id: Uuid,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/deletion", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = DeleteProject,
    responses((status = 202, description = "Erasure queued; cannot be undone", body = DeletionQueued), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, description = "Not archived, or already being deleted", body = crate::error::ErrorBody),
              (status = 422, description = "The title does not match", body = crate::error::ErrorBody)))]
pub async fn delete_project(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<DeleteProject>,
) -> ApiResult<(axum::http::StatusCode, Json<DeletionQueued>)> {
    let project = ProjectId(project_id);
    let scope = manage_scope(&s, &u, tenant_id, project).await?;
    let p = s.db.get_project(&scope, project).await?;
    if b.confirm_title.trim() != p.title {
        return Err(ApiError::Invalid(
            "Type the project's exact title to confirm deletion.".into(),
        ));
    }
    let reason: String = b.reason.trim().chars().take(500).collect();
    let job_id =
        s.db.request_project_deletion(&scope, project, &reason)
            .await?;
    Ok((
        axum::http::StatusCode::ACCEPTED,
        Json(DeletionQueued { job_id }),
    ))
}

/// A project export archive (US-10.3, TD-036).
#[derive(Debug, Serialize, ToSchema)]
pub struct ProjectExport {
    pub id: Uuid,
    /// `queued`, `running`, `succeeded`, `failed` or `cancelled`.
    pub status: String,
    pub created_at: chrono::DateTime<chrono::Utc>,
    #[schema(required = true)]
    pub finished_at: Option<chrono::DateTime<chrono::Utc>>,
    /// Archive size, once built.
    #[schema(required = true)]
    pub bytes: Option<i64>,
    #[schema(required = true)]
    pub sha256: Option<String>,
    /// Whether table data and original files are included (the workspace's download setting).
    #[schema(required = true)]
    pub data_included: Option<bool>,
    /// What was withheld, and why.
    pub notes: Vec<String>,
    #[schema(required = true)]
    pub error: Option<String>,
}

impl From<rdl_db::Job> for ProjectExport {
    fn from(j: rdl_db::Job) -> Self {
        let r = j.result.unwrap_or_default();
        Self {
            id: j.id,
            status: j.status,
            created_at: j.created_at,
            finished_at: j.finished_at,
            bytes: r["bytes"].as_i64(),
            sha256: r["sha256"].as_str().map(String::from),
            data_included: r["data_included"].as_bool(),
            notes: r["notes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            error: j.error,
        }
    }
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/exports", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 202, description = "Building (an export already in progress is returned instead of a new one)", body = ProjectExport),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn create_export(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<(axum::http::StatusCode, Json<ProjectExport>)> {
    let project = ProjectId(project_id);
    let scope = manage_scope(&s, &u, tenant_id, project).await?;
    let kind = rdl_db::PROJECT_EXPORT_JOB;
    let busy =
        s.db.list_project_jobs(&scope, project, kind, 5)
            .await?
            .into_iter()
            .find(|j| j.status == "queued" || j.status == "running");
    let job = match busy {
        Some(j) => j,
        None => {
            s.db.enqueue_job(
                &scope,
                rdl_db::NewJob {
                    kind: kind.into(),
                    idempotency_key: format!("{kind}:{project_id}:{}", Uuid::now_v7()),
                    project_id: Some(project),
                    payload: serde_json::json!({}),
                    max_attempts: 3,
                },
            )
            .await?
            .0
        }
    };
    Ok((axum::http::StatusCode::ACCEPTED, Json(job.into())))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/exports", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, description = "Recent exports, newest first", body = [ProjectExport]),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_exports(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<ProjectExport>>> {
    let project = ProjectId(project_id);
    let scope = manage_scope(&s, &u, tenant_id, project).await?;
    let jobs =
        s.db.list_project_jobs(&scope, project, rdl_db::PROJECT_EXPORT_JOB, 20)
            .await?;
    Ok(Json(jobs.into_iter().map(Into::into).collect()))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/exports/{export_id}/download", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id"),
           ("export_id" = Uuid, Path, description = "Export id")),
    responses((status = 200, description = "The archive (zip)", content_type = "application/zip"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Not built yet, or it failed", body = crate::error::ErrorBody)))]
pub async fn download_export(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id, export_id)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    let project = ProjectId(project_id);
    let scope = manage_scope(&s, &u, tenant_id, project).await?;
    let job = s.db.get_job(&scope, export_id).await?;
    if job.kind != rdl_db::PROJECT_EXPORT_JOB || job.project_id != Some(project_id) {
        return Err(ApiError::NotFound);
    }
    if job.status != "succeeded" {
        return Err(ApiError::Conflict(format!("The export is {}.", job.status)));
    }
    let key = rdl_reports::export::export_key(&scope, project, export_id)
        .map_err(|e| ApiError::Internal(e.into()))?;
    let stream = s.storage.get_stream(&key).await.map_err(|_| {
        ApiError::Conflict("The archive is no longer available; export again.".into())
    })?;
    s.db.record_audit(
        &scope,
        rdl_db::AuditEvent::success("project.export_download", "project", project_id)
            .with_metadata(serde_json::json!({ "export_id": export_id })),
    )
    .await?;
    let body = axum::body::Body::from_stream(stream);
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                "application/zip".to_string(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"project-{project_id}-export.zip\""),
            ),
        ],
        body,
    )
        .into_response())
}
