//! AM-5.3 (TD-079): guests always have an end date, hold a limited role and
//! see only the projects they were added to.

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
async fn guests_expire_and_see_only_their_projects() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let alice = token("gu-alice");
    let (_, org) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&alice),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let tid = org["id"].as_str().unwrap().to_string();
    let members = format!("/v1/tenants/{tid}/members");
    let soon = (chrono::Utc::now() + chrono::Duration::days(10)).to_rfc3339();
    let far = (chrono::Utc::now() + chrono::Duration::days(200)).to_rfc3339();

    // The rules of an invitation.
    for (body, why) in [
        (
            json!({"email": "g@x.org", "role": "collaborator", "guest": true}),
            "no end date",
        ),
        (
            json!({"email": "g@x.org", "role": "collaborator", "guest": true, "valid_until": far}),
            "too long",
        ),
        (
            json!({"email": "g@x.org", "role": "researcher", "guest": true, "valid_until": soon}),
            "role too strong",
        ),
    ] {
        let (st, _) = call(&s, "POST", &members, Some(&alice), Some(body)).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{why}");
    }
    let (st, _) = call(&s, "POST", &members, Some(&alice),
        Some(json!({"email": "gu-gus@example.org", "role": "collaborator", "guest": true, "valid_until": soon}))).await;
    assert_eq!(st, StatusCode::ACCEPTED);

    // An organisation-wide project and a restricted one the guest is added to.
    let (_, w) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&alice),
        Some(json!({"name": "W"})),
    )
    .await;
    let wid = w["id"].as_str().unwrap();
    let mk = |title: &'static str| {
        let (s, alice, tid, wid) = (s.clone(), alice.clone(), tid.clone(), wid.to_string());
        async move {
            let (_, p) = call(
                &s,
                "POST",
                &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
                Some(&alice),
                Some(json!({"title": title})),
            )
            .await;
            p["id"].as_str().unwrap().to_string()
        }
    };
    let open = mk("Open").await;
    let shared = mk("Shared").await;
    call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/projects/{shared}/visibility"),
        Some(&alice),
        Some(json!({"visibility": "members"})),
    )
    .await;

    let gus = token("gu-gus");
    let me: Value = call(&s, "GET", "/v1/me", Some(&gus), None).await.1;
    let gus_id = me["user_id"].as_str().unwrap().to_string();
    let m = call(&s, "GET", &members, Some(&alice), None).await.1;
    let row = m["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["user_id"] == gus_id)
        .unwrap()
        .clone();
    assert_eq!(row["is_guest"], true);
    assert!(row["valid_until"].is_string());

    let get = |p: &str| {
        let (s, gus, tid, p) = (s.clone(), gus.clone(), tid.clone(), p.to_string());
        async move {
            call(
                &s,
                "GET",
                &format!("/v1/tenants/{tid}/projects/{p}"),
                Some(&gus),
                None,
            )
            .await
            .0
        }
    };
    assert_eq!(
        get(&open).await,
        StatusCode::NOT_FOUND,
        "a guest never sees organisation-wide projects"
    );
    assert_eq!(get(&shared).await, StatusCode::NOT_FOUND);
    let (st, _) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/projects/{shared}/members"),
        Some(&alice),
        Some(json!({"email": "gu-gus@example.org", "role": "researcher"})),
    )
    .await;
    assert!(st.is_success(), "{st}");
    assert_eq!(get(&shared).await, StatusCode::OK, "added explicitly");
    assert_eq!(get(&open).await, StatusCode::NOT_FOUND);
    let list = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        Some(&gus),
        None,
    )
    .await
    .1;
    assert_eq!(list.as_array().map(Vec::len), Some(1), "{list}");
}
