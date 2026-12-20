//! AI copilot API (M4; US-7.x, US-10.6). The copilot plans on a worker; a
//! researcher approves (optionally editing the SQL) before anything runs.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId};
use rdl_db::{AiPolicy, AiRun, AiStep};
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/ai/providers", get(list_ai_providers))
        .route(
            "/v1/tenants/{tenant_id}/ai/providers/test",
            axum::routing::post(test_ai_provider),
        )
        .route("/v1/tenants/{tenant_id}/ai/usage", get(ai_usage))
        .route(
            "/v1/tenants/{tenant_id}/ai/policy",
            get(get_ai_policy).put(set_ai_policy),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/copilot",
            post(ask).get(list_runs),
        )
        .route("/v1/tenants/{tenant_id}/copilot/{run_id}", get(get_run))
        .route(
            "/v1/tenants/{tenant_id}/copilot/{run_id}/steps",
            get(list_steps),
        )
        .route(
            "/v1/tenants/{tenant_id}/copilot/{run_id}/approve",
            post(approve),
        )
        .route(
            "/v1/tenants/{tenant_id}/copilot/{run_id}/reject",
            post(reject),
        )
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/ai/policy", tag = "ai",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = AiPolicy), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_ai_policy(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<AiPolicy>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantRead).await?;
    Ok(Json(s.db.ai_policy(&scope).await?))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/ai/policy", tag = "ai",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = AiPolicy,
    responses((status = 200, body = AiPolicy), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn set_ai_policy(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(p): Json<AiPolicy>,
) -> ApiResult<Json<AiPolicy>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    if p.runs_per_day.is_some_and(|n| n <= 0) {
        return Err(ApiError::Invalid("runs_per_day must be positive".into()));
    }
    if let Some(name) = &p.provider
        && !s.settings.ai_providers.contains_key(name)
    {
        return Err(ApiError::Invalid(format!(
            "provider {name} is not available in this deployment (see GET /v1/ai/providers)"
        )));
    }
    Ok(Json(s.db.set_ai_policy(&scope, &p).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AskRequest {
    /// The research question, in plain language (1-2000 characters).
    pub question: String,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/copilot", tag = "ai",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = AskRequest,
    responses((status = 202, description = "Planning queued; poll the run", body = AiRun),
              (status = 403, description = "Role lacks query access, or the copilot is off for this workspace (`ai_disabled`)", body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody),
              (status = 429, description = "Daily copilot limit reached (`quota_exceeded`)", body = crate::error::ErrorBody),
              (status = 503, description = "No AI provider is configured (`ai_unavailable`)", body = crate::error::ErrorBody)))]
pub async fn ask(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<AskRequest>,
) -> ApiResult<(StatusCode, Json<AiRun>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    if s.settings.ai == rdl_ai::AiSettings::Disabled || s.lake.is_none() {
        return Err(ApiError::Status(
            StatusCode::SERVICE_UNAVAILABLE,
            "ai_unavailable",
            "The AI copilot is not set up on this deployment.".into(),
        ));
    }
    let policy = s.db.ai_policy(&scope).await?;
    if !policy.enabled || !s.db.ai_allowed_by_platform().await? {
        return Err(ApiError::Status(
            StatusCode::FORBIDDEN,
            "ai_disabled",
            "The AI copilot is turned off for this workspace. A workspace admin can turn it on."
                .into(),
        ));
    }
    if let Some(max) = policy.runs_per_day
        && s.db.ai_runs_today(&scope).await? >= max as i64
    {
        return Err(ApiError::Status(
            StatusCode::TOO_MANY_REQUESTS,
            "quota_exceeded",
            format!("This workspace has asked {max} questions today (UTC)."),
        ));
    }
    let run = s.db.create_ai_run(&scope, project, &b.question).await?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/copilot", tag = "ai",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, description = "Recent questions, newest first", body = [AiRun]), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_runs(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<AiRun>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    Ok(Json(s.db.list_ai_runs(&scope, project, 30).await?))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/copilot/{run_id}", tag = "ai",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Copilot run id")),
    responses((status = 200, body = AiRun), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_run(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<AiRun>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    Ok(Json(s.db.get_ai_run(&scope, run_id).await?))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/copilot/{run_id}/steps", tag = "ai",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Copilot run id")),
    responses((status = 200, description = "Execution trace: model calls, validations, tool runs", body = [AiStep]),
              (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_steps(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<AiStep>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    s.db.get_ai_run(&scope, run_id).await?;
    Ok(Json(s.db.list_ai_steps(&scope, run_id).await?))
}

#[derive(Debug, Default, Deserialize, ToSchema)]
pub struct ApproveRequest {
    /// Edited SQL to run instead of the proposal (validated again).
    #[serde(default)]
    pub sql: Option<String>,
    /// Run the SQL without the plan's proposed statistical analysis.
    #[serde(default)]
    pub skip_analysis: bool,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/copilot/{run_id}/approve", tag = "ai",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Copilot run id")),
    request_body = ApproveRequest,
    responses((status = 200, description = "Execution queued", body = AiRun), (status = 400, description = "Edited SQL rejected", body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, description = "Not awaiting approval", body = crate::error::ErrorBody)))]
pub async fn approve(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<ApproveRequest>,
) -> ApiResult<Json<AiRun>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let run = s.db.get_ai_run(&scope, run_id).await?;
    let sql = match b.sql.as_deref().map(str::trim).filter(|x| !x.is_empty()) {
        Some(edited) if Some(edited) != run.sql_text.as_deref() => {
            // The researcher's edit passes the same validation as the model's proposal.
            let lake = s.lake.as_ref().ok_or(ApiError::Status(
                StatusCode::SERVICE_UNAVAILABLE,
                "query_unavailable",
                "Querying is not enabled on this deployment.".into(),
            ))?;
            let (tables, hidden) =
                rdl_ai::policy::ai_tables(&s.db, &scope, ProjectId(run.project_id))
                    .await
                    .map_err(|e| {
                        ApiError::Status(StatusCode::BAD_REQUEST, "query_rejected", e.to_string())
                    })?;
            rdl_ai::policy::check_ai_sql(edited, &hidden).map_err(|e| {
                ApiError::Status(StatusCode::FORBIDDEN, "query_forbidden", e.to_string())
            })?;
            lake.explain(&tables, edited, s.settings.query.limits())
                .await
                .map_err(|e| match e {
                    rdl_lake::query::QueryError::Forbidden(m) => {
                        ApiError::Status(StatusCode::FORBIDDEN, "query_forbidden", m)
                    }
                    other => ApiError::Status(
                        StatusCode::BAD_REQUEST,
                        "query_rejected",
                        other.to_string(),
                    ),
                })?;
            edited.to_string()
        }
        _ => run.sql_text.clone().unwrap_or_default(),
    };
    Ok(Json(
        s.db.approve_ai_run_with(&scope, run_id, &sql, b.skip_analysis)
            .await?,
    ))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/copilot/{run_id}/reject", tag = "ai",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Copilot run id")),
    responses((status = 200, body = AiRun), (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody)))]
pub async fn reject(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<AiRun>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    Ok(Json(s.db.reject_ai_run(&scope, run_id).await?))
}

/// An AI provider this deployment offers (US-10.6). Keys are never shown.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct AiProviderOption {
    /// The name a tenant's policy uses; null for the deployment default.
    #[schema(required = true)]
    pub name: Option<String>,
    /// `anthropic:<model>`, `openai-compatible:<model>`, `bedrock:<model>` or `azure-openai:<deployment>`.
    pub label: String,
}

#[utoipa::path(get, path = "/v1/ai/providers", tag = "ai",
    responses((status = 200, description = "The default first (when configured), then the named providers", body = [AiProviderOption]),
              (status = 401, body = crate::error::ErrorBody)))]
pub async fn list_ai_providers(
    State(s): State<AppState>,
    _u: AuthUser,
) -> Json<Vec<AiProviderOption>> {
    let mut v: Vec<AiProviderOption> = s
        .settings
        .ai
        .label()
        .map(|label| AiProviderOption { name: None, label })
        .into_iter()
        .collect();
    v.extend(s.settings.ai_providers.iter().filter_map(|(n, p)| {
        p.label().map(|label| AiProviderOption {
            name: Some(n.clone()),
            label,
        })
    }));
    Json(v)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct TestProvider {
    /// A named provider; omit for the deployment default.
    #[serde(default)]
    pub provider: Option<String>,
}

#[derive(Debug, serde::Serialize, ToSchema)]
pub struct ProviderTest {
    pub ok: bool,
    /// `kind:model` of the provider that was called.
    pub label: Option<String>,
    /// The model the service reported.
    pub model: Option<String>,
    pub latency_ms: u64,
    /// Why it failed, in plain words (no keys).
    pub error: Option<String>,
}

/// EN-4.4: one tiny request (no workspace data) to check that a provider answers.
#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/ai/providers/test", tag = "ai",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = TestProvider,
    responses((status = 200, description = "Result of the call (audited `ai.provider_test`)", body = ProviderTest),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn test_ai_provider(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<TestProvider>,
) -> ApiResult<Json<ProviderTest>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    let settings = match &b.provider {
        None => &s.settings.ai,
        Some(n) => s.settings.ai_providers.get(n).ok_or_else(|| {
            ApiError::Invalid(format!("provider {n} is not available in this deployment"))
        })?,
    };
    let label = settings.label();
    let started = std::time::Instant::now();
    let result = match settings.build() {
        Ok(Some(p)) => p
            .complete(rdl_ai::provider::LlmRequest {
                system: "You are a connection check. Answer with JSON only.".into(),
                user: "Reply with {\"ok\": true}.".into(),
                max_tokens: 16,
            })
            .await
            .map(|r| r.model),
        Ok(None) => Err(rdl_ai::provider::LlmError::Disabled),
        Err(e) => Err(e),
    };
    let latency_ms = started.elapsed().as_millis() as u64;
    let error = result.as_ref().err().map(|e| e.to_string());
    let ev = if error.is_none() {
        rdl_db::AuditEvent::success("ai.provider_test", "tenant", tenant_id)
    } else {
        rdl_db::AuditEvent::failure("ai.provider_test", "tenant", tenant_id)
    };
    s.db.record_audit(
        &scope,
        ev.with_metadata(serde_json::json!({ "provider": b.provider, "label": label })),
    )
    .await?;
    Ok(Json(ProviderTest {
        ok: error.is_none(),
        label,
        model: result.ok(),
        latency_ms,
        error,
    }))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct UsageQuery {
    /// Days back from now (1-366, default 30).
    pub days: Option<i32>,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/ai/usage", tag = "ai",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), UsageQuery),
    responses((status = 200, description = "Runs, model calls and tokens per provider and model", body = Vec<rdl_db::AiUsage>),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn ai_usage(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    axum::extract::Query(q): axum::extract::Query<UsageQuery>,
) -> ApiResult<Json<Vec<rdl_db::AiUsage>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    Ok(Json(s.db.ai_usage(&scope, q.days.unwrap_or(30)).await?))
}
