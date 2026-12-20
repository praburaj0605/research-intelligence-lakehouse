//! Tenant settings: institutional SSO role mapping (US-10.4; TD-033) and the
//! workspace brand colour (TD-048).

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::routes::{scope_for, scope_owner};
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use rdl_core::Action;
use rdl_db::{Branding, SsoMapping};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/tenants/{tenant_id}/sso", get(get_sso).put(set_sso))
        .route(
            "/v1/tenants/{tenant_id}/branding",
            get(get_branding).put(set_branding),
        )
        .route("/v1/features", get(features))
}

/// What this deployment runs (US-1.5): the UI hides what is off.
#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct Features {
    /// Silver Iceberg tables and SQL (a lake catalog is configured).
    pub lakehouse: bool,
    /// The AI copilot (a model provider is configured; tenants still opt in).
    pub copilot: bool,
    /// Statistical analysis (a statistics engine is configured).
    pub statistics: bool,
    /// Invited people get an email (US-2.2: an SMTP server is configured).
    pub invitation_emails: bool,
    /// Final reports can be shared with anyone who has the link (TD-067).
    pub public_report_links: bool,
    /// Dataset search can also match by meaning, for tenants with AI on (TD-068).
    pub meaning_search: bool,
}

#[utoipa::path(get, path = "/v1/features", tag = "identity",
    responses((status = 200, body = Features), (status = 401, body = crate::error::ErrorBody)))]
pub async fn features(State(s): State<AppState>, _u: AuthUser) -> Json<Features> {
    let lake = s.lake.is_some();
    Json(Features {
        lakehouse: lake,
        copilot: lake && s.settings.ai != rdl_ai::AiSettings::Disabled,
        statistics: lake && s.settings.stats.enabled,
        invitation_emails: s.settings.email.enabled(),
        public_report_links: s.settings.reports.public_links,
        meaning_search: !s.embedders.is_empty(),
    })
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/sso", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = SsoMapping), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_sso(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<SsoMapping>> {
    let scope = scope_owner(&s, &u, tenant_id, Action::TenantManageSettings).await?;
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
    u.require_fresh(&s)?;
    let scope = scope_owner(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    Ok(Json(s.db.set_sso_mapping(&scope, &m).await?))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/branding", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, description = "The workspace brand; readable by every member", body = Branding),
              (status = 401, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_branding(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<Branding>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantRead).await?;
    Ok(Json(s.db.branding(&scope).await?))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/branding", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = Branding,
    responses((status = 200, description = "Applied for every member (audited `tenant_branding.update`); null restores the default", body = Branding),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn set_branding(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<Branding>,
) -> ApiResult<Json<Branding>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    Ok(Json(s.db.set_branding(&scope, &b).await?))
}
