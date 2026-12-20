//! Layered policy (AM-4.4, TD-084).

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::{scope_for, scope_owner};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, put};
use axum::{Json, Router};
use rdl_core::Action;
use rdl_db::EffectivePolicy;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/tenants/{tenant_id}/policy", get(get_policy))
        .route("/v1/tenants/{tenant_id}/policy/mfa", put(set_mfa))
        .route("/v1/platform/policy", get(platform_get))
        .route("/v1/platform/policy/{key}", put(platform_set))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/policy", operation_id = "policy_get", tag = "policy",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, description = "What applies to this organisation and which settings a platform rule has locked", body = EffectivePolicy),
              (status = 403, body = crate::error::ErrorBody)))]
pub async fn get_policy(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
) -> ApiResult<Json<EffectivePolicy>> {
    let scope = scope_for(&s, &u, t, Action::TenantManageSettings).await?;
    Ok(Json(s.db.effective_policy(&scope).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct Required {
    required: bool,
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/policy/mfa", operation_id = "policy_set_mfa", tag = "policy",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = Required,
    responses((status = 200, description = "Set (audited `tenant.mfa_required`; owners only). A platform rule still applies if it is stricter", body = EffectivePolicy),
              (status = 403, body = crate::error::ErrorBody)))]
pub async fn set_mfa(
    State(s): State<AppState>,
    u: AuthUser,
    Path(t): Path<Uuid>,
    Json(b): Json<Required>,
) -> ApiResult<Json<EffectivePolicy>> {
    let scope = scope_owner(&s, &u, t, Action::TenantManageSettings).await?;
    s.db.set_org_mfa(&scope, b.required).await?;
    Ok(Json(s.db.effective_policy(&scope).await?))
}

#[derive(Serialize, ToSchema)]
pub struct PlatformPolicyView {
    /// false = downloads are off in every organisation.
    export: Option<bool>,
    /// false = the copilot is off in every organisation.
    ai: Option<bool>,
    /// true = every sign-in must carry MFA.
    mfa: Option<bool>,
    /// Largest archive retention (days) an organisation may choose.
    retention_max_days: Option<i32>,
}

#[utoipa::path(get, path = "/v1/platform/policy", operation_id = "platform_get_policy", tag = "policy",
    responses((status = 200, body = PlatformPolicyView), (status = 403, body = crate::error::ErrorBody)))]
pub async fn platform_get(
    State(s): State<AppState>,
    u: AuthUser,
) -> ApiResult<Json<PlatformPolicyView>> {
    if s.db.platform_role(u.user_id).await?.is_none() {
        return Err(ApiError::Forbidden);
    }
    let p = s.db.platform_policy().await?;
    Ok(Json(PlatformPolicyView {
        export: p.export,
        ai: p.ai,
        mfa: p.mfa,
        retention_max_days: p.retention_max_days,
    }))
}

#[derive(Deserialize, ToSchema)]
pub struct PolicyValue {
    /// For `export`, `ai`, `mfa`. Null with a null `days` clears the rule.
    #[serde(default)]
    #[schema(required = true)]
    value: Option<bool>,
    /// For `retention`: the largest number of days.
    #[serde(default)]
    #[schema(required = true)]
    days: Option<i32>,
}

#[utoipa::path(put, path = "/v1/platform/policy/{key}", operation_id = "platform_set_policy", tag = "policy",
    params(("key" = String, Path, description = "export, ai, mfa or retention")), request_body = PolicyValue,
    responses((status = 204, description = "Rule set or cleared (audited `policy.set`); platform owners and operators only"),
              (status = 403, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn platform_set(
    State(s): State<AppState>,
    u: AuthUser,
    Path(key): Path<String>,
    Json(b): Json<PolicyValue>,
) -> ApiResult<StatusCode> {
    let (bv, iv) = if key == "retention" {
        (None, b.days)
    } else {
        (b.value, None)
    };
    if (key == "retention" && b.value.is_some()) || (key != "retention" && b.days.is_some()) {
        return Err(ApiError::Invalid(
            "use `days` for retention and `value` for the others".into(),
        ));
    }
    s.db.set_platform_policy(u.user_id, &key, bv, iv)
        .await
        .map_err(|e| match e {
            rdl_db::DbError::Forbidden => ApiError::Forbidden,
            e => e.into(),
        })?;
    Ok(StatusCode::NO_CONTENT)
}
