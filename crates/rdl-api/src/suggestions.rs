//! Suggestions about a project's data (US-5.4, US-5.5, TD-044): list them,
//! compute them again, and accept, reject or edit one.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId};
use rdl_db::{Job, SUGGEST_JOB, Suggestion, SuggestionDecision};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/suggestions",
            get(list_suggestions),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/suggestions/refresh",
            post(refresh_suggestions),
        )
        .route(
            "/v1/tenants/{tenant_id}/suggestions/{suggestion_id}",
            put(decide_suggestion),
        )
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/suggestions", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, description = "Joins first, then column meanings; proposed before decided", body = [Suggestion]),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_suggestions(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<Suggestion>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    Ok(Json(s.db.list_suggestions(&scope, project).await?))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/suggestions/refresh", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 202, description = "Computing (a refresh already in progress is returned instead of a new one)", body = Job),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "The project is archived", body = crate::error::ErrorBody)))]
pub async fn refresh_suggestions(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<(StatusCode, Json<Job>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let project = ProjectId(project_id);
    let p = s.db.get_project(&scope, project).await?;
    if p.archived_at.is_some() {
        return Err(ApiError::Conflict("is archived".into()));
    }
    if !s.db.project_writable(&scope, project).await? {
        return Err(ApiError::Forbidden);
    }
    let busy =
        s.db.list_project_jobs(&scope, project, SUGGEST_JOB, 5)
            .await?
            .into_iter()
            .find(|j| j.status == "queued" || j.status == "running");
    let job = match busy {
        Some(j) => j,
        None => {
            s.db.enqueue_job(
                &scope,
                rdl_db::NewJob {
                    kind: SUGGEST_JOB.into(),
                    idempotency_key: format!("{SUGGEST_JOB}:{project_id}:{}", Uuid::now_v7()),
                    project_id: Some(project),
                    payload: serde_json::json!({}),
                    max_attempts: 3,
                },
            )
            .await?
            .0
        }
    };
    Ok((StatusCode::ACCEPTED, Json(job)))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/suggestions/{suggestion_id}", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("suggestion_id" = Uuid, Path, description = "Suggestion id")),
    request_body = SuggestionDecision,
    responses((status = 200, body = Suggestion), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, description = "The project is archived", body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn decide_suggestion(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, suggestion_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<SuggestionDecision>,
) -> ApiResult<Json<Suggestion>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let current = s.db.get_suggestion(&scope, suggestion_id).await?;
    let decision = input.validate(&current.kind).map_err(ApiError::Invalid)?;
    Ok(Json(
        s.db.decide_suggestion(&scope, suggestion_id, &input.status, decision.as_ref())
            .await?,
    ))
}
