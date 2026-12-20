//! US-10.4: institutional SSO role mapping at sign-in.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use serde_json::{Value, json};

fn token(sub: &str, email: &str, verified: bool, roles: Value) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600,
                    "email": email, "email_verified": verified, "realm_access": { "roles": roles } });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

async fn role_in(s: &AppState, tok: &str, tid: &str) -> Option<String> {
    let (st, me) = call(s, "GET", "/v1/me", Some(tok), None).await;
    assert_eq!(st, StatusCode::OK, "{me}");
    me["tenants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["tenant"]["id"] == tid || t["id"] == tid)
        .map(|t| t["role"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn groups_and_domains_map_to_roles_at_sign_in() {
    let (s, db) = common::state_and_db(dev_auth()).await;
    let alice = token("sso-alice", "alice@lab.org", true, json!([]));
    let (_, t) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&alice),
        Some(json!({"name": "University lab"})),
    )
    .await;
    let tid = t["id"].as_str().unwrap().to_string();
    let url = format!("/v1/tenants/{tid}/sso");
    let (st, v) = call(&s, "GET", &url, Some(&alice), None).await;
    assert_eq!((st, v["enabled"].as_bool()), (StatusCode::OK, Some(false)));

    // The domain must be verified first (AM-2.5); the verification flow has its own test.
    sqlx::query("INSERT INTO tenant_domains (tenant_id, domain, token, verified_at) VALUES ($1::uuid, 'uni.edu', 't', now())")
        .bind(&tid)
        .execute(db.admin.pool())
        .await
        .unwrap();
    let mapping = json!({
        "enabled": true, "group_claim": "realm_access.roles", "deprovision": true,
        "group_roles": [{"group": "lab-staff", "role": "researcher"}, {"group": "lab-stewards", "role": "data_steward"}],
        "email_domains": ["@Uni.edu"], "domain_role": "read_only"
    });
    let mut bad = mapping.clone();
    bad["group_roles"][0]["role"] = json!("platform_admin");
    assert_eq!(
        call(&s, "PUT", &url, Some(&alice), Some(bad)).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (st, v) = call(&s, "PUT", &url, Some(&alice), Some(mapping)).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["email_domains"], json!(["uni.edu"]));

    // Groups: join, change role, leave.
    let bob = |roles: Value| token("sso-bob", "bob@lab.org", true, roles);
    assert_eq!(
        role_in(&s, &bob(json!(["lab-staff", "other"])), &tid)
            .await
            .as_deref(),
        Some("researcher")
    );
    assert_eq!(
        call(
            &s,
            "PUT",
            &url,
            Some(&bob(json!(["lab-staff"]))),
            Some(json!({"enabled": false}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN,
        "only admins edit the mapping"
    );
    assert_eq!(
        role_in(&s, &bob(json!(["lab-staff", "lab-stewards"])), &tid)
            .await
            .as_deref(),
        Some("researcher"),
        "most privileged match"
    );
    assert_eq!(
        role_in(&s, &bob(json!(["lab-stewards"])), &tid)
            .await
            .as_deref(),
        Some("data_steward")
    );
    assert_eq!(
        role_in(&s, &bob(json!([])), &tid).await,
        None,
        "deprovisioned when no longer in a mapped group"
    );

    // Verified email domain (dev tokens count as verified; the unit tests
    // cover that an unverified email never matches a domain).
    assert_eq!(
        role_in(
            &s,
            &token("sso-carol", "carol@uni.edu", true, json!([])),
            &tid
        )
        .await
        .as_deref(),
        Some("read_only")
    );

    // Invited members are never changed by the mapping.
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&alice),
        Some(json!({"email": "dave@lab.org", "role": "researcher"})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let dave = token("sso-dave", "dave@lab.org", true, json!(["lab-stewards"]));
    assert_eq!(
        role_in(&s, &dave, &tid).await.as_deref(),
        Some("researcher")
    );
    assert_eq!(
        role_in(
            &s,
            &token("sso-dave", "dave@lab.org", true, json!([])),
            &tid
        )
        .await
        .as_deref(),
        Some("researcher")
    );
    // Nor is the creator.
    assert_eq!(
        role_in(&s, &alice, &tid).await.as_deref(),
        Some("tenant_admin")
    );

    // Disabled: nothing changes.
    let (_, cur) = call(&s, "GET", &url, Some(&alice), None).await;
    let mut off = cur.clone();
    off["enabled"] = json!(false);
    call(&s, "PUT", &url, Some(&alice), Some(off)).await;
    assert_eq!(role_in(&s, &bob(json!(["lab-staff"])), &tid).await, None);

    // This test deployment runs no lake, copilot or statistics: the UI is told so.
    let (st, f) = call(&s, "GET", "/v1/features", Some(&alice), None).await;
    assert_eq!(st, StatusCode::OK);
    for k in ["lakehouse", "copilot", "statistics"] {
        assert_eq!(f[k], json!(false), "{k}: {f}");
    }
    assert_eq!(
        call(&s, "GET", "/v1/features", None, None).await.0,
        StatusCode::UNAUTHORIZED
    );

    let (_, audit) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit?limit=100"),
        Some(&alice),
        None,
    )
    .await;
    let actions: Vec<&str> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    for a in [
        "tenant_sso.update",
        "membership.sso_join",
        "membership.sso_role",
        "membership.sso_remove",
    ] {
        assert!(actions.contains(&a), "{a} not audited: {actions:?}");
    }
}
