//! A project's research design (US-3.2, TD-041): hypotheses, variables,
//! methodology notes and milestones.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId, TenantScope};
use rdl_db::{DesignInput, DesignItem};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/design",
            get(list_design).post(create_design),
        )
        .route(
            "/v1/tenants/{tenant_id}/design/{item_id}",
            put(update_design).delete(delete_design),
        )
}

/// Validate the input, and that a hypothesis cites only this project's runs and reports.
async fn checked(
    s: &AppState,
    scope: &TenantScope,
    project: ProjectId,
    input: &DesignInput,
) -> ApiResult<serde_json::Value> {
    let details = input.validate().map_err(ApiError::Invalid)?;
    for e in details["evidence"].as_array().into_iter().flatten() {
        let (kind, id) = (
            e["kind"].as_str().unwrap_or_default(),
            e["id"].as_str().and_then(|i| Uuid::parse_str(i).ok()),
        );
        let Some(id) = id else { continue };
        if !s
            .db
            .design_evidence_exists(scope, project, kind, id)
            .await?
        {
            return Err(ApiError::Invalid(format!(
                "evidence {kind} {id} is not part of this project"
            )));
        }
    }
    Ok(details)
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/design", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, description = "Hypotheses, variables, notes and milestones, in that order", body = [DesignItem]),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_design(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<DesignItem>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    Ok(Json(s.db.list_design_items(&scope, project).await?))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/design", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = DesignInput,
    responses((status = 201, body = DesignItem), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, description = "The project is archived", body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn create_design(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<DesignInput>,
) -> ApiResult<(StatusCode, Json<DesignItem>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    let details = checked(&s, &scope, project, &input).await?;
    let item =
        s.db.create_design_item(&scope, project, &input, &details)
            .await?;
    Ok((StatusCode::CREATED, Json(item)))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/design/{item_id}", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("item_id" = Uuid, Path, description = "Design item id")),
    request_body = DesignInput,
    responses((status = 200, body = DesignItem), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody),
              (status = 422, description = "Invalid, or the kind changed", body = crate::error::ErrorBody)))]
pub async fn update_design(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, item_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<DesignInput>,
) -> ApiResult<Json<DesignItem>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let current = s.db.get_design_item(&scope, item_id).await?;
    if current.kind != input.kind {
        return Err(ApiError::Invalid(
            "the kind of an item cannot change".into(),
        ));
    }
    let details = checked(&s, &scope, ProjectId(current.project_id), &input).await?;
    Ok(Json(
        s.db.update_design_item(&scope, item_id, &input, &details)
            .await?,
    ))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/design/{item_id}", tag = "projects",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("item_id" = Uuid, Path, description = "Design item id")),
    responses((status = 204, description = "Deleted"), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody)))]
pub async fn delete_design(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, item_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    s.db.delete_design_item(&scope, item_id).await?;
    Ok(StatusCode::NO_CONTENT)
}
