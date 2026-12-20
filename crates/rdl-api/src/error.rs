//! API error type. Responses are actionable but never include SQL, stack
//! traces, tokens or data values (doc 05 Definition of Done).

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rdl_core::AuthzError;
use rdl_db::DbError;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("authentication required")]
    Unauthorized,
    #[error("forbidden")]
    Forbidden,
    #[error("multi-factor authentication required")]
    MfaRequired,
    #[error("recent sign-in required")]
    StepUpRequired,
    #[error("not found")]
    NotFound,
    #[error("conflict")]
    Conflict(String),
    #[error("invalid request: {0}")]
    Invalid(String),
    /// A specific status, stable code and safe message (query errors, limits).
    #[error("{1}: {2}")]
    Status(StatusCode, &'static str, String),
    #[error("internal error")]
    Internal(#[source] anyhow::Error),
}

impl From<DbError> for ApiError {
    fn from(e: DbError) -> Self {
        match e {
            DbError::NotFound => ApiError::NotFound,
            DbError::Conflict(m) => ApiError::Conflict(m),
            DbError::Invalid(m) => ApiError::Invalid(m),
            DbError::LeaseLost => ApiError::Conflict("changed concurrently".into()),
            DbError::Forbidden => ApiError::Status(
                axum::http::StatusCode::FORBIDDEN,
                "forbidden",
                "You do not have permission to change this project.".into(),
            ),
            DbError::Sqlx(e) => ApiError::Internal(e.into()),
        }
    }
}

impl From<AuthzError> for ApiError {
    fn from(_: AuthzError) -> Self {
        ApiError::Forbidden
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, code, message) = match &self {
            ApiError::Unauthorized => (
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Sign in to continue.".to_string(),
            ),
            ApiError::Forbidden => (
                StatusCode::FORBIDDEN,
                "forbidden",
                "Your role does not allow this action.".to_string(),
            ),
            ApiError::MfaRequired => (
                StatusCode::FORBIDDEN,
                "mfa_required",
                "Sign in again with multi-factor authentication.".to_string(),
            ),
            ApiError::StepUpRequired => (
                StatusCode::FORBIDDEN,
                "step_up_required",
                "Sign in again to confirm this change.".to_string(),
            ),
            ApiError::NotFound => (
                StatusCode::NOT_FOUND,
                "not_found",
                "Resource not found.".to_string(),
            ),
            ApiError::Conflict(m) => (StatusCode::CONFLICT, "conflict", format!("Resource {m}.")),
            ApiError::Invalid(m) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "invalid",
                format!("Invalid request: {m}."),
            ),
            ApiError::Status(st, code, m) => (*st, *code, m.clone()),
            ApiError::Internal(e) => {
                tracing::error!(error = ?e, "internal error");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "Something went wrong. Try again.".to_string(),
                )
            }
        };
        let body = ErrorBody {
            error: ErrorDetail {
                code: code.to_string(),
                message,
            },
        };
        (status, Json(body)).into_response()
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

/// Error response body (documented in the OpenAPI contract).
#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}

#[derive(serde::Serialize, utoipa::ToSchema)]
pub struct ErrorDetail {
    /// Stable machine-readable code, e.g. `not_found`, `mfa_required`.
    pub code: String,
    /// Safe, user-actionable message.
    pub message: String,
}
