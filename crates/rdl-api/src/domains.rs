//! Verified email domains (AM-2.5, TD-086). Owners only.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_owner;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rdl_core::Action;
use rdl_db::TenantDomain;
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/tenants/{tenant_id}/domains", get(list).post(add))
        .route(
            "/v1/tenants/{tenant_id}/domains/{domain}/verify",
            post(verify),
        )
        .route(
            "/v1/tenants/{tenant_id}/domains/{domain}",
            axum::routing::delete(remove),
        )
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/domains", operation_id = "domains_list", tag = "domains",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = Vec<TenantDomain>), (status = 403, body = crate::error::ErrorBody)))]
pub async fn list(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
) -> ApiResult<Json<Vec<TenantDomain>>> {
    let scope = scope_owner(&s, &u, t, Action::TenantManageSettings).await?;
    Ok(Json(s.db.list_domains(&scope).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct NewDomain {
    /// For example `example.edu`.
    domain: String,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/domains", operation_id = "domains_add", tag = "domains",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = NewDomain,
    responses((status = 201, description = "Claimed (audited `domain.add`). Publish the TXT record, then verify", body = TenantDomain),
              (status = 403, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn add(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
    Json(b): Json<NewDomain>,
) -> ApiResult<(StatusCode, Json<TenantDomain>)> {
    let scope = scope_owner(&s, &u, t, Action::TenantManageSettings).await?;
    Ok((
        StatusCode::CREATED,
        Json(s.db.add_domain(&scope, &b.domain).await?),
    ))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/domains/{domain}/verify", operation_id = "domains_verify", tag = "domains",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("domain" = String, Path, description = "The domain")),
    responses((status = 200, description = "Verified (audited `domain.verify`)", body = TenantDomain),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Another organisation verified it first", body = crate::error::ErrorBody),
              (status = 422, description = "The TXT record was not found", body = crate::error::ErrorBody)))]
pub async fn verify(
    State(s): State<AppState>,
    u: AuthUser,
    Path((t, domain)): Path<(Uuid, String)>,
) -> ApiResult<Json<TenantDomain>> {
    let scope = scope_owner(&s, &u, t, Action::TenantManageSettings).await?;
    let (token, done) = s.db.domain_token(&scope, &domain).await?;
    if !done {
        let d = rdl_db::domains::normalise(&domain)?;
        let want = format!("rdl-verify={token}");
        let found = s
            .dns
            .txt(&format!("_rdl-verify.{d}"))
            .await
            .map_err(|e| ApiError::Invalid(format!("could not look up the DNS record: {e}")))?;
        if !found.iter().any(|r| r.trim() == want) {
            return Err(ApiError::Invalid(format!(
                "no TXT record _rdl-verify.{d} with the value {want} was found yet; DNS changes can take a while"
            )));
        }
        s.db.mark_domain_verified(&scope, &d).await?;
    }
    let all = s.db.list_domains(&scope).await?;
    let d = rdl_db::domains::normalise(&domain)?;
    all.into_iter()
        .find(|x| x.domain == d)
        .map(Json)
        .ok_or(ApiError::NotFound)
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/domains/{domain}", operation_id = "domains_remove", tag = "domains",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("domain" = String, Path, description = "The domain")),
    responses((status = 204, description = "Removed (audited `domain.remove`); sign-in stops using it at once"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn remove(
    State(s): State<AppState>,
    u: AuthUser,
    Path((t, domain)): Path<(Uuid, String)>,
) -> ApiResult<StatusCode> {
    let scope = scope_owner(&s, &u, t, Action::TenantManageSettings).await?;
    s.db.remove_domain(&scope, &domain).await?;
    Ok(StatusCode::NO_CONTENT)
}
