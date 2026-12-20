//! AM-2.5 (TD-086): an organisation routes sign-ins only by domains it has
//! proved with a DNS TXT record; one organisation per verified domain.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::dns::{TxtFuture, TxtResolver};
use serde_json::json;
use std::sync::{Arc, Mutex};

fn token(sub: &str, email: &str) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600,
                    "email": email, "email_verified": true });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

/// DNS as the test publishes it.
#[derive(Default)]
struct Dns(Mutex<Vec<(String, String)>>);
impl TxtResolver for Dns {
    fn txt<'a>(&'a self, name: &'a str) -> TxtFuture<'a> {
        let v: Vec<String> = self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
            .collect();
        Box::pin(async move { Ok(v) })
    }
}

#[tokio::test]
async fn domains_are_proved_before_they_route_sign_ins() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let dns = Arc::new(Dns::default());
    let s = rdl_api::AppState {
        dns: dns.clone(),
        ..s
    };
    let (alice, mallory, zed) = (
        token("dm-alice", "alice@lab.org"),
        token("dm-mallory", "mallory@evil.org"),
        token("dm-zed", "zed@uni.edu"),
    );
    let mk = |tok: &str, name: &str| {
        let tok = tok.to_string();
        let name = name.to_string();
        let s = s.clone();
        async move {
            let (_, t) = call(
                &s,
                "POST",
                "/v1/tenants",
                Some(&tok),
                Some(json!({"name": name})),
            )
            .await;
            t["id"].as_str().unwrap().to_string()
        }
    };
    let (a, m) = (mk(&alice, "Uni lab").await, mk(&mallory, "Evil").await);
    let mapping = json!({"enabled": true, "group_claim": "groups", "group_roles": [], "deprovision": false,
                         "email_domains": ["uni.edu"], "domain_role": "read_only"});

    // An unverified domain cannot be put into a mapping.
    let (st, e) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{a}/sso"),
        Some(&alice),
        Some(mapping.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{e}");
    assert!(
        e.to_string()
            .contains("verify these domains first: uni.edu")
    );

    // Claim it: the record to publish comes back; nothing is verified yet.
    let (st, d) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{a}/domains"),
        Some(&alice),
        Some(json!({"domain": "@Uni.edu"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{d}");
    assert_eq!(
        (
            d["domain"].clone(),
            d["txt_name"].clone(),
            d["verified_at"].clone()
        ),
        (json!("uni.edu"), json!("_rdl-verify.uni.edu"), json!(null))
    );
    let want = d["txt_value"].as_str().unwrap().to_string();
    assert!(want.starts_with("rdl-verify="));
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{a}/domains"),
        Some(&alice),
        Some(json!({"domain": "nodots"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let verify = format!("/v1/tenants/{a}/domains/uni.edu/verify");
    let (st, _) = call(&s, "POST", &verify, Some(&alice), None).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "no record yet");
    // A wrong record does not count either.
    dns.0
        .lock()
        .unwrap()
        .push(("_rdl-verify.uni.edu".into(), "rdl-verify=wrong".into()));
    let (st, _) = call(&s, "POST", &verify, Some(&alice), None).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // Mallory claims the same domain and cannot verify with Alice's record being absent for her token.
    let (_, md) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{m}/domains"),
        Some(&mallory),
        Some(json!({"domain": "uni.edu"})),
    )
    .await;
    assert_ne!(
        md["txt_value"], d["txt_value"],
        "each claim has its own token"
    );
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{m}/domains/uni.edu/verify"),
        Some(&mallory),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // The owner publishes the record and verifies.
    dns.0
        .lock()
        .unwrap()
        .push(("_rdl-verify.uni.edu".into(), want));
    let (st, v) = call(&s, "POST", &verify, Some(&alice), None).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(!v["verified_at"].is_null());
    // Only owners manage domains.
    let (st, _) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{a}/domains"),
        Some(&mallory),
        None,
    )
    .await;
    assert_ne!(st, StatusCode::OK);
    // Now the mapping is accepted, and only for the verified owner.
    let (st, v) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{a}/sso"),
        Some(&alice),
        Some(mapping.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, _) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{m}/sso"),
        Some(&mallory),
        Some(mapping.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // Even if Mallory later gets the same TXT name (DNS is shared), the domain stays with the first verifier.
    let mtoken = md["txt_value"].as_str().unwrap().to_string();
    dns.0
        .lock()
        .unwrap()
        .push(("_rdl-verify.uni.edu".into(), mtoken));
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{m}/domains/uni.edu/verify"),
        Some(&mallory),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // A mapping that names a domain its organisation never verified (set before this rule, or
    // left behind) is ignored at sign-in, even though another organisation has verified it.
    sqlx::query("INSERT INTO tenant_sso (tenant_id, enabled, group_claim, group_roles, email_domains, domain_role, deprovision)
                 VALUES ($1::uuid, true, 'groups', '[]', ARRAY['uni.edu'], 'read_only', false)")
        .bind(&m)
        .execute(_t.admin.pool())
        .await
        .unwrap();
    // Admins who are not owners cannot manage domains.
    let bob = token("dm-bob", "bob@lab.org");
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{a}/members"),
        Some(&alice),
        Some(json!({"email": "bob@lab.org", "role": "tenant_admin"})),
    )
    .await;
    call(&s, "GET", "/v1/me", Some(&bob), None).await;
    let (st, _) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{a}/domains"),
        Some(&bob),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Sign-in routing: Zed (uni.edu) joins Alice's organisation, not Mallory's.
    call(&s, "GET", "/v1/me", Some(&zed), None).await;
    let (_, me) = call(&s, "GET", "/v1/me", Some(&zed), None).await;
    let ids: Vec<String> = me["tenants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t.to_string())
        .collect();
    assert!(ids.iter().any(|t| t.contains(&a)), "{me}");
    assert!(!ids.iter().any(|t| t.contains(&m)));

    // Removing the domain stops routing at once: a second person from uni.edu does not join.
    let (st, _) = call(
        &s,
        "DELETE",
        &format!("/v1/tenants/{a}/domains/uni.edu"),
        Some(&alice),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let yan = token("dm-yan", "yan@uni.edu");
    let (_, me) = call(&s, "GET", "/v1/me", Some(&yan), None).await;
    assert!(!me.to_string().contains(&a), "{me}");
    let (st, _) = call(
        &s,
        "DELETE",
        &format!("/v1/tenants/{a}/domains/uni.edu"),
        Some(&alice),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}
