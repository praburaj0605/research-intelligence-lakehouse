//! Tenant settings: institutional SSO role mapping (US-10.4; TD-033).

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use rdl_core::Action;
use rdl_db::SsoMapping;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new().route("/v1/tenants/{tenant_id}/sso", get(get_sso).put(set_sso))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/sso", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = SsoMapping), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_sso(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<SsoMapping>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    Ok(Json(s.db.sso_mapping(&scope).await?))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/sso", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = SsoMapping,
    responses((status = 200, description = "Applied at each user's next sign-in (audited `tenant_sso.update`)", body = SsoMapping),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn set_sso(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(m): Json<SsoMapping>,
) -> ApiResult<Json<SsoMapping>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    Ok(Json(s.db.set_sso_mapping(&scope, &m).await?))
}
