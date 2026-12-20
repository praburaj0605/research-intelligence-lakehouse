//! C2: a person can download their own data (profile, memberships, their queries and
//! activity). Removal goes through the organisation's owners (offboarding), because
//! research data belongs to the organisation, not to one member.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiResult;
use axum::extract::State;
use axum::http::{HeaderValue, header};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};

pub fn router() -> Router<AppState> {
    Router::new().route("/v1/me/export", get(export))
}

#[utoipa::path(get, path = "/v1/me/export", operation_id = "me_export", tag = "me",
    responses((status = 200, description = "The caller's own data as a JSON document (downloaded as a file)", body = serde_json::Value),
              (status = 401, description = "Not signed in", body = crate::error::ErrorBody)))]
pub async fn export(State(s): State<AppState>, u: AuthUser) -> ApiResult<impl IntoResponse> {
    let doc = s.db.user_export(u.user_id).await?;
    if let Err(e) =
        s.db.record_security_event(
            "me.export",
            Some(u.user_id),
            None,
            "me.export",
            serde_json::json!({}),
        )
        .await
    {
        tracing::error!(error = %e, "failed to record security event");
    }
    let mut res = Json(doc).into_response();
    res.headers_mut().insert(
        header::CONTENT_DISPOSITION,
        HeaderValue::from_static("attachment; filename=\"my-data.json\""),
    );
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(res)
}
