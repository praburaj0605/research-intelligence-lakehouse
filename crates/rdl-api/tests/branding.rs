//! TD-048: the workspace brand colour — read by every member, set only by admins, audited.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use serde_json::json;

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

#[tokio::test]
async fn members_read_admins_set_and_changes_are_audited() {
    let s = common::state_with(dev_auth()).await;
    let (admin, reader, outsider) = (token("bea"), token("rob"), token("oz"));
    let (_, t) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&admin),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let tid = t["id"].as_str().unwrap().to_string();
    call(&s, "GET", "/v1/me", Some(&reader), None).await;
    call(&s, "GET", "/v1/me", Some(&outsider), None).await;
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&admin),
        Some(json!({"email": "rob@example.org", "role": "read_only"})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let url = format!("/v1/tenants/{tid}/branding");

    // Default: no brand.
    let (st, v) = call(&s, "GET", &url, Some(&reader), None).await;
    assert_eq!(
        (st, v),
        (
            StatusCode::OK,
            json!({"brand_color": null, "default_theme": null})
        )
    );

    // Only an admin may set it; the colour is normalised.
    assert_eq!(
        call(
            &s,
            "PUT",
            &url,
            Some(&reader),
            Some(json!({"brand_color": "#112233"}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (st, v) = call(
        &s,
        "PUT",
        &url,
        Some(&admin),
        Some(json!({"brand_color": " #0A7D5A "})),
    )
    .await;
    assert_eq!(
        (st, v),
        (
            StatusCode::OK,
            json!({"brand_color": "#0a7d5a", "default_theme": null})
        )
    );

    // EN-6.2: a default theme, alone or with the colour; unknown themes refused.
    let (st, v) = call(
        &s,
        "PUT",
        &url,
        Some(&admin),
        Some(json!({"brand_color": "#0a7d5a", "default_theme": "atlas"})),
    )
    .await;
    assert_eq!(
        (st, v),
        (
            StatusCode::OK,
            json!({"brand_color": "#0a7d5a", "default_theme": "atlas"})
        )
    );
    let (st, v) = call(
        &s,
        "PUT",
        &url,
        Some(&admin),
        Some(json!({"brand_color": null, "default_theme": "console"})),
    )
    .await;
    assert_eq!(
        (st, v),
        (
            StatusCode::OK,
            json!({"brand_color": null, "default_theme": "console"})
        )
    );
    assert_eq!(
        call(&s, "GET", &url, Some(&reader), None).await.1["default_theme"],
        "console"
    );
    assert_eq!(
        call(
            &s,
            "PUT",
            &url,
            Some(&admin),
            Some(json!({"default_theme": "neon"}))
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (_, v) = call(
        &s,
        "PUT",
        &url,
        Some(&admin),
        Some(json!({"brand_color": " #0A7D5A "})),
    )
    .await;
    assert_eq!(
        v,
        json!({"brand_color": "#0a7d5a", "default_theme": null}),
        "a field left out is cleared"
    );
    for bad in ["red", "#12345", "#1234567", "#gg0000", "url(x)"] {
        assert_eq!(
            call(
                &s,
                "PUT",
                &url,
                Some(&admin),
                Some(json!({"brand_color": bad}))
            )
            .await
            .0,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{bad}"
        );
    }

    // Every member sees it; a non-member cannot.
    let (st, v) = call(&s, "GET", &url, Some(&reader), None).await;
    assert_eq!(
        (st, v["brand_color"].as_str()),
        (StatusCode::OK, Some("#0a7d5a"))
    );
    assert_eq!(
        call(&s, "GET", &url, Some(&outsider), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &s,
            "PUT",
            &url,
            Some(&outsider),
            Some(json!({"brand_color": "#000000"}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    // Null restores the default.
    let (st, v) = call(
        &s,
        "PUT",
        &url,
        Some(&admin),
        Some(json!({"brand_color": null})),
    )
    .await;
    assert_eq!(
        (st, v),
        (
            StatusCode::OK,
            json!({"brand_color": null, "default_theme": null})
        )
    );
    assert_eq!(
        call(&s, "GET", &url, Some(&reader), None).await.1,
        json!({"brand_color": null, "default_theme": null})
    );

    // Both changes are in the audit log.
    let (_, log) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&admin),
        None,
    )
    .await;
    let n = log.to_string().matches("tenant_branding.update").count();
    assert_eq!(
        n, 5,
        "every change is audited (two colour changes, three theme cases): {log}"
    );
}
