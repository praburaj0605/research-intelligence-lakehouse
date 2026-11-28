//! EN-5.4: SCIM 2.0 provisioning (TD-062), as Entra ID and Okta send it.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{call, dev_auth};
use http_body_util::BodyExt;
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use serde_json::{Value, json};
use tower::ServiceExt;

fn token(sub: &str) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600, "email": format!("{sub}@example.org") });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

/// A SCIM request as an identity provider sends it.
async fn scim(
    s: &AppState,
    method: &str,
    uri: &str,
    tok: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/scim+json");
    if let Some(t) = tok {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    let req = b
        .body(
            body.map(|v| Body::from(v.to_string()))
                .unwrap_or_else(Body::empty),
        )
        .unwrap();
    let res = rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    let status = res.status();
    if status != StatusCode::NO_CONTENT {
        assert_eq!(
            res.headers()["content-type"],
            "application/scim+json",
            "{method} {uri}"
        );
    }
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}

#[tokio::test]
async fn an_identity_provider_provisions_and_deprovisions_people() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let admin = token("scim-admin");
    let (_, org) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&admin),
        Some(json!({"name": "Uni"})),
    )
    .await;
    let oid = org["id"].as_str().unwrap().to_string();
    let tokens = format!("/v1/tenants/{oid}/scim/tokens");

    // Only admins make tokens; the secret is shown once and never listed.
    let reader = token("scim-reader");
    call(&s, "GET", "/v1/me", Some(&reader), None).await;
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{oid}/members"),
        Some(&admin),
        Some(json!({"email": "scim-reader@example.org", "role": "read_only"})),
    )
    .await;
    call(&s, "GET", "/v1/me", Some(&reader), None).await;
    assert_eq!(
        call(
            &s,
            "POST",
            &tokens,
            Some(&reader),
            Some(json!({"name": "x"}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (st, created) = call(
        &s,
        "POST",
        &tokens,
        Some(&admin),
        Some(json!({"name": "Entra ID"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let secret = created["secret"].as_str().unwrap().to_string();
    assert!(secret.starts_with("rdl_scim_") && secret.len() > 40);
    let (_, list) = call(&s, "GET", &tokens, Some(&admin), None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains(&secret));

    // No token, a wrong token, or a normal sign-in token: 401 in SCIM form.
    for bad in [None, Some("rdl_scim_wrong"), Some(admin.as_str())] {
        let (st, e) = scim(&s, "GET", "/scim/v2/Users", bad, None).await;
        assert_eq!(
            (st, e["schemas"][0].as_str()),
            (
                StatusCode::UNAUTHORIZED,
                Some("urn:ietf:params:scim:api:messages:2.0:Error")
            )
        );
    }
    let (st, cfg) = scim(
        &s,
        "GET",
        "/scim/v2/ServiceProviderConfig",
        Some(&secret),
        None,
    )
    .await;
    assert_eq!(
        (st, cfg["patch"]["supported"].as_bool()),
        (StatusCode::OK, Some(true))
    );

    // Create: the person is invited and joins on first sign-in.
    let user = json!({"schemas": ["urn:ietf:params:scim:schemas:core:2.0:User"], "userName": "Nina@Example.org", "externalId": "e-1",
                      "name": {"givenName": "Nina", "familyName": "Ode"}, "active": true});
    let (st, u) = scim(
        &s,
        "POST",
        "/scim/v2/Users",
        Some(&secret),
        Some(user.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{u}");
    assert_eq!(
        (
            u["userName"].as_str(),
            u["displayName"].as_str(),
            u["active"].as_bool()
        ),
        (Some("nina@example.org"), Some("Nina Ode"), Some(true))
    );
    let uid = u["id"].as_str().unwrap().to_string();
    let (st, dup) = scim(&s, "POST", "/scim/v2/Users", Some(&secret), Some(user)).await;
    assert_eq!(
        (st, dup["scimType"].as_str()),
        (StatusCode::CONFLICT, Some("uniqueness"))
    );
    let (_, found) = scim(
        &s,
        "GET",
        "/scim/v2/Users?filter=userName%20eq%20%22nina%40example.org%22",
        Some(&secret),
        None,
    )
    .await;
    assert_eq!(
        (
            found["totalResults"].as_i64(),
            found["Resources"][0]["id"].as_str()
        ),
        (Some(1), Some(uid.as_str()))
    );
    let (_, none) = scim(
        &s,
        "GET",
        "/scim/v2/Users?filter=userName%20eq%20%22nobody%40example.org%22",
        Some(&secret),
        None,
    )
    .await;
    assert_eq!(none["totalResults"], 0);
    assert_eq!(
        scim(
            &s,
            "GET",
            "/scim/v2/Users?filter=emails%20co%20%22x%22",
            Some(&secret),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let nina = token("nina");
    let (_, me) = call(&s, "GET", "/v1/me", Some(&nina), None).await;
    assert!(
        me["tenants"].to_string().contains(&oid),
        "joined by invitation: {me}"
    );
    let members = format!("/v1/tenants/{oid}/members");
    let role_of = |v: &Value| {
        v["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["email"] == "nina@example.org")
            .map(|m| m["role"].clone())
    };
    assert_eq!(
        role_of(&call(&s, "GET", &members, Some(&admin), None).await.1),
        Some(json!("read_only"))
    );

    // Deactivate (Entra's form, with a string boolean): access ends at once.
    let patch = |ops: Value| json!({"schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"], "Operations": ops});
    let (st, u) = scim(
        &s,
        "PATCH",
        &format!("/scim/v2/Users/{uid}"),
        Some(&secret),
        Some(patch(
            json!([{"op": "Replace", "path": "active", "value": "False"}]),
        )),
    )
    .await;
    assert_eq!(
        (st, u["active"].as_bool()),
        (StatusCode::OK, Some(false)),
        "{u}"
    );
    assert_eq!(
        role_of(&call(&s, "GET", &members, Some(&admin), None).await.1),
        None
    );
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{oid}/workspaces"),
            Some(&nina),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND,
        "the next request is refused"
    );

    // Reactivate (Okta's value-object form): invited again, joins on sign-in.
    let (_, u) = scim(
        &s,
        "PATCH",
        &format!("/scim/v2/Users/{uid}"),
        Some(&secret),
        Some(patch(json!([{"op": "replace", "value": {"active": true}}]))),
    )
    .await;
    assert_eq!(u["active"], true);
    call(&s, "GET", "/v1/me", Some(&nina), None).await;
    assert_eq!(
        role_of(&call(&s, "GET", &members, Some(&admin), None).await.1),
        Some(json!("read_only"))
    );

    // Delete: gone, and so is the membership.
    assert_eq!(
        scim(
            &s,
            "DELETE",
            &format!("/scim/v2/Users/{uid}"),
            Some(&secret),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        scim(
            &s,
            "GET",
            &format!("/scim/v2/Users/{uid}"),
            Some(&secret),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        role_of(&call(&s, "GET", &members, Some(&admin), None).await.1),
        None
    );

    // A revoked token stops working at once.
    let tid = list[0]["id"].as_str().unwrap();
    assert_eq!(
        call(&s, "DELETE", &format!("{tokens}/{tid}"), Some(&admin), None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        scim(&s, "GET", "/scim/v2/Users", Some(&secret), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    // Audited, without the person's email.
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT action, metadata::text FROM audit_events WHERE action LIKE 'scim%' ORDER BY occurred_at")
        .fetch_all(t.admin.pool())
        .await
        .unwrap();
    let actions: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        actions,
        [
            "scim_token.create",
            "scim_user.create",
            "scim_user.update",
            "scim_user.update",
            "scim_user.delete",
            "scim_token.delete"
        ]
    );
    assert!(rows.iter().all(|r| !r.1.contains("nina")));
}
