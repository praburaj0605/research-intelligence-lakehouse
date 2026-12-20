//! AM-1.8 (TD-076): an organisation past its deletion grace period is erased,
//! leaving a tombstone and the audit logs.

#![allow(clippy::unwrap_used)]

mod common;

use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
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

async fn ok(s: &AppState, method: &str, path: &str, tok: &str, body: Option<Value>) -> Value {
    let (st, v) = call(s, method, path, Some(tok), body).await;
    assert!(st.is_success(), "{method} {path}: {st} {v}");
    v
}

#[tokio::test]
async fn organisations_past_the_grace_period_are_erased_with_a_tombstone() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let dir = tempfile::tempdir().unwrap();
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.path().to_path_buf(),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let alice = token("er-alice");
    let tid = ok(
        &s,
        "POST",
        "/v1/tenants",
        &alice,
        Some(json!({"name": "Doomed Lab"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let keep = ok(
        &s,
        "POST",
        "/v1/tenants",
        &alice,
        Some(json!({"name": "Kept Lab"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    for (tenant, title) in [(&tid, "P1"), (&keep, "Keep")] {
        let w = ok(
            &s,
            "POST",
            &format!("/v1/tenants/{tenant}/workspaces"),
            &alice,
            Some(json!({"name": "W"})),
        )
        .await;
        ok(
            &s,
            "POST",
            &format!(
                "/v1/tenants/{tenant}/workspaces/{}/projects",
                w["id"].as_str().unwrap()
            ),
            &alice,
            Some(json!({"title": title})),
        )
        .await;
    }
    let count = |sql: String| {
        let admin = t.admin.pool().clone();
        async move {
            sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql))
                .fetch_one(&admin)
                .await
                .unwrap()
        }
    };
    let tenant_uuid = |id: &str| id.to_string();

    // Not due: pending deletion but inside the grace period, then due but still active.
    sqlx::query("UPDATE tenants SET status = 'pending_deletion', deletion_scheduled_at = now() + interval '5 days' WHERE id = $1::uuid")
        .bind(&tid).execute(t.admin.pool()).await.unwrap();
    let storage = s.storage.clone();
    let none: Option<rdl_lake::Lake> = Some(lake.clone());
    assert_eq!(
        rdl_lake::retention::erase_due_tenants(&t.worker, &storage, &none)
            .await
            .unwrap(),
        0
    );
    assert!(
        count(format!(
            "SELECT count(*) FROM projects WHERE tenant_id = '{}'",
            tenant_uuid(&tid)
        ))
        .await
            > 0
    );

    // Due: erased.
    sqlx::query(
        "UPDATE tenants SET deletion_scheduled_at = now() - interval '1 day' WHERE id = $1::uuid",
    )
    .bind(&tid)
    .execute(t.admin.pool())
    .await
    .unwrap();
    assert_eq!(
        rdl_lake::retention::erase_due_tenants(&t.worker, &storage, &none)
            .await
            .unwrap(),
        1
    );
    for table in ["projects", "workspaces", "memberships"] {
        assert_eq!(
            count(format!(
                "SELECT count(*) FROM {table} WHERE tenant_id = '{tid}'"
            ))
            .await,
            0,
            "{table}"
        );
    }
    let (status, name): (String, String) =
        sqlx::query_as("SELECT status, name FROM tenants WHERE id = $1::uuid")
            .bind(&tid)
            .fetch_one(t.admin.pool())
            .await
            .unwrap();
    assert_eq!((status.as_str(), name.as_str()), ("erased", "[erased]"));
    assert!(count(format!("SELECT count(*) FROM platform_audit_events WHERE tenant_id = '{tid}' AND action = 'tenant.erase'")).await == 1);
    assert!(
        count(format!(
            "SELECT count(*) FROM audit_events WHERE tenant_id = '{tid}'"
        ))
        .await
            > 0,
        "the audit trail is kept"
    );
    // The other organisation is untouched, and a second sweep does nothing.
    assert_eq!(
        count(format!(
            "SELECT count(*) FROM projects WHERE tenant_id = '{keep}'"
        ))
        .await,
        1
    );
    assert_eq!(
        rdl_lake::retention::erase_due_tenants(&t.worker, &storage, &none)
            .await
            .unwrap(),
        0
    );
    // The eraser can delete from every table that references an organisation.
    let missing: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT conrelid::regclass::text FROM pg_constraint
         WHERE confrelid = 'tenants'::regclass AND contype = 'f'
           AND NOT has_table_privilege('rdl_eraser', conrelid, 'DELETE')",
    )
    .fetch_all(t.admin.pool())
    .await
    .unwrap();
    assert!(
        missing.is_empty(),
        "rdl_eraser cannot delete from {missing:?}"
    );
}
