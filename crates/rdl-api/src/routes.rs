use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId, Role, TenantId, TenantScope, WorkspaceId, authorize};
use rdl_db::{
    AuditEvent, AuditRecord, Job, NewProject, Outcome, Project, Tenant, TenantWithRole, Workspace,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/readyz", get(readyz))
        .route("/openapi.json", get(openapi_json))
        .route("/v1/me", get(me))
        .route("/v1/tenants", get(list_tenants).post(create_tenant))
        .route(
            "/v1/tenants/{tenant_id}/members",
            get(crate::tenant_members::list_tenant_members).post(add_member),
        )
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
            get(get_project).put(update_project),
        )
        .route("/v1/tenants/{tenant_id}/audit", get(list_audit))
        .route("/v1/tenants/{tenant_id}/jobs", get(list_jobs))
        .route("/v1/tenants/{tenant_id}/jobs/{job_id}", get(get_job))
        .route(
            "/v1/tenants/{tenant_id}/jobs/{job_id}/cancel",
            post(cancel_job),
        )
}

#[utoipa::path(get, path = "/readyz", tag = "health", security(()), responses((status = 200, description = "Database reachable"), (status = 503, description = "Not ready")))]
async fn readyz(State(s): State<AppState>) -> Result<&'static str, StatusCode> {
    s.db.ping()
        .await
        .map(|_| "ready")
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

/// Resolve the URL's tenant against the caller's real membership, then check
/// the action. Non-members get 404 (existence is not revealed).
pub(crate) async fn scope_for(
    s: &AppState,
    u: &AuthUser,
    tenant: Uuid,
    action: Action,
) -> ApiResult<TenantScope> {
    let mut found = s.db.resolve_scope(u.user_id, TenantId(tenant)).await?;
    if found.is_none()
        && let Some(email) = u.verified_email.as_deref()
        && s.db
            .accept_invitations(u.user_id, email, Some(TenantId(tenant)))
            .await?
            > 0
    {
        // First visit after being invited: the invitation was just accepted.
        found = s.db.resolve_scope(u.user_id, TenantId(tenant)).await?;
    }
    let Some(scope) = found else {
        // Not a member: nothing may be written into that tenant's log, so the
        // probe goes to the security log instead (KI-013).
        tracing::warn!(target: "security", actor = %u.user_id, tenant = %tenant, action = action.as_str(), "tenant access denied: not a member");
        if let Err(e) =
            s.db.record_security_event(
                "tenant.probe",
                Some(u.user_id),
                Some(TenantId(tenant)),
                action.as_str(),
                serde_json::json!({}),
            )
            .await
        {
            tracing::error!(error = %e, "failed to record security event");
        }
        return Err(ApiError::NotFound);
    };
    // AM-4.4: the platform or the organisation may require MFA.
    if !u.mfa && s.db.mfa_required(&scope).await? {
        return Err(ApiError::MfaRequired);
    }
    if let Err(e) = authorize(scope.role, action) {
        let ev = AuditEvent {
            action: action.as_str(),
            resource_type: "tenant",
            resource_id: Some(tenant),
            outcome: Outcome::Denied,
            metadata: serde_json::json!({ "role": scope.role.as_str() }),
        };
        if let Err(err) = s.db.record_audit(&scope, ev).await {
            tracing::error!(error = ?err, "failed to record denied-action audit event");
        }
        return Err(e.into());
    }
    // AM-1: a suspended or soon-to-be-deleted organisation is read-only.
    if !action.is_read_only() {
        let status = s.db.tenant_status(&scope).await?;
        if status != "active" {
            return Err(ApiError::Status(
                StatusCode::FORBIDDEN,
                "tenant_suspended",
                "This organisation is suspended or scheduled for deletion. Contact the platform operator.".into(),
            ));
        }
    }
    Ok(scope)
}

/// As `scope_for`, and the caller must also be an owner of the organisation
/// (AM-2): single sign-on, SCIM tokens, ownership and deletion requests.
pub(crate) async fn scope_owner(
    s: &AppState,
    u: &AuthUser,
    tenant: Uuid,
    action: Action,
) -> ApiResult<TenantScope> {
    let scope = scope_for(s, u, tenant, action).await?;
    if !s.db.is_tenant_owner(&scope).await? {
        return Err(ApiError::Status(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only an owner of the organisation can do this.".into(),
        ));
    }
    Ok(scope)
}

#[derive(Serialize, ToSchema)]
pub struct MeResponse {
    user_id: Uuid,
    subject: String,
    personal_tenant_id: Uuid,
    tenants: Vec<TenantWithRole>,
}

#[utoipa::path(get, path = "/v1/me", tag = "identity", responses((status = 200, body = MeResponse), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody)))]
async fn me(State(s): State<AppState>, u: AuthUser) -> ApiResult<Json<MeResponse>> {
    if let Some(email) = u.verified_email.as_deref() {
        s.db.accept_invitations(u.user_id, email, None).await?;
    }
    // US-10.4: institutional role mapping from the identity provider's claims.
    let sync =
        s.db.sso_sync(u.user_id, &u.extra_claims, u.verified_email.as_deref())
            .await?;
    if sync != rdl_db::SsoSync::default() {
        tracing::info!(user = %u.user_id.as_uuid(), joined = sync.joined, changed = sync.changed, removed = sync.removed, "SSO memberships synced");
    }
    let personal = s.db.ensure_personal_tenant(u.user_id).await?;
    let tenants = s.db.list_my_tenants(u.user_id).await?;
    Ok(Json(MeResponse {
        user_id: u.user_id.as_uuid(),
        subject: u.subject,
        personal_tenant_id: personal.id,
        tenants,
    }))
}

#[utoipa::path(get, path = "/v1/tenants", tag = "tenants", responses((status = 200, body = [TenantWithRole]), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody)))]
async fn list_tenants(
    State(s): State<AppState>,
    u: AuthUser,
) -> ApiResult<Json<Vec<TenantWithRole>>> {
    Ok(Json(s.db.list_my_tenants(u.user_id).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct CreateTenant {
    name: String,
}

#[utoipa::path(post, path = "/v1/tenants", tag = "tenants", request_body = CreateTenant, responses((status = 201, body = Tenant), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody), (status = 422, description = "Invalid input", body = crate::error::ErrorBody)))]
async fn create_tenant(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<CreateTenant>,
) -> ApiResult<(StatusCode, Json<Tenant>)> {
    if s.settings.platform.creation(s.settings.env) == crate::config::OrgCreation::Closed {
        return Err(ApiError::Status(
            StatusCode::FORBIDDEN,
            "org_creation_closed",
            "Organisations are created by the platform operator on this deployment.".into(),
        ));
    }
    Ok((
        StatusCode::CREATED,
        Json(s.db.create_org_tenant(u.user_id, &b.name).await?),
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct AddMember {
    email: String,
    role: String,
    /// How long the invitation can be accepted, 1 to 90 days (default 14).
    expires_in_days: Option<i64>,
    /// When the access it grants ends (time-boxed access).
    valid_until: Option<chrono::DateTime<chrono::Utc>>,
    /// An external collaborator: needs `valid_until` (at most 90 days); role collaborator or read_only.
    guest: Option<bool>,
}

/// Queue the invitation email when the deployment sends mail. At most one per
/// invitation per hour, however often it is re-sent.
pub(crate) async fn enqueue_invitation_email(
    s: &AppState,
    scope: &TenantScope,
    invitation: Uuid,
) -> ApiResult<()> {
    enqueue_invitation_email_as(s, scope, invitation, false).await
}

/// `platform`: queued by a platform operator who is not a member (AM-1.9).
pub(crate) async fn enqueue_invitation_email_as(
    s: &AppState,
    scope: &TenantScope,
    invitation: Uuid,
    platform: bool,
) -> ApiResult<()> {
    if s.settings.email.enabled() {
        let hour = chrono::Utc::now().timestamp() / 3600;
        let job = rdl_db::NewJob {
            kind: crate::email::KIND.into(),
            idempotency_key: format!("invitation-email:{invitation}:{hour}"),
            project_id: None,
            payload: serde_json::json!({ "invitation_id": invitation, "platform": platform }),
            max_attempts: 5,
        };
        s.db.enqueue_job(scope, job).await?;
    }
    Ok(())
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/members", tag = "tenants", params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = AddMember, responses((status = 202, description = "Invitation recorded; accepted when the person signs in with this verified email"), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody), (status = 403, description = "Role does not allow this action", body = crate::error::ErrorBody), (status = 404, description = "Not found or not a member", body = crate::error::ErrorBody), (status = 409, description = "Already exists", body = crate::error::ErrorBody), (status = 422, description = "Invalid input", body = crate::error::ErrorBody)))]
async fn add_member(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<AddMember>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    let role = Role::parse(&b.role).ok_or_else(|| ApiError::Invalid("unknown role".into()))?;
    let opts = rdl_db::InviteOptions {
        expires_in_days: b.expires_in_days,
        valid_until: b.valid_until,
        guest: b.guest.unwrap_or(false),
    };
    let invitation =
        s.db.invite_member_with(&scope, &b.email, role, opts)
            .await?;
    enqueue_invitation_email(&s, &scope, invitation).await?;
    // Same answer whether or not the email has an account (KI-009).
    Ok(StatusCode::ACCEPTED)
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/workspaces", tag = "workspaces", params(("tenant_id" = Uuid, Path, description = "Tenant id")), responses((status = 200, body = [Workspace]), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody), (status = 403, description = "Role does not allow this action", body = crate::error::ErrorBody), (status = 404, description = "Not found or not a member", body = crate::error::ErrorBody)))]
async fn list_workspaces(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<Vec<Workspace>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::WorkspaceRead).await?;
    Ok(Json(s.db.list_workspaces(&scope).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct CreateWorkspace {
    name: String,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/workspaces", tag = "workspaces", params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = CreateWorkspace, responses((status = 201, body = Workspace), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody), (status = 403, description = "Role does not allow this action", body = crate::error::ErrorBody), (status = 404, description = "Not found or not a member", body = crate::error::ErrorBody), (status = 409, description = "Already exists", body = crate::error::ErrorBody), (status = 422, description = "Invalid input", body = crate::error::ErrorBody)))]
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

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/workspaces/{workspace_id}/projects", tag = "projects", params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("workspace_id" = Uuid, Path, description = "Workspace id")), responses((status = 200, body = [Project]), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody), (status = 403, description = "Role does not allow this action", body = crate::error::ErrorBody), (status = 404, description = "Not found or not a member", body = crate::error::ErrorBody)))]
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

#[derive(Deserialize, ToSchema)]
pub struct CreateProject {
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

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/workspaces/{workspace_id}/projects", tag = "projects", params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("workspace_id" = Uuid, Path, description = "Workspace id")), request_body = CreateProject, responses((status = 201, body = Project), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody), (status = 403, description = "Role does not allow this action", body = crate::error::ErrorBody), (status = 404, description = "Not found or not a member", body = crate::error::ErrorBody), (status = 422, description = "Invalid input", body = crate::error::ErrorBody)))]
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

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}", tag = "projects", params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")), responses((status = 200, body = Project), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody), (status = 403, description = "Role does not allow this action", body = crate::error::ErrorBody), (status = 404, description = "Not found or not a member", body = crate::error::ErrorBody)))]
async fn get_project(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Project>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    Ok(Json(s.db.get_project(&scope, ProjectId(project_id)).await?))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/projects/{project_id}", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = CreateProject,
    responses((status = 200, description = "Updated (audited `project.update`, with the changed fields)", body = Project),
              (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody),
              (status = 403, description = "The caller may not write this project", body = crate::error::ErrorBody),
              (status = 404, description = "Not found or not visible", body = crate::error::ErrorBody),
              (status = 409, description = "The project is archived", body = crate::error::ErrorBody),
              (status = 422, description = "Invalid input", body = crate::error::ErrorBody)))]
async fn update_project(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<CreateProject>,
) -> ApiResult<Json<Project>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let p = NewProject {
        title: b.title,
        description: b.description,
        domain: b.domain,
        questions: b.questions,
        tags: b.tags,
    };
    Ok(Json(
        s.db.update_project(&scope, ProjectId(project_id), p)
            .await?,
    ))
}

#[derive(Deserialize, IntoParams)]
pub struct AuditQuery {
    limit: Option<i64>,
    /// Cursor from the previous page: `<occurred_at RFC3339>,<id>`.
    before: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct AuditPage {
    events: Vec<AuditRecord>,
    /// Cursor for the next (older) page; null on the last page.
    #[schema(required = true)]
    next_before: Option<String>,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/audit", tag = "audit", params(("tenant_id" = Uuid, Path, description = "Tenant id"), AuditQuery), responses((status = 200, body = AuditPage), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody), (status = 403, description = "Role does not allow this action", body = crate::error::ErrorBody), (status = 404, description = "Not found or not a member", body = crate::error::ErrorBody), (status = 422, description = "Invalid input", body = crate::error::ErrorBody)))]
async fn list_audit(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    axum::extract::Query(q): axum::extract::Query<AuditQuery>,
) -> ApiResult<Json<AuditPage>> {
    let scope = scope_for(&s, &u, tenant_id, Action::AuditRead).await?;
    let before = match q.before.as_deref() {
        None => None,
        Some(c) => {
            let (ts, id) = c
                .split_once(',')
                .ok_or_else(|| ApiError::Invalid("cursor".into()))?;
            let ts = chrono::DateTime::parse_from_rfc3339(ts)
                .map_err(|_| ApiError::Invalid("cursor".into()))?
                .with_timezone(&chrono::Utc);
            let id = Uuid::parse_str(id).map_err(|_| ApiError::Invalid("cursor".into()))?;
            Some((ts, id))
        }
    };
    let limit = q.limit.unwrap_or(100);
    let events = s.db.list_audit(&scope, limit, before).await?;
    let next_before = (events.len() as i64 == limit.clamp(1, 500))
        .then(|| {
            events
                .last()
                .map(|e| format!("{},{}", e.occurred_at.to_rfc3339(), e.id))
        })
        .flatten();
    Ok(Json(AuditPage {
        events,
        next_before,
    }))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/jobs", tag = "jobs", params(("tenant_id" = Uuid, Path, description = "Tenant id")), responses((status = 200, body = [Job]), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody), (status = 403, description = "Role does not allow this action", body = crate::error::ErrorBody), (status = 404, description = "Not found or not a member", body = crate::error::ErrorBody)))]
async fn list_jobs(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<Vec<Job>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::JobRead).await?;
    Ok(Json(s.db.list_jobs(&scope, 50).await?))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/jobs/{job_id}", tag = "jobs", params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("job_id" = Uuid, Path, description = "Job id")), responses((status = 200, body = Job), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody), (status = 403, description = "Role does not allow this action", body = crate::error::ErrorBody), (status = 404, description = "Not found or not a member", body = crate::error::ErrorBody)))]
async fn get_job(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, job_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Job>> {
    let scope = scope_for(&s, &u, tenant_id, Action::JobRead).await?;
    Ok(Json(s.db.get_job(&scope, job_id).await?))
}

/// Cancel a job. Its owner may always cancel it; others need `JobCancelAny`.
#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/jobs/{job_id}/cancel", tag = "jobs", params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("job_id" = Uuid, Path, description = "Job id")), responses((status = 200, description = "Cancelled, or flagged for cancellation if running", body = Job), (status = 401, description = "Missing or invalid token", body = crate::error::ErrorBody), (status = 403, description = "Role does not allow this action", body = crate::error::ErrorBody), (status = 404, description = "Not found or not a member", body = crate::error::ErrorBody)))]
async fn cancel_job(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, job_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Job>> {
    let scope = scope_for(&s, &u, tenant_id, Action::JobRead).await?;
    let job = s.db.get_job(&scope, job_id).await?;
    if job.actor_id != u.user_id.as_uuid() {
        scope_for(&s, &u, tenant_id, Action::JobCancelAny).await?;
    }
    Ok(Json(s.db.cancel_job(&scope, job_id).await?))
}

/// OpenAPI 3.1 contract for the HTTP API (US-1.1). Served at `/openapi.json`
/// and committed as `docs/api/openapi.json`; a test fails if they drift.
#[derive(utoipa::OpenApi)]
#[openapi(
    info(title = "Research Intelligence Lakehouse API", description = "Multi-tenant research data platform API."),
    paths(crate::my_data::export, crate::tenant_members::list_owner_requests, crate::tenant_members::confirm_owner_request, crate::tenant_members::cancel_owner_request, crate::workspace_owners::list, crate::workspace_owners::add, crate::workspace_owners::remove, crate::domains::list, crate::domains::add, crate::domains::verify, crate::domains::remove, crate::policy::get_policy, crate::policy::set_mfa, crate::policy::platform_get, crate::policy::platform_set, crate::budgets::get_share, crate::budgets::set_share, crate::budgets::set_budget, crate::budgets::usage, crate::access_reviews::start, crate::access_reviews::latest, crate::access_reviews::decide, crate::support::get_switch, crate::support::set_switch, crate::support::list_requests, crate::support::approve, crate::support::deny, crate::support::revoke, crate::support::request_access, crate::support::my_requests, crate::tenant_members::offboard_member, crate::audit_chain::export, crate::audit_chain::verify, crate::teams::list_teams, crate::teams::create_team, crate::teams::delete_team, crate::teams::list_team_members, crate::teams::add_team_member, crate::teams::remove_team_member, crate::teams::get_team_source, crate::teams::set_team_source, crate::teams::list_grants, crate::teams::set_grant, crate::teams::remove_grant, crate::tenant_members::set_member_owner, crate::tenant_members::set_member_expiry, crate::tenant_members::bulk_invite, crate::tenant_members::request_deletion,
          crate::platform::platform_me, crate::platform::list_members, crate::platform::set_member, crate::platform::list_tenants, crate::platform::create_tenant, crate::platform::set_status, crate::platform::list_audit, crate::platform::list_usage,
          readyz, me, list_tenants, create_tenant, add_member, list_workspaces, create_workspace,
          list_projects, create_project, get_project, update_project, list_audit, list_jobs, get_job, cancel_job,
          crate::uploads::create_upload, crate::uploads::put_part, crate::uploads::complete_upload,
          crate::uploads::abort_upload, crate::uploads::list_files, crate::uploads::get_file,
          crate::uploads::get_profile, crate::uploads::get_file_table, crate::uploads::list_tables,
          crate::uploads::list_table_versions, crate::query::run_query, crate::query::explain_query,
          crate::query::create_query_run, crate::query::list_query_runs, crate::query::get_query_run,
          crate::query::cancel_query_run, crate::query::query_run_results, crate::query::query_run_csv,
          crate::query::preview_table, crate::query::get_quotas, crate::query::set_quotas,
          crate::uploads::update_table, crate::uploads::search_datasets,
          crate::scim::list_tokens, crate::scim::create_token, crate::scim::delete_token, crate::report_shares::create_share, crate::report_shares::list_shares, crate::report_shares::revoke_share, crate::report_shares::open_shared, crate::report_shares::open_public, crate::agents::list_agents, crate::agents::create_agent, crate::agents::delete_agent, crate::agents::report_sources, crate::agents::claim_task, crate::agents::put_agent_part, crate::agents::complete_task, crate::agents::fail_task, crate::connectors::plan_imports, crate::connectors::reconcile_import, crate::ai::list_ai_providers, crate::ai::test_ai_provider, crate::ai::ai_usage, crate::ai::get_ai_policy, crate::ai::set_ai_policy, crate::ai::ask, crate::ai::list_runs,
          crate::ai::get_run, crate::ai::list_steps, crate::ai::approve, crate::ai::reject,
          crate::stats::create_stats_run, crate::stats::list_stats_runs, crate::stats::get_stats_run,
          crate::stats::rerun_stats_run, crate::stats::stats_run_code, crate::stats::stats_run_input_csv,
          crate::activity::project_activity, crate::uploads::download_file, crate::design::list_design, crate::design::create_design, crate::design::update_design, crate::design::delete_design, crate::suggestions::list_suggestions, crate::suggestions::refresh_suggestions, crate::suggestions::decide_suggestion, crate::reports::create_report, crate::reports::list_reports, crate::reports::get_report, crate::reports::update_report,
          crate::reports::report_document, crate::reports::finalize_report, crate::reports::export_report,
          crate::project_members::list_members, crate::project_members::set_member, crate::project_members::remove_member,
          crate::project_members::set_visibility, crate::project_members::archive_project, crate::project_members::restore_project, crate::project_members::delete_project, crate::project_members::create_export, crate::project_members::list_exports, crate::project_members::download_export, crate::settings::get_sso, crate::settings::set_sso, crate::settings::get_branding, crate::settings::set_branding, crate::tenant_members::list_tenant_members, crate::tenant_members::set_tenant_member_role, crate::tenant_members::remove_tenant_member, crate::tenant_members::revoke_invitation, crate::connectors::list_connections, crate::connectors::create_connection, crate::connectors::update_connection, crate::connectors::delete_connection, crate::connectors::test_connection, crate::connectors::connection_tables, crate::connectors::list_imports, crate::connectors::create_import, crate::connectors::run_import, crate::connectors::schedule_import, crate::connectors::delete_import, crate::settings::features, crate::uploads::get_classification, crate::uploads::set_classification),
    components(schemas(crate::error::ErrorBody, crate::error::ErrorDetail)),
    modifiers(&BearerAuth),
    security(("bearer" = [])),
)]
pub struct ApiDoc;

struct BearerAuth;
impl utoipa::Modify for BearerAuth {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
        let c = openapi.components.get_or_insert_with(Default::default);
        c.add_security_scheme(
            "bearer",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("JWT")
                    .build(),
            ),
        );
        // EN-1.4: an on-premises agent's own token (`rdl_agent_…`).
        c.add_security_scheme(
            "agent_token",
            SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
        );
    }
}

async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(<ApiDoc as utoipa::OpenApi>::openapi())
}
