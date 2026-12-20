//! AM-5.2 (TD-082): owners review elevated access and guests; nobody decides
//! their own access; removal follows the normal rules; the review closes.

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
async fn access_review_keeps_removes_and_closes() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let (alice, bob, gus, cy) = (
        token("ar-alice"),
        token("ar-bob"),
        token("ar-gus"),
        token("ar-cy"),
    );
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
    for (who, role) in [(&bob, "tenant_admin"), (&cy, "researcher")] {
        let e = format!(
            "{}@example.org",
            if who == &bob { "ar-bob" } else { "ar-cy" }
        );
        let (st, _) = call(
            &s,
            "POST",
            &members,
            Some(&alice),
            Some(json!({"email": e, "role": role})),
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED);
        call(&s, "GET", "/v1/me", Some(who), None).await;
    }
    let (st, _) = call(&s, "POST", &members, Some(&alice),
        Some(json!({"email": "ar-gus@example.org", "role": "collaborator", "guest": true, "valid_until": soon}))).await;
    assert_eq!(st, StatusCode::ACCEPTED);
    call(&s, "GET", "/v1/me", Some(&gus), None).await;

    let rv = format!("/v1/tenants/{tid}/access-reviews");
    // Only owners review (bob is an admin, not an owner).
    let (st, _) = call(&s, "POST", &rv, Some(&bob), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, r) = call(&s, "POST", &rv, Some(&alice), None).await;
    assert_eq!(st, StatusCode::CREATED);
    let items = r["items"].as_array().unwrap();
    let emails: Vec<&str> = items.iter().map(|i| i["email"].as_str().unwrap()).collect();
    assert_eq!(
        emails,
        [
            "ar-alice@example.org",
            "ar-bob@example.org",
            "ar-gus@example.org"
        ],
        "owner, admin and guest; the plain researcher is not reviewed"
    );
    let (st, _) = call(&s, "POST", &rv, Some(&alice), None).await;
    assert_eq!(st, StatusCode::CONFLICT, "one open review");

    let id = r["id"].as_str().unwrap();
    let uid = |e: &str| {
        items.iter().find(|i| i["email"] == e).unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let item = |u: &str| format!("{rv}/{id}/items/{u}");
    // Not on yourself; not an unknown choice; not someone outside the review.
    let (st, _) = call(
        &s,
        "POST",
        &item(&uid("ar-alice@example.org")),
        Some(&alice),
        Some(json!({"decision": "keep"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(
        &s,
        "POST",
        &item(&uid("ar-bob@example.org")),
        Some(&alice),
        Some(json!({"decision": "maybe"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let cy_id = {
        let (_, m) = call(&s, "GET", &members, Some(&alice), None).await;
        m["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["email"] == "ar-cy@example.org")
            .unwrap()["user_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (st, _) = call(
        &s,
        "POST",
        &item(&cy_id),
        Some(&alice),
        Some(json!({"decision": "keep"})),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Keep leaves access; remove takes it away.
    let (st, r) = call(
        &s,
        "POST",
        &item(&uid("ar-bob@example.org")),
        Some(&alice),
        Some(json!({"decision": "keep"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(r["closed_at"].is_null());
    let (st, _) = call(
        &s,
        "POST",
        &item(&uid("ar-bob@example.org")),
        Some(&alice),
        Some(json!({"decision": "remove"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "decided once");
    let (st, _) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&bob),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, r) = call(
        &s,
        "POST",
        &item(&uid("ar-gus@example.org")),
        Some(&alice),
        Some(json!({"decision": "remove"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&gus),
        None,
    )
    .await;
    assert_ne!(st, StatusCode::OK, "removed guest has no access");
    assert!(r["closed_at"].is_null(), "alice's own item is still open");

    // A review whose only open item is the owner's own can't be closed by them:
    // a second owner decides it.
    let (st, _) = call(
        &s,
        "PUT",
        &format!("{members}/{}/owner", uid("ar-bob@example.org")),
        Some(&alice),
        Some(json!({"owner": true})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, r) = call(
        &s,
        "POST",
        &item(&uid("ar-alice@example.org")),
        Some(&bob),
        Some(json!({"decision": "keep"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(!r["closed_at"].is_null(), "closed when all are decided");
    let (_, l) = call(&s, "GET", &rv, Some(&alice), None).await;
    assert_eq!(l["id"], r["id"]);
    // A new review can start once the last one is closed.
    let (st, _) = call(&s, "POST", &rv, Some(&alice), None).await;
    assert_eq!(st, StatusCode::CREATED);
}
