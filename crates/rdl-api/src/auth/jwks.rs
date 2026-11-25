//! JWKS cache with OIDC discovery and key rotation.
//!
//! * Keys are cached for `TTL`. A stale cache is refreshed on use; if the
//!   provider is unreachable, previously known keys keep working (graceful
//!   degradation) until the refresh succeeds.
//! * An unknown `kid` (typical right after the provider rotates keys)
//!   triggers a refresh, rate-limited to one per `MIN_REFRESH` so that tokens
//!   with random kids cannot be used to hammer the provider.
//! * Only signing keys with an asymmetric algorithm are kept; each key is bound
//!   to exactly one algorithm.

use jsonwebtoken::jwk::{AlgorithmParameters, EllipticCurve, Jwk, JwkSet, PublicKeyUse};
use jsonwebtoken::{Algorithm, DecodingKey};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};

const MAX_BODY: usize = 256 * 1024;

#[derive(Default)]
struct State {
    keys: HashMap<String, (DecodingKey, Algorithm)>,
    fetched_at: Option<Instant>,
    last_attempt: Option<Instant>,
    jwks_url: Option<String>,
}

pub struct JwksCache {
    client: reqwest::Client,
    issuer: String,
    configured_url: Option<String>,
    ttl: Duration,
    min_refresh: Duration,
    state: RwLock<State>,
    refresh: Mutex<()>,
    fetches: std::sync::atomic::AtomicU64,
}

impl JwksCache {
    pub fn new(
        issuer: &str,
        jwks_url: Option<String>,
        ttl: Duration,
        min_refresh: Duration,
    ) -> anyhow::Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            client,
            issuer: issuer.trim_end_matches('/').to_string(),
            configured_url: jwks_url,
            ttl,
            min_refresh,
            state: RwLock::new(State::default()),
            refresh: Mutex::new(()),
            fetches: Default::default(),
        })
    }

    /// Number of JWKS documents fetched (for tests and metrics).
    pub fn fetch_count(&self) -> u64 {
        self.fetches.load(std::sync::atomic::Ordering::Relaxed)
    }

    pub async fn key_for(&self, kid: &str) -> Option<(DecodingKey, Algorithm)> {
        {
            let s = self.state.read().await;
            let fresh = s.fetched_at.is_some_and(|t| t.elapsed() < self.ttl);
            if let Some(k) = s.keys.get(kid)
                && fresh
            {
                return Some(k.clone());
            }
        }
        let before = self.state.read().await.fetched_at;
        self.refresh_if_allowed(before).await;
        self.state.read().await.keys.get(kid).cloned()
    }

    async fn refresh_if_allowed(&self, seen_fetch: Option<Instant>) {
        let _guard = self.refresh.lock().await;
        {
            let s = self.state.read().await;
            // Another task refreshed while we waited for the lock.
            if s.fetched_at != seen_fetch {
                return;
            }
            if s.last_attempt
                .is_some_and(|t| t.elapsed() < self.min_refresh)
            {
                return;
            }
        }
        let url = self.state.read().await.jwks_url.clone();
        let result = self.fetch(url).await;
        let mut s = self.state.write().await;
        s.last_attempt = Some(Instant::now());
        match result {
            Ok((url, keys)) => {
                s.jwks_url = Some(url);
                s.keys = keys;
                s.fetched_at = Some(Instant::now());
            }
            Err(e) => {
                tracing::warn!(error = %e, "JWKS refresh failed; keeping previously known keys")
            }
        }
    }

    async fn fetch(
        &self,
        known_url: Option<String>,
    ) -> anyhow::Result<(String, HashMap<String, (DecodingKey, Algorithm)>)> {
        let url = match known_url.or_else(|| self.configured_url.clone()) {
            Some(u) => u,
            None => self.discover().await?,
        };
        let bytes = self.get_limited(&url).await?;
        self.fetches
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let set: JwkSet = serde_json::from_slice(&bytes)?;
        let mut keys = HashMap::new();
        for jwk in &set.keys {
            if let Some((kid, alg)) = usable(jwk)
                && let Ok(key) = DecodingKey::from_jwk(jwk)
            {
                keys.insert(kid, (key, alg));
            }
        }
        if keys.is_empty() {
            anyhow::bail!("JWKS contained no usable signing keys");
        }
        Ok((url, keys))
    }

    async fn discover(&self) -> anyhow::Result<String> {
        #[derive(serde::Deserialize)]
        struct Discovery {
            issuer: String,
            jwks_uri: String,
        }
        let url = format!("{}/.well-known/openid-configuration", self.issuer);
        let d: Discovery = serde_json::from_slice(&self.get_limited(&url).await?)?;
        if d.issuer.trim_end_matches('/') != self.issuer {
            anyhow::bail!("discovery issuer mismatch");
        }
        Ok(d.jwks_uri)
    }

    async fn get_limited(&self, url: &str) -> anyhow::Result<Vec<u8>> {
        let res = self.client.get(url).send().await?.error_for_status()?;
        if res.content_length().is_some_and(|l| l as usize > MAX_BODY) {
            anyhow::bail!("response too large");
        }
        let bytes = res.bytes().await?;
        if bytes.len() > MAX_BODY {
            anyhow::bail!("response too large");
        }
        Ok(bytes.to_vec())
    }
}

/// A key is usable if it has a kid, is not marked for encryption, and maps to
/// exactly one asymmetric signing algorithm.
fn usable(jwk: &Jwk) -> Option<(String, Algorithm)> {
    let kid = jwk.common.key_id.clone()?;
    if matches!(jwk.common.public_key_use, Some(PublicKeyUse::Encryption)) {
        return None;
    }
    let alg = match jwk.common.key_algorithm {
        Some(ka) => Algorithm::try_from(ka).ok()?,
        None => match &jwk.algorithm {
            AlgorithmParameters::RSA(_) => Algorithm::RS256,
            AlgorithmParameters::EllipticCurve(ec) => match ec.curve {
                EllipticCurve::P256 => Algorithm::ES256,
                EllipticCurve::P384 => Algorithm::ES384,
                _ => return None,
            },
            _ => return None,
        },
    };
    let asymmetric = matches!(
        alg,
        Algorithm::RS256
            | Algorithm::RS384
            | Algorithm::RS512
            | Algorithm::PS256
            | Algorithm::PS384
            | Algorithm::PS512
            | Algorithm::ES256
            | Algorithm::ES384
    );
    asymmetric.then_some((kid, alg))
}
