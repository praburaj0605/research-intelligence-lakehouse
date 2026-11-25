//! HTTP-level tests: authentication, authorization and tenant isolation (US-2.1–2.5, US-3.1).

#![allow(clippy::unwrap_used)]

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::auth::Claims;
use rdl_api::config::{AuthSettings, Settings};
use rdl_api::{AppState, app};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

const SECRET: &str = "test-secret-test-secret-test-secret-0123";

async fn state() -> AppState {
    let t = rdl_db::testing::test_db().await;
    let settings = Settings {
        bind_addr: "127.0.0.1:0".into(),
        database_url: String::new(),
        migrate_database_url: None,
        db_max_connections: 5,
        run_migrations: false,
        auth: AuthSettings {
            issuer: "rdl-test".into(),
            audience: "rdl-api".into(),
            hs256_secret: SECRET.into(),
        },
        log_json: false,
        request_timeout_secs: 10,
        max_body_bytes: 64 * 1024,
    };
    AppState {
        db: t.db,
        settings: Arc::new(settings),
    }
}

fn token_with(sub: &str, iss: &str, aud: &str, secret: &str, exp_offset: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let c = Claims {
        sub: sub.into(),
        exp: (now + exp_offset) as u64,
        iss: iss.into(),
        aud: aud.into(),
        email: Some(format!("{sub}@example.org")),
        name: None,
    };
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(secret.as_bytes()).unwrap(),
    )
    .unwrap()
}

fn token(sub: &str) -> String {
    token_with(sub, "rdl-test", "rdl-api", SECRET, 3600)
}

async fn call(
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
    let v = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, v)
}

/// Sign in, create an org tenant with a workspace and project; returns ids.
async fn setup(s: &AppState, sub: &str) -> (String, String, String, String) {
    let tok = token(sub);
    let (st, t) = call(
        s,
        "POST",
        "/v1/tenants",
        Some(&tok),
        Some(json!({"name": format!("{sub} lab")})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let tid = t["id"].as_str().unwrap().to_string();
    let (st, w) = call(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&tok),
        Some(json!({"name":"Main"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let wid = w["id"].as_str().unwrap().to_string();
    let (st, p) = call(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        Some(&tok),
        Some(json!({"title":"Attendance and outcomes","domain":"education","questions":["Does attendance predict completion?"],"tags":["pilot"]})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{p}");
    (tok, tid, wid, p["id"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn health_endpoints() {
    let s = state().await;
    assert_eq!(
        call(&s, "GET", "/healthz", None, None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        call(&s, "GET", "/readyz", None, None).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn rejects_missing_bad_expired_and_foreign_tokens() {
    let s = state().await;
    assert_eq!(
        call(&s, "GET", "/v1/me", None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&s, "GET", "/v1/me", Some("garbage"), None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let wrong_secret = token_with(
        "a",
        "rdl-test",
        "rdl-api",
        "another-secret-another-secret-0000",
        3600,
    );
    assert_eq!(
        call(&s, "GET", "/v1/me", Some(&wrong_secret), None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let expired = token_with("a", "rdl-test", "rdl-api", SECRET, -3600);
    assert_eq!(
        call(&s, "GET", "/v1/me", Some(&expired), None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let wrong_iss = token_with("a", "evil", "rdl-api", SECRET, 3600);
    assert_eq!(
        call(&s, "GET", "/v1/me", Some(&wrong_iss), None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let wrong_aud = token_with("a", "rdl-test", "other", SECRET, 3600);
    assert_eq!(
        call(&s, "GET", "/v1/me", Some(&wrong_aud), None).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn first_sign_in_provisions_personal_workspace() {
    let s = state().await;
    let tok = token("erin");
    let (st, me) = call(&s, "GET", "/v1/me", Some(&tok), None).await;
    assert_eq!(st, StatusCode::OK);
    let pt = me["personal_tenant_id"].as_str().unwrap().to_string();
    assert_eq!(me["tenants"].as_array().unwrap().len(), 1);
    // Repeat sign-in does not create a second tenant.
    let (_, me2) = call(&s, "GET", "/v1/me", Some(&tok), None).await;
    assert_eq!(me2["personal_tenant_id"].as_str().unwrap(), pt);
    let (st, ws) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{pt}/workspaces"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ws[0]["name"], "Personal");
}

#[tokio::test]
async fn project_crud_within_own_tenant() {
    let s = state().await;
    let (tok, tid, wid, pid) = setup(&s, "alice").await;
    let (st, p) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(p["domain"], "education");
    assert_eq!(p["questions"][0], "Does attendance predict completion?");
    let (st, list) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);
    let (st, e) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        Some(&tok),
        Some(json!({"title":""})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(e["error"]["code"], "invalid");
}

#[tokio::test]
async fn tenant_a_cannot_reach_tenant_b_through_any_route() {
    let s = state().await;
    let (ta, ida, _wa, _pa) = setup(&s, "alice").await;
    let (_tb, idb, wb, pb) = setup(&s, "bob").await;

    for (m, uri, body) in [
        ("GET", format!("/v1/tenants/{idb}/workspaces"), None),
        (
            "POST",
            format!("/v1/tenants/{idb}/workspaces"),
            Some(json!({"name":"x"})),
        ),
        (
            "GET",
            format!("/v1/tenants/{idb}/workspaces/{wb}/projects"),
            None,
        ),
        (
            "POST",
            format!("/v1/tenants/{idb}/workspaces/{wb}/projects"),
            Some(json!({"title":"x"})),
        ),
        ("GET", format!("/v1/tenants/{idb}/projects/{pb}"), None),
        (
            "POST",
            format!("/v1/tenants/{idb}/members"),
            Some(json!({"email":"alice@example.org","role":"tenant_admin"})),
        ),
        // Mixing own tenant id with foreign resource ids:
        ("GET", format!("/v1/tenants/{ida}/projects/{pb}"), None),
        (
            "GET",
            format!("/v1/tenants/{ida}/workspaces/{wb}/projects"),
            None,
        ),
        (
            "POST",
            format!("/v1/tenants/{ida}/workspaces/{wb}/projects"),
            Some(json!({"title":"x"})),
        ),
    ] {
        let (st, body_out) = call(&s, m, &uri, Some(&ta), body).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{m} {uri} -> {st} {body_out}");
    }
    let (_, mine) = call(&s, "GET", "/v1/tenants", Some(&ta), None).await;
    assert!(
        mine.as_array()
            .unwrap()
            .iter()
            .all(|t| t["id"] != idb.as_str())
    );
}

#[tokio::test]
async fn roles_are_enforced_on_every_operation() {
    let s = state().await;
    let (ta, tid, wid, pid) = setup(&s, "alice").await;
    let tr = token("rita");
    call(&s, "GET", "/v1/me", Some(&tr), None).await; // registers rita's email
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&ta),
        Some(json!({"email":"rita@example.org","role":"read_only"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    // Read-only can read...
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/projects/{pid}"),
            Some(&tr),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    // ...but not write or manage members.
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
            Some(&tr),
            Some(json!({"title":"x"}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/workspaces"),
            Some(&tr),
            Some(json!({"name":"x"}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(&tr),
            Some(json!({"email":"alice@example.org","role":"tenant_admin"}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    // Unknown role names are rejected, not silently mapped.
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(&ta),
            Some(json!({"email":"rita@example.org","role":"god"}))
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn errors_do_not_leak_internals_and_body_limit_applies() {
    let s = state().await;
    let (ta, tid, _, _) = setup(&s, "alice").await;
    let (st, e) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&ta),
        Some(json!({"name":"Main"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let msg = e.to_string().to_lowercase();
    assert!(
        !msg.contains("duplicate key") && !msg.contains("constraint") && !msg.contains("sql"),
        "{msg}"
    );
    let big = "x".repeat(70 * 1024);
    let (st, _) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&ta),
        Some(json!({"name": big})),
    )
    .await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);
    let (st, _) = call(
        &s,
        "GET",
        "/v1/tenants/not-a-uuid/workspaces",
        Some(&ta),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn audit_log_endpoint_records_actions_denials_and_request_ids() {
    let s = state().await;
    let (ta, tid, wid, _pid) = setup(&s, "alice").await;
    let tr = token("rita");
    call(&s, "GET", "/v1/me", Some(&tr), None).await;
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&ta),
        Some(json!({"email":"rita@example.org","role":"read_only"})),
    )
    .await;
    // Denied write by read-only member.
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        Some(&tr),
        Some(json!({"title":"x"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // Read-only may not read the audit log; admin may.
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/audit"),
            Some(&tr),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (st, page) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&ta),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ev = page["events"].as_array().unwrap();
    let actions: Vec<(&str, &str)> = ev
        .iter()
        .map(|e| {
            (
                e["action"].as_str().unwrap(),
                e["outcome"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        actions,
        vec![
            ("audit.read", "denied"),
            ("project.create", "denied"),
            ("membership.add", "success"),
            ("project.create", "success"),
            ("workspace.create", "success"),
            ("tenant.create", "success"),
        ]
    );
    assert!(
        ev.iter()
            .all(|e| e["request_id"].as_str().is_some_and(|r| r.len() == 36)),
        "every API event carries the request id"
    );
    // Cursor pagination over HTTP.
    let (_, p1) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit?limit=4"),
        Some(&ta),
        None,
    )
    .await;
    let cur = p1["next_before"].as_str().unwrap().to_string();
    let enc = cur
        .replace('+', "%2B")
        .replace(':', "%3A")
        .replace(',', "%2C");
    let (st, p2) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit?limit=4&before={enc}"),
        Some(&ta),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{p2}");
    assert_eq!(p2["events"].as_array().unwrap().len(), 2);
    assert!(p2["next_before"].is_null());
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/audit?before=garbage"),
            Some(&ta),
            None
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn audit_log_is_not_reachable_cross_tenant() {
    let s = state().await;
    let (ta, _, _, _) = setup(&s, "alice").await;
    let (_, idb, _, _) = setup(&s, "bob").await;
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{idb}/audit"),
            Some(&ta),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}
