//! EN-1.4 (TD-064): an on-premises agent reads a database the platform cannot
//! reach and sends the export out, end to end: the real API on a socket, the
//! real agent, a real PostgreSQL source, the worker and the lakehouse.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use base64::Engine;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_agent::{Agent, Config, Polled};
use rdl_ingest::connectors::{Limits, job::ImportSettings, safety};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Connection, Executor, PgConnection};
use std::sync::Arc;

fn token(sub: &str) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600, "email": format!("{sub}@example.org") });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

const PASSWORD: &str = "Agent-side-only-Pa55";

fn admin_url() -> String {
    std::env::var("RDL_TEST_ADMIN_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5432/postgres".into())
}

/// A source database with a read-only user: only the agent knows the password.
async fn source_db() -> (String, String, String) {
    let tag = uuid::Uuid::now_v7().simple().to_string();
    let (db, user) = (format!("src_{tag}"), format!("reader_{tag}"));
    let mut admin = PgConnection::connect(&admin_url()).await.unwrap();
    admin
        .execute(AssertSqlSafe(format!("CREATE DATABASE {db}")))
        .await
        .unwrap();
    admin
        .execute(AssertSqlSafe(format!(
            "CREATE ROLE {user} LOGIN PASSWORD '{PASSWORD}'"
        )))
        .await
        .unwrap();
    let url = format!("{}/{db}", admin_url().rsplit_once('/').unwrap().0);
    let mut c = PgConnection::connect(&url).await.unwrap();
    c.execute(AssertSqlSafe(format!(
        "CREATE TABLE patients (id bigint PRIMARY KEY, site text, admitted timestamptz);
         INSERT INTO patients VALUES (1, 'North', '2026-01-01 08:00+00'), (2, 'South', '2026-01-02 09:00+00'), (3, NULL, NULL);
         CREATE TABLE secret (x int);
         GRANT SELECT ON patients TO {user};"
    )))
    .await
    .unwrap();
    (db, user, url)
}

/// The platform's own settings: it may not connect to private addresses at all.
fn platform_connectors() -> ImportSettings {
    let key = base64::engine::general_purpose::STANDARD.encode([7u8; 32]);
    ImportSettings {
        keys: rdl_db::SecretBox::from_base64(&key).unwrap(),
        policy: safety::Policy::default(),
        limits: Limits {
            max_rows: 1_000,
            max_bytes: 64 << 20,
            timeout: std::time::Duration::from_secs(30),
        },
        catalogs: None,
    }
}

struct Env {
    s: rdl_api::AppState,
    t: rdl_db::testing::TestDb,
    lake: rdl_lake::Lake,
    _dir: tempfile::TempDir,
}

async fn work(e: &Env) {
    let mut w = rdl_jobs::Worker::new(e.t.worker.clone(), rdl_jobs::WorkerConfig::new("agent"));
    rdl_ingest::register_with(
        &mut w,
        e.s.storage.clone(),
        Arc::new(rdl_ingest::scan::DisabledScanner),
        rdl_ingest::IngestOptions { tables: true },
    );
    rdl_ingest::connectors::job::register(&mut w, e.s.storage.clone(), platform_connectors());
    rdl_ingest::connectors::job::register_agent_finish(&mut w, e.s.storage.clone());
    rdl_lake::job::register(&mut w, e.s.storage.clone(), e.lake.clone());
    while w.run_once().await.unwrap().is_some() {}
}

fn agent(port: u16, dir: &std::path::Path, agent_token: &str, db: &str, user: &str) -> Agent {
    std::fs::write(dir.join("token"), agent_token).unwrap();
    std::fs::write(dir.join("pw"), format!("{PASSWORD}\n")).unwrap();
    let cfg: Config = serde_json::from_value(json!({
        "server": format!("http://127.0.0.1:{port}"),
        "token_file": dir.join("token"),
        // The agent is inside the network: its databases' addresses are allowed here.
        "allowed_networks": ["127.0.0.0/8"],
        "allow_plaintext": true,
        "sources": [
            { "name": "Warehouse", "kind": "postgres", "host": "127.0.0.1", "port": 5432, "database": db,
              "username": user, "password_file": dir.join("pw"), "tls": "disable" },
            { "name": "Elsewhere", "kind": "postgres", "host": "127.0.0.1", "port": 5432, "database": db,
              "username": user, "password_file": dir.join("pw"), "tls": "disable" }
        ]
    }))
    .unwrap();
    Agent::new(&cfg).unwrap()
}

async fn import_status(e: &Env, tok: &str, tid: &str, pid: &str, id: &str) -> Value {
    let (_, list) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/imports"),
        Some(tok),
        None,
    )
    .await;
    list.as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == json!(id))
        .unwrap()
        .clone()
}

#[tokio::test]
async fn an_agent_exports_from_inside_the_network() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let dir = tempfile::tempdir().unwrap();
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.path().join("lake"),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let mut s = s.with_lake(Some(lake.clone()));
    s.connectors = Some(Arc::new(platform_connectors()));
    let e = Env {
        s,
        t,
        lake,
        _dir: dir,
    };
    let (db, user, src_url) = source_db().await;
    let (admin, researcher) = (token("ada"), token("rex"));

    let (_, t) = call(
        &e.s,
        "POST",
        "/v1/tenants",
        Some(&admin),
        Some(json!({"name": "Hospital"})),
    )
    .await;
    let tid = t["id"].as_str().unwrap().to_string();
    call(&e.s, "GET", "/v1/me", Some(&researcher), None).await;
    call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&admin),
        Some(json!({"email": "rex@example.org", "role": "researcher"})),
    )
    .await;
    call(&e.s, "GET", "/v1/me", Some(&researcher), None).await;
    let (_, ws) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&admin),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let (_, p) = call(
        &e.s,
        "POST",
        &format!(
            "/v1/tenants/{tid}/workspaces/{}/projects",
            ws["id"].as_str().unwrap()
        ),
        Some(&researcher),
        Some(json!({"title": "Admissions"})),
    )
    .await;
    let pid = p["id"].as_str().unwrap().to_string();

    // Only admins create agents; the token is shown once.
    let agents = format!("/v1/tenants/{tid}/agents");
    assert_eq!(
        call(
            &e.s,
            "POST",
            &agents,
            Some(&researcher),
            Some(json!({"name": "Data centre"}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (st, a) = call(
        &e.s,
        "POST",
        &agents,
        Some(&admin),
        Some(json!({"name": "Data centre"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{a}");
    let agent_token = a["token"].as_str().unwrap().to_string();
    let agent_id = a["id"].as_str().unwrap().to_string();
    let (_, listed) = call(&e.s, "GET", &agents, Some(&admin), None).await;
    assert!(
        !listed.to_string().contains(&agent_token),
        "the token is never listed"
    );
    assert_eq!(listed[0]["last_seen_at"], Value::Null);

    // A connection through the agent has no host or password on the platform.
    let conns = format!("/v1/tenants/{tid}/connections");
    let body = json!({"name": "Warehouse", "kind": "postgres", "host": "", "port": 5432, "database_name": "", "username": "", "agent_id": agent_id});
    let mut with_password = body.clone();
    with_password["password"] = json!(PASSWORD);
    assert_eq!(
        call(&e.s, "POST", &conns, Some(&admin), Some(with_password))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY,
        "the password stays with the agent"
    );
    let (st, c) = call(&e.s, "POST", &conns, Some(&admin), Some(body)).await;
    assert_eq!(st, StatusCode::CREATED, "{c}");
    let cid = c["id"].as_str().unwrap().to_string();
    let oracle = json!({"name": "Oracle DW", "kind": "oracle", "host": "", "port": 1521, "database_name": "", "username": "", "agent_id": agent_id});
    assert_eq!(
        call(&e.s, "POST", &conns, Some(&admin), Some(oracle))
            .await
            .0,
        StatusCode::CREATED,
        "Oracle is allowed through an agent"
    );

    // Before the agent reports, there is nothing to pick.
    let (_, r) = call(
        &e.s,
        "POST",
        &format!("{conns}/{cid}/test"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("not reported"), "{r}");

    // The real API on a socket, and the agent calling out to it.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let app = rdl_api::app(e.s.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let agent_dir = tempfile::tempdir().unwrap();
    let ag = agent(port, agent_dir.path(), &agent_token, &db, &user);
    let reported = ag.report().await.unwrap();
    assert_eq!(
        (reported.matched, reported.unknown),
        (vec!["Warehouse".to_string()], vec!["Elsewhere".to_string()])
    );
    assert_eq!(ag.poll_once().await.unwrap(), Polled::Idle);

    let (_, r) = call(
        &e.s,
        "POST",
        &format!("{conns}/{cid}/test"),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(
        (r["ok"].clone(), r["tables"].clone()),
        (json!(true), json!(1)),
        "{r}"
    );
    let (_, tables) = call(
        &e.s,
        "GET",
        &format!("{conns}/{cid}/tables"),
        Some(&researcher),
        None,
    )
    .await;
    assert_eq!(tables[0]["name"], "patients", "{tables}");
    let (_, listed) = call(&e.s, "GET", &agents, Some(&admin), None).await;
    assert!(
        listed[0]["last_seen_at"].is_string() && listed[0]["version"].is_string(),
        "{listed}"
    );

    // An incremental import: the worker queues it, the agent exports and uploads, the worker ingests.
    let imports = format!("/v1/tenants/{tid}/projects/{pid}/imports");
    let (st, started) = call(&e.s, "POST", &imports, Some(&researcher),
        Some(json!({"connection_id": cid, "schema": "public", "table": "patients", "mode": "incremental", "cursor_column": "id"}))).await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let iid = started["import"]["id"].as_str().unwrap().to_string();
    work(&e).await;
    assert_eq!(
        import_status(&e, &researcher, &tid, &pid, &iid).await["last_status"],
        "running",
        "waiting for the agent"
    );
    assert_eq!(ag.poll_once().await.unwrap(), Polled::Exported { rows: 3 });
    work(&e).await;
    let imp = import_status(&e, &researcher, &tid, &pid, &iid).await;
    assert_eq!(
        (imp["last_status"].clone(), imp["last_row_count"].clone()),
        (json!("succeeded"), json!(3)),
        "{imp}"
    );
    let (_, files) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/files"),
        Some(&researcher),
        None,
    )
    .await;
    assert_eq!(
        files[0]["source"]["agent_id"],
        json!(agent_id),
        "lineage names the agent: {files}"
    );
    let (_, pt) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        Some(&researcher),
        None,
    )
    .await;
    let alias = pt[0]["alias"].as_str().unwrap().to_string();
    let q = |sql: String| {
        let (s, researcher, tid, pid) = (e.s.clone(), researcher.clone(), tid.clone(), pid.clone());
        async move {
            let (st, v) = call(
                &s,
                "POST",
                &format!("/v1/tenants/{tid}/projects/{pid}/query"),
                Some(&researcher),
                Some(json!({"sql": sql})),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{v}");
            v["rows"].clone()
        }
    };
    assert_eq!(
        q(format!("SELECT id, site FROM {alias} ORDER BY id")).await,
        json!([["1", "North"], ["2", "South"], ["3", null]])
    );

    // The next run reads only new rows, after the cursor the agent reported.
    let mut src = PgConnection::connect(&src_url).await.unwrap();
    src.execute("INSERT INTO patients VALUES (4, 'East', now()), (5, 'West', now())")
        .await
        .unwrap();
    assert_eq!(
        call(
            &e.s,
            "POST",
            &format!("/v1/tenants/{tid}/imports/{iid}/run"),
            Some(&researcher),
            None
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    work(&e).await;
    assert_eq!(ag.poll_once().await.unwrap(), Polled::Exported { rows: 2 });
    work(&e).await;
    assert_eq!(
        q(format!("SELECT count(*), max(id) FROM {alias}")).await,
        json!([["5", "5"]])
    );

    // A failure at the source is reported on the import, in plain words.
    let (_, bad) = call(
        &e.s,
        "POST",
        &imports,
        Some(&researcher),
        Some(json!({"connection_id": cid, "schema": "public", "table": "secret"})),
    )
    .await;
    let bad_id = bad["import"]["id"].as_str().unwrap().to_string();
    work(&e).await;
    assert!(matches!(ag.poll_once().await.unwrap(), Polled::Failed(_)));
    let imp = import_status(&e, &researcher, &tid, &pid, &bad_id).await;
    assert_eq!(imp["last_status"], "failed");
    assert!(
        imp["last_error"]
            .as_str()
            .unwrap()
            .starts_with("On-premises agent:"),
        "{imp}"
    );

    // An export nobody picks up expires and fails its import.
    call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/imports/{iid}/run"),
        Some(&researcher),
        None,
    )
    .await;
    work(&e).await;
    let mut owner = PgConnection::connect(&format!(
        "{}/{}",
        admin_url().rsplit_once('/').unwrap().0,
        e.t.name
    ))
    .await
    .unwrap();
    owner.execute("UPDATE agent_tasks SET created_at = now() - interval '25 hours' WHERE status = 'queued'").await.unwrap();
    assert_eq!(e.t.worker.expire_agent_tasks().await.unwrap(), 1);
    let imp = import_status(&e, &researcher, &tid, &pid, &iid).await;
    assert_eq!(imp["last_status"], "failed");
    assert!(
        imp["last_error"]
            .as_str()
            .unwrap()
            .contains("did not pick up"),
        "{imp}"
    );

    // Agents are deleted only once nothing goes through them; a bad token gets nothing.
    assert_eq!(
        call(
            &e.s,
            "DELETE",
            &format!("{agents}/{agent_id}"),
            Some(&admin),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(
            &e.s,
            "POST",
            "/agent/v1/tasks/claim",
            Some("rdl_agent_not-a-real-token"),
            None
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&e.s, "POST", "/agent/v1/tasks/claim", Some(&admin), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED,
        "a user's token is not an agent's"
    );
}
