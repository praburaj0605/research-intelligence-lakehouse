//! AM-5.5 (TD-078): the audit log is a hash chain; export carries the hashes
//! and verification finds the first altered or missing event.

#![allow(clippy::unwrap_used)]

mod common;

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
async fn the_chain_is_intact_exportable_and_detects_tampering() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let alice = token("ch-alice");
    let (_, org) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&alice),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let tid = org["id"].as_str().unwrap();
    for n in ["A", "B", "C"] {
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/workspaces"),
            Some(&alice),
            Some(json!({"name": n})),
        )
        .await;
    }
    let (st, v) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit/verify"),
        Some(&alice),
        None,
    )
    .await;
    assert!(st.is_success(), "{v}");
    assert_eq!(v["intact"], true);

    let (_, page) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit/export?limit=2"),
        Some(&alice),
        None,
    )
    .await;
    let evs = page["events"].as_array().unwrap();
    assert_eq!(evs.len(), 2);
    assert_eq!(evs[0]["seq"], 1);
    assert_eq!(evs[0]["prev_hash"], "00");
    assert_eq!(
        evs[1]["prev_hash"], evs[0]["row_hash"],
        "each event commits to the one before"
    );
    assert_eq!(page["next_after_seq"], 2);
    let (_, rest) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit/export?after_seq=2"),
        Some(&alice),
        None,
    )
    .await;
    assert_eq!(rest["events"][0]["seq"], 3);

    // Someone with database superuser rights edits an old event behind the trigger's back.
    let pool = t.admin.pool();
    let mut c = pool.acquire().await.unwrap();
    sqlx::query("SET session_replication_role = replica")
        .execute(&mut *c)
        .await
        .unwrap();
    sqlx::query("UPDATE audit_events SET metadata = '{\"forged\": true}' WHERE tenant_id = $1::uuid AND seq = 2")
        .bind(tid).execute(&mut *c).await.unwrap();
    let (_, v) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit/verify"),
        Some(&alice),
        None,
    )
    .await;
    assert_eq!(v["intact"], false);
    assert_eq!(v["first_broken_seq"], 2);
}
