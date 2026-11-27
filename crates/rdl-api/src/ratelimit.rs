//! Request rate limiting (KI-033, threat model T14).
//!
//! A token bucket per caller: per bearer token when one is sent (keyed by
//! its SHA-256, never the token itself), otherwise per client address. Each
//! API process keeps its own buckets, so the cluster-wide limit is the
//! per-process limit times the replicas; the ingress adds its own limit per
//! client address in front (deploy/k8s). Health and metrics are exempt.
//! Expensive work has its own per-tenant quotas; this bounds everything else,
//! including repeated failed sign-ins.

use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default)]
pub struct RateLimitSettings {
    /// Sustained requests per minute per caller; 0 turns limiting off.
    pub requests_per_minute: u32,
    /// Requests a caller may make at once before the rate applies.
    pub burst: u32,
}

impl Default for RateLimitSettings {
    fn default() -> Self {
        Self {
            requests_per_minute: 600,
            burst: 120,
        }
    }
}

/// Buckets kept before idle ones are dropped.
const MAX_BUCKETS: usize = 100_000;

pub struct RateLimiter {
    settings: RateLimitSettings,
    buckets: Mutex<HashMap<[u8; 16], (f64, Instant)>>,
}

impl RateLimiter {
    pub fn new(settings: RateLimitSettings) -> Self {
        Self {
            settings,
            buckets: Mutex::default(),
        }
    }

    /// Take one token for `key`; on refusal, the seconds until one is free.
    pub fn check(&self, key: &str, now: Instant) -> Result<(), u64> {
        let s = &self.settings;
        if s.requests_per_minute == 0 {
            return Ok(());
        }
        let rate = f64::from(s.requests_per_minute) / 60.0;
        let cap = f64::from(s.burst.max(1));
        let id: [u8; 16] = Sha256::digest(key.as_bytes())[..16]
            .try_into()
            .unwrap_or([0; 16]);
        let mut b = self.buckets.lock().unwrap_or_else(|p| p.into_inner());
        if b.len() >= MAX_BUCKETS && !b.contains_key(&id) {
            // Drop buckets that have refilled: they hold no state worth keeping.
            b.retain(|_, (tokens, at)| {
                *tokens + now.saturating_duration_since(*at).as_secs_f64() * rate < cap
            });
        }
        let (tokens, at) = b.entry(id).or_insert((cap, now));
        *tokens = (*tokens + now.saturating_duration_since(*at).as_secs_f64() * rate).min(cap);
        *at = now;
        if *tokens >= 1.0 {
            *tokens -= 1.0;
            Ok(())
        } else {
            Err(((1.0 - *tokens) / rate).ceil().max(1.0) as u64)
        }
    }
}

/// The caller a request counts against.
fn caller(req: &Request) -> String {
    if let Some(auth) = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        return format!("token:{auth}");
    }
    // Behind the web proxy and the ingress: the first address they recorded.
    let forwarded = req
        .headers()
        .get("x-forwarded-for")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(',').next())
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let peer = req
        .extensions()
        .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
        .map(|c| c.0.ip().to_string());
    format!(
        "addr:{}",
        forwarded.map(String::from).or(peer).unwrap_or_default()
    )
}

pub async fn limit(
    State(limiter): State<std::sync::Arc<RateLimiter>>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path();
    if matches!(path, "/healthz" | "/readyz" | "/metrics") {
        return next.run(req).await;
    }
    match limiter.check(&caller(&req), Instant::now()) {
        Ok(()) => next.run(req).await,
        Err(retry) => {
            let body = axum::Json(serde_json::json!({
                "error": { "code": "rate_limited", "message": "Too many requests. Wait a moment and try again." }
            }));
            let mut res = (StatusCode::TOO_MANY_REQUESTS, body).into_response();
            if let Ok(v) = HeaderValue::from_str(&retry.to_string()) {
                res.headers_mut().insert(header::RETRY_AFTER, v);
            }
            res
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn burst_then_rate_then_refill_per_caller() {
        let l = RateLimiter::new(RateLimitSettings {
            requests_per_minute: 60,
            burst: 3,
        });
        let t0 = Instant::now();
        for _ in 0..3 {
            assert!(l.check("a", t0).is_ok());
        }
        assert_eq!(l.check("a", t0), Err(1));
        // Another caller has its own bucket.
        assert!(l.check("b", t0).is_ok());
        // One per second refills.
        assert!(l.check("a", t0 + Duration::from_millis(1000)).is_ok());
        assert!(l.check("a", t0 + Duration::from_millis(1000)).is_err());
        // Never more than the burst after a long pause.
        let later = t0 + Duration::from_secs(3600);
        for _ in 0..3 {
            assert!(l.check("a", later).is_ok());
        }
        assert!(l.check("a", later).is_err());
    }

    #[test]
    fn zero_turns_it_off() {
        let l = RateLimiter::new(RateLimitSettings {
            requests_per_minute: 0,
            burst: 0,
        });
        let t = Instant::now();
        assert!((0..10_000).all(|_| l.check("a", t).is_ok()));
    }
}
