//! Bearer-token authentication. Verifies signature, expiry, issuer and
//! audience, then maps the OIDC subject to a platform user.

use crate::{AppState, error::ApiError};
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};
use rdl_core::UserId;
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
pub struct Claims {
    pub sub: String,
    pub exp: u64,
    pub iss: String,
    pub aud: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

/// Authenticated user, resolved from a verified token.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user_id: UserId,
    pub subject: String,
}

pub fn verify(token: &str, state: &AppState) -> Result<Claims, ApiError> {
    let mut v = Validation::new(Algorithm::HS256);
    v.set_issuer(&[&state.settings.auth.issuer]);
    v.set_audience(&[&state.settings.auth.audience]);
    v.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    let key = DecodingKey::from_secret(state.settings.auth.hs256_secret.as_bytes())
        .map_err(|_| ApiError::Unauthorized)?;
    decode::<Claims>(token, &key, &v)
        .map(|d| d.claims)
        .map_err(|_| ApiError::Unauthorized)
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .ok_or(ApiError::Unauthorized)?;
        let token = header
            .strip_prefix("Bearer ")
            .ok_or(ApiError::Unauthorized)?;
        let claims = verify(token, state)?;
        let user = state
            .db
            .upsert_user(&claims.sub, claims.email.as_deref(), claims.name.as_deref())
            .await?;
        Ok(AuthUser {
            user_id: UserId(user.id),
            subject: claims.sub,
        })
    }
}
