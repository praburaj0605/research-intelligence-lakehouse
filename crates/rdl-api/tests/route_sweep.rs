//! DG-7 (self-run part of the penetration plan, priorities 1 and 2): every
//! route in the committed contract is tried (a) with no credentials and (b) by
//! a member of another organisation using this organisation's ids. Nothing may
//! succeed and nothing may fail with a server error. A route that is public on
//! purpose must be listed here, with the reason, so adding one is a decision.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use serde_json::{Value, json};

/// Public on purpose: the readiness probe carries no tenant data. Everything else
/// in the contract needs a credential, including the OIDC and SCIM entry points.
const PUBLIC: &[&str] = &["/readyz"];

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

fn contract() -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/api/openapi.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn fill(path: &str, ids: &std::collections::HashMap<&str, String>) -> String {
    let mut out = String::new();
    let mut rest = path;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        let j = rest[i..].find('}').unwrap() + i;
        let name = &rest[i + 1..j];
        out.push_str(
            ids.get(name)
                .map(String::as_str)
                .unwrap_or("00000000-0000-4000-8000-0000000000aa"),
        );
        rest = &rest[j + 1..];
    }
    out.push_str(rest);
    out
}

#[tokio::test]
async fn no_route_answers_strangers_or_foreign_members_and_none_fail_with_a_server_error() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let (alice, mallory) = (token("rs-alice"), token("rs-mallory"));
    let mk = |v: &Value, k: &str| v[k].as_str().unwrap().to_string();
    let tid = mk(
        &call(
            &s,
            "POST",
            "/v1/tenants",
            Some(&alice),
            Some(json!({"name": "Lab"})),
        )
        .await
        .1,
        "id",
    );
    call(&s, "GET", "/v1/me", Some(&mallory), None).await;
    call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&mallory),
        Some(json!({"name": "Other"})),
    )
    .await;
    let ws = mk(
        &call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/workspaces"),
            Some(&alice),
            Some(json!({"name": "Main"})),
        )
        .await
        .1,
        "id",
    );
    let pr = mk(
        &call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/workspaces/{ws}/projects"),
            Some(&alice),
            Some(json!({"title": "P"})),
        )
        .await
        .1,
        "id",
    );
    let me = call(&s, "GET", "/v1/me", Some(&alice), None).await.1;
    let ids: std::collections::HashMap<&str, String> = [
        ("tenant_id", tid.clone()),
        ("workspace_id", ws),
        ("project_id", pr),
        ("user_id", mk(&me, "user_id")),
    ]
    .into_iter()
    .collect();

    let spec = contract();
    let mut tried = 0;
    let mut bad: Vec<String> = vec![];
    for (path, item) in spec["paths"].as_object().unwrap() {
        if PUBLIC.contains(&path.as_str()) {
            continue;
        }
        for method in ["get", "post", "put", "patch", "delete"] {
            if item.get(method).is_none() {
                continue;
            }
            let url = fill(path, &ids);
            let body = (method != "get" && method != "delete").then(|| json!({}));
            // (a) no credentials; (b) a member of another organisation.
            for (who, tok) in [("anonymous", None), ("foreign", Some(mallory.as_str()))] {
                let (st, v) = call(&s, &method.to_uppercase(), &url, tok, body.clone()).await;
                tried += 1;
                let leaks = st.is_success() && who == "anonymous";
                // A foreign member may succeed only on routes that name no organisation
                // (their own account, their own organisations); never on this one's ids.
                let foreign_ok =
                    st.is_success() && who == "foreign" && path.contains("{tenant_id}");
                // A feature switched off on this deployment answers 503 `*_unavailable`
                // before any lookup, so it says nothing about anyone's data.
                let off = st == StatusCode::SERVICE_UNAVAILABLE
                    && v["error"]["code"]
                        .as_str()
                        .is_some_and(|c| c.ends_with("_unavailable"));
                if (st.is_server_error() && !off) || leaks || foreign_ok {
                    bad.push(format!("{who} {} {url}: {st} {v}", method.to_uppercase()));
                }
            }
        }
    }
    assert!(
        tried > 300,
        "the sweep should cover the whole contract, tried {tried}"
    );
    assert!(
        bad.is_empty(),
        "{} problems:\n{}",
        bad.len(),
        bad.join("\n")
    );
}
