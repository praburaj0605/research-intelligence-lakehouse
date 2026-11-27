//! HTTP-level tests: authentication, authorization and tenant isolation (US-2.1–2.5, US-3.1).

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{SECRET, call, dev_auth, now, state_with};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use serde_json::json;

async fn state() -> AppState {
    state_with(dev_auth()).await
}

fn token_with(sub: &str, iss: &str, aud: &str, secret: &str, exp_offset: i64) -> String {
    let c = json!({ "sub": sub, "iss": iss, "aud": aud, "exp": now() + exp_offset, "email": format!("{sub}@example.org") });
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
    assert_eq!(st, StatusCode::ACCEPTED);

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
            ("membership.accept", "success"),
            ("invitation.create", "success"),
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
    assert_eq!(p2["events"].as_array().unwrap().len(), 3);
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

#[tokio::test]
async fn job_status_and_cancellation_follow_ownership_and_roles() {
    let s = state().await;
    let (ta, tid, _, _) = setup(&s, "alice").await;
    let (_, idb, _, _) = setup(&s, "bob").await;
    let tr = token("rita");
    call(&s, "GET", "/v1/me", Some(&tr), None).await;
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&ta),
        Some(json!({"email":"rita@example.org","role":"researcher"})),
    )
    .await;
    call(&s, "GET", "/v1/me", Some(&tr), None).await; // accepts the invitation

    // Rita (researcher) enqueues a job; Alice (tenant admin) enqueues another.
    let tenant = rdl_core::TenantId(uuid::Uuid::parse_str(&tid).unwrap());
    let rita = s.db.upsert_user("rita", None, None).await.unwrap();
    let alice = s.db.upsert_user("alice", None, None).await.unwrap();
    let rs =
        s.db.resolve_scope(rdl_core::UserId(rita.id), tenant)
            .await
            .unwrap()
            .unwrap();
    let als =
        s.db.resolve_scope(rdl_core::UserId(alice.id), tenant)
            .await
            .unwrap()
            .unwrap();
    let nj = |k: &str| rdl_db::NewJob {
        kind: "ingest.file".into(),
        idempotency_key: k.into(),
        project_id: None,
        payload: json!({}),
        max_attempts: 3,
    };
    let (rj, _) = s.db.enqueue_job(&rs, nj("r1")).await.unwrap();
    let (aj, _) = s.db.enqueue_job(&als, nj("a1")).await.unwrap();

    let (st, job) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/jobs/{}", rj.id),
        Some(&tr),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(job["status"], "queued");
    assert!(
        job.get("payload").is_none() && job.get("lease_owner").is_none(),
        "internals not exposed: {job}"
    );
    let (_, list) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/jobs"),
        Some(&tr),
        None,
    )
    .await;
    assert_eq!(list.as_array().unwrap().len(), 2);

    // Researcher cannot cancel someone else's job, but can cancel their own.
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/jobs/{}/cancel", aj.id),
            Some(&tr),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (st, c) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/jobs/{}/cancel", rj.id),
        Some(&tr),
        None,
    )
    .await;
    assert_eq!(
        (st, c["status"].as_str()),
        (StatusCode::OK, Some("cancelled"))
    );
    // Admin can cancel anyone's.
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/jobs/{}/cancel", aj.id),
            Some(&ta),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    // Cross-tenant: 404.
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{idb}/jobs/{}", rj.id),
            Some(&ta),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/jobs/{}", uuid::Uuid::now_v7()),
            Some(&ta),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn user_row_is_not_rewritten_on_every_request() {
    let s = state().await;
    let tok = token("alice");
    for _ in 0..10 {
        assert_eq!(
            call(&s, "GET", "/v1/tenants", Some(&tok), None).await.0,
            StatusCode::OK
        );
    }
    assert_eq!(s.users.misses(), 1, "one upsert for ten requests");
    // A changed email in the token refreshes the row.
    let tok2 = token_with("alice", "rdl-test", "rdl-api", SECRET, 3600);
    call(&s, "GET", "/v1/tenants", Some(&tok2), None).await;
    assert_eq!(s.users.misses(), 1, "same claims, still cached");
    let changed = {
        let c = json!({ "sub": "alice", "iss": "rdl-test", "aud": "rdl-api", "exp": now() + 600, "email": "alice@new.example" });
        encode(
            &Header::default(),
            &c,
            &EncodingKey::from_secret(SECRET.as_bytes()).unwrap(),
        )
        .unwrap()
    };
    call(&s, "GET", "/v1/tenants", Some(&changed), None).await;
    assert_eq!(s.users.misses(), 2);
    let email: Option<String> =
        sqlx::query_scalar("SELECT email FROM users WHERE subject = 'alice'")
            .fetch_one(s.db.pool())
            .await
            .unwrap();
    assert_eq!(email.as_deref(), Some("alice@new.example"));
}

#[tokio::test]
async fn inviting_does_not_reveal_whether_an_email_has_an_account() {
    let s = state().await;
    let (ta, tid, _, pid) = setup(&s, "alice").await;
    let known = token("known");
    call(&s, "GET", "/v1/me", Some(&known), None).await;
    let r1 = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&ta),
        Some(json!({"email":"known@example.org","role":"researcher"})),
    )
    .await;
    let r2 = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&ta),
        Some(json!({"email":"newcomer@example.org","role":"researcher"})),
    )
    .await;
    assert_eq!(r1, r2, "identical response for existing and unknown emails");
    assert_eq!(r1.0, StatusCode::ACCEPTED);
    // Inviting an existing member again is also indistinguishable.
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(&ta),
            Some(json!({"email":"alice@example.org","role":"read_only"}))
        )
        .await,
        r1
    );
    // The audit log shows the same event type for both and no email addresses.
    let (_, audit) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&ta),
        None,
    )
    .await;
    let text = audit.to_string();
    assert!(
        !text.contains("@example.org"),
        "emails must not be in the audit log"
    );
    let invites = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "invitation.create")
        .count();
    assert_eq!(invites, 3);
    // The newcomer signs up later and gets access on first sign-in.
    let newcomer = token("newcomer");
    let (_, me) = call(&s, "GET", "/v1/me", Some(&newcomer), None).await;
    assert!(
        me["tenants"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["id"] == tid.as_str() && t["role"] == "researcher"),
        "{me}"
    );
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/projects/{pid}"),
            Some(&newcomer),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    // Bad input is still rejected.
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(&ta),
            Some(json!({"email":"not-an-email","role":"researcher"}))
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn cross_tenant_probes_reach_the_platform_security_log() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let (ta, _, _, _) = setup(&s, "alice").await;
    let (_, idb, _, pb) = setup(&s, "bob").await;
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{idb}/projects/{pb}"),
            Some(&ta),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let rows: Vec<(String, Option<uuid::Uuid>, String)> =
        sqlx::query_as("SELECT kind, target_tenant_id, action FROM security_events")
            .fetch_all(t.security.pool())
            .await
            .unwrap();
    assert_eq!(
        rows,
        vec![(
            "tenant.probe".to_string(),
            Some(uuid::Uuid::parse_str(&idb).unwrap()),
            "project.read".to_string()
        )]
    );
    assert!(
        sqlx::query("SELECT 1 FROM security_events")
            .fetch_one(s.db.pool())
            .await
            .is_err(),
        "the API cannot read it"
    );
}

/// KI-033: requests beyond the burst are refused with 429 and Retry-After,
/// per caller; health checks are never limited.
#[tokio::test]
async fn requests_are_rate_limited_per_caller() {
    let base = common::state_with(common::dev_auth()).await;
    let mut settings = (*base.settings).clone();
    settings.rate_limit = rdl_api::ratelimit::RateLimitSettings {
        requests_per_minute: 6,
        burst: 3,
    };
    let s = rdl_api::AppState::new(base.db.clone(), settings).unwrap();
    let app = rdl_api::app(s);
    let get = |path: &str, auth: Option<&str>| {
        let mut b = axum::http::Request::builder().uri(path);
        if let Some(a) = auth {
            b = b.header("authorization", a);
        }
        b.body(axum::body::Body::empty()).unwrap()
    };
    use tower::ServiceExt;
    for _ in 0..3 {
        let r = app
            .clone()
            .oneshot(get("/v1/me", Some("Bearer one")))
            .await
            .unwrap();
        assert_eq!(r.status(), axum::http::StatusCode::UNAUTHORIZED);
    }
    let r = app
        .clone()
        .oneshot(get("/v1/me", Some("Bearer one")))
        .await
        .unwrap();
    assert_eq!(r.status(), axum::http::StatusCode::TOO_MANY_REQUESTS);
    let retry: u64 = r.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=10).contains(&retry), "{retry}");
    // Another caller is not affected; health checks never are.
    let r = app
        .clone()
        .oneshot(get("/v1/me", Some("Bearer two")))
        .await
        .unwrap();
    assert_eq!(r.status(), axum::http::StatusCode::UNAUTHORIZED);
    for _ in 0..10 {
        let r = app
            .clone()
            .oneshot(get("/healthz", Some("Bearer one")))
            .await
            .unwrap();
        assert_eq!(r.status(), axum::http::StatusCode::OK);
    }
}
