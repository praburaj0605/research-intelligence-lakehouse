//! C2: a person can download their own data and only their own.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use serde_json::json;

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
async fn export_describes_the_caller_and_nobody_else() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let (ann, ben) = (token("ann"), token("ben"));
    let (_, c) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&ann),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let tid = c["id"].as_str().unwrap().to_string();
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&ann),
        Some(json!({"email": "ben@example.org", "role": "researcher"})),
    )
    .await;
    call(&s, "GET", "/v1/me", Some(&ben), None).await;
    let (st, a) = call(&s, "GET", "/v1/me/export", Some(&ann), None).await;
    assert_eq!(st, StatusCode::OK, "{a}");
    assert_eq!(a["profile"]["subject"], "ann");
    assert_eq!(a["profile"]["email"], "ann@example.org");
    let orgs = a["organisations"].as_array().unwrap();
    let lab = orgs
        .iter()
        .find(|o| o["name"] == "Lab")
        .expect("Lab listed");
    assert_eq!(lab["role"], "tenant_admin");
    assert_eq!(lab["is_owner"], true);
    // Her own actions are in the activity list.
    assert!(
        a["activity"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["tenant_id"] == json!(tid)),
        "{a}"
    );

    // Ben sees his own membership and none of Ann's identity.
    let (_, b) = call(&s, "GET", "/v1/me/export", Some(&ben), None).await;
    assert_eq!(b["profile"]["subject"], "ben");
    let lab_b = b["organisations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == "Lab")
        .unwrap();
    assert_eq!(lab_b["role"], "researcher");
    assert_eq!(lab_b["is_owner"], false);
    assert!(
        !b.to_string().contains("ann@example.org"),
        "Ben's export mentions Ann: {b}"
    );
    let acts = |v: &serde_json::Value| -> Vec<String> {
        v["activity"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["action"].as_str().unwrap().to_string())
            .collect()
    };
    let (aa, ba) = (acts(&a), acts(&b));
    assert!(
        aa.contains(&"tenant.create".to_string()) && aa.contains(&"invitation.create".to_string()),
        "{aa:?}"
    );
    assert!(ba.contains(&"membership.accept".to_string()), "{ba:?}");
    assert!(
        !ba.contains(&"tenant.create".to_string())
            && !ba.contains(&"invitation.create".to_string()),
        "Ben sees Ann's actions: {ba:?}"
    );
    assert!(
        !aa.contains(&"membership.accept".to_string()),
        "Ann sees Ben's actions: {aa:?}"
    );

    // Signed-out callers get nothing.
    let (st, _) = call(&s, "GET", "/v1/me/export", None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}
