//! AM-5.1 (TD-081): support break-glass is off by default, needs an owner's
//! approval for each request, and gives time-boxed read-only access only.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use serde_json::{Value, json};

fn token(sub: &str) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600,
                    "email": format!("{sub}@example.org"), "email_verified": true });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn support_access_needs_the_switch_an_owner_and_is_read_only() {
    let t = rdl_db::testing::test_db().await;
    let mut cfg = common::settings(dev_auth());
    cfg.platform.bootstrap_owner_emails = vec!["sa-root@example.org".into()];
    cfg.platform.org_creation = Some(rdl_api::config::OrgCreation::Closed);
    let pool = t.admin.pool().clone();
    Box::leak(Box::new(t.admin.clone()));
    let s = rdl_api::AppState::new(t.db.clone(), cfg).unwrap();
    let (root, dean, bob, sam) = (
        token("sa-root"),
        token("sa-dean"),
        token("sa-bob"),
        token("sa-sam"),
    );
    for tk in [&root, &dean, &bob, &sam] {
        call(&s, "GET", "/v1/me", Some(tk), None).await;
    }
    call(&s, "POST", "/v1/platform/bootstrap", Some(&root), None).await;
    let (st, _) = call(
        &s,
        "PUT",
        "/v1/platform/members",
        Some(&root),
        Some(json!({"email": "sa-sam@example.org", "role": "support"})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (_, c) = call(
        &s,
        "POST",
        "/v1/platform/tenants",
        Some(&root),
        Some(json!({"name": "Lab", "owner_email": "sa-dean@example.org"})),
    )
    .await;
    let tid = c["id"].as_str().unwrap().to_string();
    let sw = format!("/v1/tenants/{tid}/support-access");
    let reqs = format!("/v1/tenants/{tid}/support-requests");
    let ask = json!({"tenant_id": tid, "reason": "Investigating a failed job", "minutes": 30});

    // Off by default: staff cannot even ask.
    let (_, v) = call(&s, "GET", &sw, Some(&dean), None).await;
    assert_eq!(v["enabled"], false);
    let (st, _) = call(
        &s,
        "POST",
        "/v1/platform/support-requests",
        Some(&sam),
        Some(ask.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    // Only an owner flips the switch (bob is an admin, not an owner).
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&dean),
        Some(json!({"email": "sa-bob@example.org", "role": "tenant_admin"})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    call(&s, "GET", "/v1/me", Some(&bob), None).await;
    let (st, _) = call(&s, "PUT", &sw, Some(&bob), Some(json!({"enabled": true}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(&s, "PUT", &sw, Some(&dean), Some(json!({"enabled": true}))).await;
    assert_eq!(st, StatusCode::OK);

    // Ordinary users cannot ask; support staff can, with a real reason.
    let (st, _) = call(
        &s,
        "POST",
        "/v1/platform/support-requests",
        Some(&bob),
        Some(ask.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(
        &s,
        "POST",
        "/v1/platform/support-requests",
        Some(&sam),
        Some(json!({"tenant_id": tid, "reason": "short", "minutes": 30})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let (st, r) = call(
        &s,
        "POST",
        "/v1/platform/support-requests",
        Some(&sam),
        Some(ask.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let rid = r["id"].as_str().unwrap().to_string();
    let (st, _) = call(
        &s,
        "POST",
        "/v1/platform/support-requests",
        Some(&sam),
        Some(ask.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "one open request each");

    // Pending is not access.
    let ws = format!("/v1/tenants/{tid}/workspaces");
    let (st, _) = call(&s, "GET", &ws, Some(&sam), None).await;
    assert_ne!(st, StatusCode::OK);
    // Admins cannot approve; owners can.
    let approve = format!("{reqs}/{rid}/approve");
    let (st, _) = call(&s, "POST", &approve, Some(&bob), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(&s, "POST", &approve, Some(&dean), None).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, _) = call(&s, "POST", &approve, Some(&dean), None).await;
    assert_eq!(st, StatusCode::CONFLICT, "decided once");

    // Approved: read-only, never more.
    let (st, _) = call(&s, "GET", &ws, Some(&sam), None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = call(&s, "POST", &ws, Some(&sam), Some(json!({"name": "X"}))).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&sam),
        Some(json!({"email": "sa-x@example.org", "role": "read_only"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // The window is exactly what was asked for (30 minutes), not longer.
    let mins: f64 = sqlx::query_scalar("SELECT extract(epoch FROM valid_until - now())::float8 / 60 FROM memberships WHERE source = 'support'")
        .fetch_one(&pool).await.unwrap();
    assert!((28.0..=30.1).contains(&mins), "window is {mins} minutes");
    // Visible to owners, with the requester and window.
    let (_, list) = call(&s, "GET", &reqs, Some(&dean), None).await;
    assert_eq!(list[0]["status"], "approved");
    assert_eq!(list[0]["requester_email"], "sa-sam@example.org");

    // Expiry ends access without anyone acting.
    sqlx::query(
        "UPDATE memberships SET valid_until = now() - interval '1 minute' WHERE source = 'support'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let (st, _) = call(&s, "GET", &ws, Some(&sam), None).await;
    assert_ne!(st, StatusCode::OK);

    // Revoke ends an active grant at once; switching off revokes all.
    sqlx::query("UPDATE support_access_requests SET status = 'revoked' WHERE id = $1::uuid")
        .bind(&rid)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM memberships WHERE source = 'support'")
        .execute(&pool)
        .await
        .unwrap();
    let (st, r2) = call(
        &s,
        "POST",
        "/v1/platform/support-requests",
        Some(&sam),
        Some(ask.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let rid2 = r2["id"].as_str().unwrap().to_string();
    let (st, _) = call(
        &s,
        "POST",
        &format!("{reqs}/{rid2}/approve"),
        Some(&dean),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, _) = call(&s, "GET", &ws, Some(&sam), None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = call(
        &s,
        "POST",
        &format!("{reqs}/{rid2}/revoke"),
        Some(&dean),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, _) = call(&s, "GET", &ws, Some(&sam), None).await;
    assert_ne!(st, StatusCode::OK);

    let (st, r3) = call(
        &s,
        "POST",
        "/v1/platform/support-requests",
        Some(&sam),
        Some(ask.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let rid3 = r3["id"].as_str().unwrap().to_string();
    call(
        &s,
        "POST",
        &format!("{reqs}/{rid3}/approve"),
        Some(&dean),
        None,
    )
    .await;
    call(&s, "PUT", &sw, Some(&dean), Some(json!({"enabled": false}))).await;
    let (st, _) = call(&s, "GET", &ws, Some(&sam), None).await;
    assert_ne!(st, StatusCode::OK, "switching off revokes");
    let (st, _) = call(
        &s,
        "POST",
        "/v1/platform/support-requests",
        Some(&sam),
        Some(ask),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Both logs record it.
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_events WHERE action IN ('support.request','support.approve','support.revoke','tenant.support_access')")
        .fetch_one(&pool).await.unwrap();
    assert!(n >= 6, "tenant audit has {n}");
    let p: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM platform_audit_events WHERE action = 'support.request'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(p >= 3);
    let _: Value = json!(null);
}
