//! Bearer-token authentication.
//!
//! Two modes (see `config::AuthMode`):
//! * `dev_hs256`: shared-secret tokens minted by the `dev-token` tool. Dev and test only.
//! * `oidc`: asymmetric tokens from an OIDC provider, verified against its JWKS
//!   with key rotation support. Identity and MFA are delegated to the provider
//!   (doc 04 §4: "avoid implementing identity protocols from scratch").
//!
//! Both modes check signature, expiry, not-before, issuer and audience, then
//! map the token's `sub` to a platform user.

pub mod jwks;
pub mod user_cache;

use crate::config::{AuthMode, AuthSettings};
use crate::{AppState, error::ApiError};
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use jsonwebtoken::{
    Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, decode_header, encode,
};
use rdl_core::UserId;
use serde::{Deserialize, Serialize};
use std::str::FromStr;

/// Claims the platform reads. `iss`, `aud`, `exp` and `nbf` are validated by
/// `jsonwebtoken` from the raw token, so `aud` may be a string or an array.
#[derive(Debug, Clone, Deserialize)]
pub struct Claims {
    pub sub: String,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    /// Authentication methods (RFC 8176), used for `require_mfa`.
    #[serde(default)]
    pub amr: Vec<String>,
    /// When the person last signed in (OIDC `auth_time`, seconds since the epoch).
    #[serde(default)]
    pub auth_time: Option<i64>,
    /// OIDC `email_verified`. Invitations are only accepted for verified emails.
    #[serde(default)]
    pub email_verified: bool,
    /// Every other claim, for SSO group mapping (US-10.4).
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

pub enum Authenticator {
    DevHs256 {
        key: DecodingKey,
        validation: Validation,
    },
    Oidc {
        jwks: jwks::JwksCache,
        issuer: String,
        audience: String,
        algorithms: Vec<Algorithm>,
        require_mfa: bool,
        leeway: u64,
    },
}

impl Authenticator {
    /// JWKS fetch count in OIDC mode (tests and metrics).
    pub fn jwks_fetch_count(&self) -> u64 {
        match self {
            Authenticator::Oidc { jwks, .. } => jwks.fetch_count(),
            Authenticator::DevHs256 { .. } => 0,
        }
    }

    pub fn from_settings(a: &AuthSettings) -> anyhow::Result<Self> {
        Ok(match a.mode {
            AuthMode::DevHs256 => {
                let secret = a
                    .hs256_secret
                    .as_deref()
                    .ok_or_else(|| anyhow::anyhow!("hs256_secret required"))?;
                let mut v = Validation::new(Algorithm::HS256);
                v.set_issuer(&[&a.issuer]);
                v.set_audience(&[&a.audience]);
                v.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
                v.leeway = a.leeway_secs;
                Authenticator::DevHs256 {
                    key: DecodingKey::from_secret(secret.as_bytes())?,
                    validation: v,
                }
            }
            AuthMode::Oidc => {
                let algorithms = a
                    .algorithms
                    .iter()
                    .map(|s| {
                        Algorithm::from_str(s).map_err(|_| anyhow::anyhow!("unknown algorithm {s}"))
                    })
                    .collect::<anyhow::Result<Vec<_>>>()?;
                Authenticator::Oidc {
                    jwks: jwks::JwksCache::new(
                        &a.issuer,
                        a.jwks_url.clone(),
                        std::time::Duration::from_secs(a.jwks_ttl_secs),
                        std::time::Duration::from_secs(a.jwks_min_refresh_secs),
                    )?,
                    issuer: a.issuer.clone(),
                    audience: a.audience.clone(),
                    algorithms,
                    require_mfa: a.require_mfa,
                    leeway: a.leeway_secs,
                }
            }
        })
    }

    pub async fn verify(&self, token: &str) -> Result<Claims, ApiError> {
        match self {
            Authenticator::DevHs256 { key, validation } => {
                // Dev tokens come from our own tool; their email counts as verified.
                let mut c = decode::<Claims>(token, key, validation)
                    .map(|d| d.claims)
                    .map_err(|_| ApiError::Unauthorized)?;
                c.email_verified = c.email.is_some();
                Ok(c)
            }
            Authenticator::Oidc {
                jwks,
                issuer,
                audience,
                algorithms,
                require_mfa,
                leeway,
            } => {
                let header = decode_header(token).map_err(|_| ApiError::Unauthorized)?;
                // Algorithm-confusion defence: the token's alg must be allowed
                // AND match the algorithm bound to the key it names.
                if !algorithms.contains(&header.alg) {
                    return Err(ApiError::Unauthorized);
                }
                let kid = header.kid.ok_or(ApiError::Unauthorized)?;
                let (key, key_alg) = jwks.key_for(&kid).await.ok_or(ApiError::Unauthorized)?;
                if key_alg != header.alg {
                    return Err(ApiError::Unauthorized);
                }
                let mut v = Validation::new(key_alg);
                v.set_issuer(&[issuer]);
                v.set_audience(&[audience]);
                v.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
                v.validate_nbf = true;
                v.leeway = *leeway;
                let claims = decode::<Claims>(token, &key, &v)
                    .map(|d| d.claims)
                    .map_err(|_| ApiError::Unauthorized)?;
                if *require_mfa && !claims.amr.iter().any(|m| m == "mfa") {
                    return Err(ApiError::MfaRequired);
                }
                Ok(claims)
            }
        }
    }
}

/// Claims written by the `dev-token` tool and the test suite.
#[derive(Debug, Serialize)]
pub struct DevClaims<'a> {
    pub sub: &'a str,
    pub iss: &'a str,
    pub aud: &'a str,
    pub exp: u64,
    pub email: Option<&'a str>,
}

/// Mint an HS256 development token.
pub fn mint_dev_token(secret: &str, claims: &DevClaims<'_>) -> anyhow::Result<String> {
    Ok(encode(
        &Header::default(),
        claims,
        &EncodingKey::from_secret(secret.as_bytes())?,
    )?)
}

/// Authenticated user, resolved from a verified token.
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user_id: UserId,
    pub subject: String,
    /// Present only when the identity provider verified the email.
    pub verified_email: Option<String>,
    /// Claims beyond the standard ones (groups, roles), for SSO mapping.
    pub extra_claims: std::sync::Arc<serde_json::Value>,
    /// The sign-in carried multi-factor authentication (`amr` includes "mfa").
    pub mfa: bool,
    /// OIDC `auth_time`: when the person last signed in, if the provider says.
    pub auth_time: Option<i64>,
}

impl AuthUser {
    /// S4: refuse a sensitive change unless the sign-in is recent. A missing `auth_time`
    /// counts as not recent, so a provider that omits it cannot skip the check.
    pub fn require_fresh(&self, s: &AppState) -> Result<(), ApiError> {
        let max = s.settings.auth.step_up_max_age_secs as i64;
        if max == 0 {
            return Ok(());
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        match self.auth_time {
            Some(t) if now - t <= max && t <= now + 60 => Ok(()),
            _ => Err(ApiError::StepUpRequired),
        }
    }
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
        let claims = state.auth.verify(token).await?;
        // Only a verified email is stored: the users.email column is unique,
        // so storing unverified addresses would let anyone squat someone
        // else's email and lock them out.
        let email = if claims.email_verified {
            claims.email.as_deref()
        } else {
            None
        };
        let name = claims.name.as_deref();
        let user_id = match state.users.get(&claims.sub, email, name) {
            Some(id) => id,
            None => {
                let user = state.db.upsert_user(&claims.sub, email, name).await?;
                state.users.put(&claims.sub, email, name, UserId(user.id));
                UserId(user.id)
            }
        };
        let verified_email = if claims.email_verified {
            claims.email.clone()
        } else {
            None
        };
        let mfa = claims.amr.iter().any(|m| m == "mfa");
        Ok(AuthUser {
            user_id,
            mfa,
            auth_time: claims.auth_time,
            subject: claims.sub,
            verified_email,
            extra_claims: std::sync::Arc::new(serde_json::Value::Object(claims.extra)),
        })
    }
}
