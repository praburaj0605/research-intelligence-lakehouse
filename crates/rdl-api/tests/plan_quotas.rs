//! AM-4.1 (TD-075): an organisation sets its own quotas only within its plan.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use serde_json::json;

#[tokio::test]
async fn quotas_cannot_exceed_the_plan() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let c = json!({ "sub": "pq", "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600,
                    "email": "pq@example.org", "email_verified": true });
    let tok = encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap();
    let (_, t) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&tok),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let url = format!("/v1/tenants/{}/quotas", t["id"].as_str().unwrap());
    let body = |n: i64| {
        json!({"queries_per_day": n, "max_concurrent_queries": null, "max_interactive_rows": null,
                               "max_job_rows": null, "query_memory_mb": null, "allow_export": true})
    };
    let (st, v) = call(&s, "PUT", &url, Some(&tok), Some(body(5_000))).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let (st, v) = call(&s, "PUT", &url, Some(&tok), Some(body(5_001))).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(v.to_string().contains("queries_per_day"));
}
