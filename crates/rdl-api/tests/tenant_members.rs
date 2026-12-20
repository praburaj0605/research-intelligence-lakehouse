//! TD-050: organisation members — admins list, change roles, remove and withdraw
//! invitations; an organisation never loses its last admin; emails stay out of the audit log.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use serde_json::{Value, json};

fn token(sub: &str) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600,
                    "email": format!("{sub}@example.org") });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

fn user_id(me: &Value) -> String {
    me["user_id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn admins_manage_members_and_the_last_admin_stays() {
    let s = common::state_with(dev_auth()).await;
    let (bea, rob, oz, eve) = (token("bea"), token("rob"), token("oz"), token("eve"));
    let (_, t) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&bea),
        Some(json!({"name": "Demo University"})),
    )
    .await;
    let tid = t["id"].as_str().unwrap().to_string();
    let members = format!("/v1/tenants/{tid}/members");
    let (_, bea_me) = call(&s, "GET", "/v1/me", Some(&bea), None).await;
    call(&s, "GET", "/v1/me", Some(&eve), None).await;
    for (email, role) in [
        ("rob@example.org", "researcher"),
        ("oz@example.org", "read_only"),
    ] {
        let (st, _) = call(
            &s,
            "POST",
            &members,
            Some(&bea),
            Some(json!({"email": email, "role": role})),
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED);
    }
    let (_, rob_me) = call(&s, "GET", "/v1/me", Some(&rob), None).await; // accepts the invitation
    let (bea_id, rob_id) = (user_id(&bea_me), user_id(&rob_me));

    // Only admins see the list; outsiders cannot tell the organisation exists.
    assert_eq!(
        call(&s, "GET", &members, Some(&rob), None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&s, "GET", &members, Some(&eve), None).await.0,
        StatusCode::NOT_FOUND
    );
    let (st, v) = call(&s, "GET", &members, Some(&bea), None).await;
    assert_eq!(st, StatusCode::OK);
    let got: Vec<(String, String, String)> = v["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["email"].as_str().unwrap().into(),
                m["role"].as_str().unwrap().into(),
                m["source"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            (
                "bea@example.org".into(),
                "tenant_admin".into(),
                "manual".into()
            ),
            (
                "rob@example.org".into(),
                "researcher".into(),
                "invitation".into()
            ),
        ]
    );
    assert_eq!(v["invitations"].as_array().unwrap().len(), 1);
    assert_eq!(v["invitations"][0]["email"], "oz@example.org");

    // Role changes: validated, admin-only, and never platform_admin.
    let rob_url = format!("{members}/{rob_id}");
    let bea_url = format!("{members}/{bea_id}");
    let (st, v) = call(
        &s,
        "PUT",
        &rob_url,
        Some(&bea),
        Some(json!({"role": "data_steward"})),
    )
    .await;
    assert_eq!(
        (st, v["role"].as_str()),
        (StatusCode::OK, Some("data_steward"))
    );
    for bad in ["platform_admin", "owner", ""] {
        assert_eq!(
            call(&s, "PUT", &rob_url, Some(&bea), Some(json!({"role": bad})))
                .await
                .0,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{bad}"
        );
    }
    assert_eq!(
        call(
            &s,
            "PUT",
            &bea_url,
            Some(&rob),
            Some(json!({"role": "read_only"}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let stranger = format!("{members}/{}", uuid::Uuid::now_v7());
    assert_eq!(
        call(
            &s,
            "PUT",
            &stranger,
            Some(&bea),
            Some(json!({"role": "researcher"}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&s, "DELETE", &stranger, Some(&bea), None).await.0,
        StatusCode::NOT_FOUND
    );

    // The last admin can be neither demoted nor removed.
    assert_eq!(
        call(
            &s,
            "PUT",
            &bea_url,
            Some(&bea),
            Some(json!({"role": "researcher"}))
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(&s, "DELETE", &bea_url, Some(&bea), None).await.0,
        StatusCode::CONFLICT
    );
    // With a second admin, the first may step down; then the new admin is the last one.
    assert_eq!(
        call(
            &s,
            "PUT",
            &rob_url,
            Some(&bea),
            Some(json!({"role": "tenant_admin"}))
        )
        .await
        .0,
        StatusCode::OK
    );
    // The creator is an owner (AM-2): hand ownership over before stepping down.
    assert_eq!(
        call(
            &s,
            "PUT",
            &format!("{rob_url}/owner"),
            Some(&bea),
            Some(json!({"owner": true}))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &s,
            "PUT",
            &bea_url,
            Some(&bea),
            Some(json!({"role": "researcher"}))
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(
            &s,
            "PUT",
            &format!("{bea_url}/owner"),
            Some(&bea),
            Some(json!({"owner": false}))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        call(
            &s,
            "PUT",
            &bea_url,
            Some(&bea),
            Some(json!({"role": "researcher"}))
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        call(&s, "DELETE", &rob_url, Some(&rob), None).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(&s, "DELETE", &bea_url, Some(&rob), None).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/workspaces"),
            Some(&bea),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    // A withdrawn invitation cannot be accepted.
    let revoke = format!("/v1/tenants/{tid}/invitations/revoke");
    assert_eq!(
        call(
            &s,
            "POST",
            &revoke,
            Some(&rob),
            Some(json!({"email": " OZ@example.org "}))
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &s,
            "POST",
            &revoke,
            Some(&rob),
            Some(json!({"email": "oz@example.org"}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (_, v) = call(&s, "GET", &members, Some(&rob), None).await;
    assert_eq!(v["invitations"], json!([]));
    let (_, oz_tenants) = call(&s, "GET", "/v1/tenants", Some(&oz), None).await;
    assert!(!oz_tenants.to_string().contains(&tid), "{oz_tenants}");

    // Every change is audited, without any email address.
    let (_, log) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&rob),
        None,
    )
    .await;
    let log = log.to_string();
    for action in [
        "membership.update",
        "membership.remove",
        "invitation.revoke",
    ] {
        assert!(log.contains(action), "{action} missing");
    }
    assert!(
        !log.contains("@example.org"),
        "an email reached the audit log: {log}"
    );
}
