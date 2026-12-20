//! S4: sensitive organisation changes need a recent sign-in. With
//! `auth.step_up_max_age_secs` set, a token whose `auth_time` is missing, old or in the
//! future is refused with `step_up_required`; a fresh one works; ordinary routes are untouched.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use serde_json::{Value, json};

fn token(sub: &str, auth_time: Option<i64>) -> String {
    let mut c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600,
                    "email": format!("{sub}@example.org"), "email_verified": true });
    if let Some(t) = auth_time {
        c["auth_time"] = json!(t);
    }
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

/// Every sensitive route, tried with this token. Returns the status of each.
async fn sensitive(s: &rdl_api::AppState, tid: &str, other: &str, tok: &str) -> Vec<StatusCode> {
    let sso = json!({"enabled": false, "group_claim": "groups", "group_roles": [],
                     "email_domains": [], "domain_role": null});
    let mut out = Vec::new();
    for (m, p, b) in [
        ("PUT", format!("/v1/tenants/{tid}/sso"), Some(sso)),
        (
            "POST",
            format!("/v1/tenants/{tid}/scim/tokens"),
            Some(json!({"name": "idp"})),
        ),
        (
            "PUT",
            format!("/v1/tenants/{tid}/members/{other}/owner"),
            Some(json!({"owner": true})),
        ),
        (
            "POST",
            format!("/v1/tenants/{tid}/owner-requests/{other}/confirm"),
            None,
        ),
        ("POST", format!("/v1/tenants/{tid}/deletion-request"), None),
    ] {
        out.push(call(s, m, &p, Some(tok), b).await.0);
    }
    out
}

#[tokio::test]
async fn sensitive_changes_need_a_recent_sign_in() {
    let mut a = dev_auth();
    a.step_up_max_age_secs = 300;
    let (s, _t) = common::state_and_db(a).await;
    let now = common::now();
    let bea = token("bea", Some(now));
    let (_, c) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&bea),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let tid = c["id"].as_str().unwrap().to_string();
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&bea),
        Some(json!({"email": "amy@example.org", "role": "tenant_admin"})),
    )
    .await;
    let (_, amy_me) = call(&s, "GET", "/v1/me", Some(&token("amy", Some(now))), None).await;
    let amy_id = amy_me["user_id"].as_str().unwrap().to_string();

    // Stale, missing and future-dated sign-ins are all refused, on every sensitive route.
    for (label, t) in [
        ("old", token("bea", Some(now - 3600))),
        ("missing", token("bea", None)),
        ("future", token("bea", Some(now + 3600))),
    ] {
        for (i, st) in sensitive(&s, &tid, &amy_id, &t)
            .await
            .into_iter()
            .enumerate()
        {
            assert_eq!(st, StatusCode::FORBIDDEN, "{label} sign-in, route {i}");
        }
        let (_, e) = call(&s, "PUT", &format!("/v1/tenants/{tid}/sso"), Some(&t),
            Some(json!({"enabled": false, "group_claim": "groups", "group_roles": [], "email_domains": [], "domain_role": null}))).await;
        assert_eq!(e["error"]["code"], "step_up_required", "{label}: {e}");
    }
    // Ordinary reads and writes with the stale token still work.
    let stale = token("bea", Some(now - 3600));
    let (st, _) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/members"),
        Some(&stale),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // A fresh sign-in passes the step-up check on every route (the answer is then up to the route).
    for (i, st) in sensitive(&s, &tid, &amy_id, &bea)
        .await
        .into_iter()
        .enumerate()
    {
        assert_ne!(st, StatusCode::FORBIDDEN, "fresh sign-in, route {i}");
    }
}

#[tokio::test]
async fn step_up_is_off_by_default() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let bea = token("bea", None);
    let (_, c) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&bea),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let tid = c["id"].as_str().unwrap();
    let (st, e): (StatusCode, Value) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/scim/tokens"),
        Some(&bea),
        Some(json!({"name": "idp"})),
    )
    .await;
    assert!(st.is_success(), "{e}");
}
