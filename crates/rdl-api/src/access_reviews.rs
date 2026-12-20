//! Access reviews (AM-5.2, TD-082). Owners only.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::routes::scope_owner;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use rdl_core::Action;
use rdl_db::AccessReview;
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/access-reviews",
            post(start).get(latest),
        )
        .route(
            "/v1/tenants/{tenant_id}/access-reviews/{id}/items/{user_id}",
            post(decide),
        )
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/access-reviews", operation_id = "access_review_start", tag = "access-reviews",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 201, description = "Review started (audited `access_review.start`); lists owners, admins, workspace owners, data stewards and guests", body = AccessReview),
              (status = 403, body = crate::error::ErrorBody), (status = 409, description = "A review is already open", body = crate::error::ErrorBody)))]
pub async fn start(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
) -> ApiResult<(StatusCode, Json<AccessReview>)> {
    let scope = scope_owner(&s, &u, t, Action::TenantManageMembers).await?;
    Ok((
        StatusCode::CREATED,
        Json(s.db.start_access_review(&scope).await?),
    ))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/access-reviews", operation_id = "access_review_latest", tag = "access-reviews",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, description = "The latest review, or null", body = Option<AccessReview>), (status = 403, body = crate::error::ErrorBody)))]
pub async fn latest(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
) -> ApiResult<Json<Option<AccessReview>>> {
    let scope = scope_owner(&s, &u, t, Action::TenantManageMembers).await?;
    Ok(Json(s.db.latest_access_review(&scope).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct Decision {
    /// `keep` or `remove`.
    decision: String,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/access-reviews/{id}/items/{user_id}", operation_id = "access_review_decide", tag = "access-reviews",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("id" = Uuid, Path, description = "Review id"), ("user_id" = Uuid, Path, description = "Person under review")),
    request_body = Decision,
    responses((status = 200, description = "Decided (audited `access_review.decide`); remove also removes the member. Closes the review when all are decided", body = AccessReview),
              (status = 403, description = "Not an owner, or deciding on yourself", body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn decide(
    State(s): State<AppState>,
    u: AuthUser,
    Path((t, id, user)): Path<(Uuid, Uuid, Uuid)>,
    Json(b): Json<Decision>,
) -> ApiResult<Json<AccessReview>> {
    let scope = scope_owner(&s, &u, t, Action::TenantManageMembers).await?;
    let remove = match b.decision.as_str() {
        "keep" => false,
        "remove" => true,
        _ => return Err(rdl_db::DbError::Invalid("decision must be keep or remove".into()).into()),
    };
    Ok(Json(
        s.db.decide_review_item(&scope, id, user, remove).await?,
    ))
}
