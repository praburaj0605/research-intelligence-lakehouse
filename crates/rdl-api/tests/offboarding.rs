//! AM-5.4 (TD-080): offboarding hands the member's projects to a successor.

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
async fn offboarding_needs_a_successor_for_owned_projects() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let alice = token("of-alice");
    let (_, org) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&alice),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let tid = org["id"].as_str().unwrap().to_string();
    let mut ids = std::collections::HashMap::new();
    let mut toks = std::collections::HashMap::new();
    for who in ["of-bob", "of-carol"] {
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(&alice),
            Some(json!({"email": format!("{who}@example.org"), "role": "researcher"})),
        )
        .await;
        let t = token(who);
        ids.insert(
            who,
            call(&s, "GET", "/v1/me", Some(&t), None).await.1["user_id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
        toks.insert(who, t);
    }
    // Bob owns a restricted project.
    let (_, w) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&alice),
        Some(json!({"name": "W"})),
    )
    .await;
    let (_, p) = call(
        &s,
        "POST",
        &format!(
            "/v1/tenants/{tid}/workspaces/{}/projects",
            w["id"].as_str().unwrap()
        ),
        Some(&alice),
        Some(json!({"title": "Study"})),
    )
    .await;
    let pid = p["id"].as_str().unwrap().to_string();
    call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/projects/{pid}/visibility"),
        Some(&alice),
        Some(json!({"visibility": "members"})),
    )
    .await;
    let (st, v) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/projects/{pid}/members"),
        Some(&alice),
        Some(json!({"email": "of-bob@example.org", "role": "project_owner"})),
    )
    .await;
    assert!(st.is_success(), "{v}");

    // Carol already has a lower role on it; the hand-over must raise her to owner.
    let (st, _) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/projects/{pid}/members"),
        Some(&alice),
        Some(json!({"email": "of-carol@example.org", "role": "researcher"})),
    )
    .await;
    assert!(st.is_success());
    // A guest and a stranger cannot take over.
    let soon = (chrono::Utc::now() + chrono::Duration::days(5)).to_rfc3339();
    call(&s, "POST", &format!("/v1/tenants/{tid}/members"), Some(&alice),
         Some(json!({"email": "of-guest@example.org", "role": "collaborator", "guest": true, "valid_until": soon}))).await;
    let guest = token("of-guest");
    let guest_id = call(&s, "GET", "/v1/me", Some(&guest), None).await.1["user_id"]
        .as_str()
        .unwrap()
        .to_string();
    let url = format!("/v1/tenants/{tid}/members/{}/offboard", ids["of-bob"]);
    for bad in [guest_id, uuid::Uuid::new_v4().to_string()] {
        let (st, _) = call(
            &s,
            "POST",
            &url,
            Some(&alice),
            Some(json!({"transfer_to": bad})),
        )
        .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let (st, v) = call(&s, "POST", &url, Some(&alice), Some(json!({}))).await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "owns a project, no successor: {v}"
    );
    let (st, _) = call(
        &s,
        "POST",
        &url,
        Some(&alice),
        Some(json!({"transfer_to": ids["of-bob"]})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "not to themselves");
    let (st, _) = call(
        &s,
        "POST",
        &url,
        Some(&toks["of-carol"]),
        Some(json!({"transfer_to": ids["of-carol"]})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "admins only");

    let (st, v) = call(
        &s,
        "POST",
        &url,
        Some(&alice),
        Some(json!({"transfer_to": ids["of-carol"]})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["projects_transferred"], 1);
    // Bob is gone; Carol now owns and can manage the project.
    let (st, _) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}"),
        Some(&toks["of-bob"]),
        None,
    )
    .await;
    assert!(
        st == StatusCode::NOT_FOUND || st == StatusCode::FORBIDDEN,
        "{st}"
    );
    let acc = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/members"),
        Some(&toks["of-carol"]),
        None,
    )
    .await
    .1;
    assert_eq!(acc["can_manage"], true, "{acc}");
    let members = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/members"),
        Some(&alice),
        None,
    )
    .await
    .1;
    assert!(
        members["members"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["user_id"] != ids["of-bob"])
    );
}
