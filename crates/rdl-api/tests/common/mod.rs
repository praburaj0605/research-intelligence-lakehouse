#![allow(dead_code, clippy::unwrap_used)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use rdl_api::config::{AuthMode, AuthSettings, Environment, Settings};
use rdl_api::{AppState, app};
use serde_json::Value;
use tower::ServiceExt;

pub const SECRET: &str = "test-secret-test-secret-test-secret-0123";

pub fn settings(auth: AuthSettings) -> Settings {
    Settings {
        env: Environment::Test,
        bind_addr: "127.0.0.1:0".into(),
        database_url: String::new(),
        migrate_database_url: None,
        db_max_connections: 5,
        run_migrations: false,
        auth,
        storage: rdl_api::config::StorageSettings::memory(),
        scanner: rdl_api::config::ScannerSettings {
            mode: rdl_api::config::ScannerMode::Disabled,
            clamd_addr: None,
            timeout_secs: 5,
        },
        log_json: false,
        otel_enabled: false,
        request_timeout_secs: 10,
        max_body_bytes: 64 * 1024,
    }
}

pub fn dev_auth() -> AuthSettings {
    AuthSettings {
        mode: AuthMode::DevHs256,
        issuer: "rdl-test".into(),
        audience: "rdl-api".into(),
        hs256_secret: Some(SECRET.into()),
        jwks_url: None,
        algorithms: vec![],
        require_mfa: false,
        leeway_secs: 0,
        jwks_ttl_secs: 600,
        jwks_min_refresh_secs: 30,
    }
}

pub async fn state_with(auth: AuthSettings) -> AppState {
    let t = rdl_db::testing::test_db().await;
    AppState::new(t.db, settings(auth)).unwrap()
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

pub async fn call(
    s: &AppState,
    method: &str,
    uri: &str,
    tok: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = tok {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    let req = match body {
        Some(v) => b
            .header("content-type", "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let res = app(s.clone()).oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}
