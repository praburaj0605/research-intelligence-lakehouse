//! EN-1.1, EN-1.2, EN-1.5 (TD-051): database connections and imports, end to end
//! against a real PostgreSQL source on the test server.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use base64::Engine;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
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

const PASSWORD: &str = "Src-Pa55word-not-in-logs";

/// A source database with a read-only user, on the same test server.
struct SourceDb {
    db: String,
    user: String,
    url: String,
}

async fn source_db() -> SourceDb {
    let admin_url = std::env::var("RDL_TEST_ADMIN_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5432/postgres".into());
    let tag = uuid::Uuid::now_v7().simple().to_string();
    let (db, user) = (format!("src_{tag}"), format!("reader_{tag}"));
    let mut admin = PgConnection::connect(&admin_url).await.unwrap();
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
    let base = admin_url.rsplit_once('/').unwrap().0;
    let url = format!("{base}/{db}");
    let mut c = PgConnection::connect(&url).await.unwrap();
    c.execute(AssertSqlSafe(format!(
        "CREATE TABLE students (id bigint PRIMARY KEY, name text, score numeric(5,2), enrolled date,
                                seen timestamptz, active boolean, \"odd \"\"name\" int);
         INSERT INTO students VALUES (1, 'Ana', 71.50, '2026-01-05', '2026-01-05 10:00+00', true, 1),
                                     (2, 'Ben', 88.00, '2026-02-01', '2026-02-01 11:30+00', false, 2),
                                     (3, NULL, NULL, NULL, NULL, NULL, NULL);
         CREATE TABLE visits (id bigint PRIMARY KEY, at timestamptz NOT NULL, minutes int);
         INSERT INTO visits SELECT g, '2026-03-01'::timestamptz + g * interval '1 hour', g * 5 FROM generate_series(1, 3) g;
         CREATE TABLE secret (x int);
         GRANT SELECT ON students, visits TO {user};"
    )))
    .await
    .unwrap();
    SourceDb { db, user, url }
}

fn connectors() -> ImportSettings {
    let key = base64::engine::general_purpose::STANDARD.encode([42u8; 32]);
    ImportSettings {
        keys: rdl_db::SecretBox::from_base64(&key).unwrap(),
        policy: safety::Policy {
            allowed_hosts: vec![],
            // The test server is on loopback: allowed explicitly, as an on-premises install would.
            allowed_networks: vec![safety::Network::parse("127.0.0.0/8").unwrap()],
            allow_plaintext: true,
        },
        limits: Limits {
            max_rows: 1_000,
            max_bytes: 64 << 20,
            timeout: std::time::Duration::from_secs(30),
        },
        catalogs: Some(std::sync::Arc::new(rdl_lake::external::IcebergRest)),
    }
}

struct Env {
    s: AppState,
    t: rdl_db::testing::TestDb,
    lake: rdl_lake::Lake,
    _dir: tempfile::TempDir,
}

async fn env() -> Env {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let dir = tempfile::tempdir().unwrap();
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.path().to_path_buf(),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let mut s = s.with_lake(Some(lake.clone()));
    s.connectors = Some(Arc::new(connectors()));
    Env {
        s,
        t,
        lake,
        _dir: dir,
    }
}

async fn work(e: &Env) {
    let mut w = rdl_jobs::Worker::new(e.t.worker.clone(), rdl_jobs::WorkerConfig::new("imports"));
    rdl_ingest::register_with(
        &mut w,
        e.s.storage.clone(),
        Arc::new(rdl_ingest::scan::DisabledScanner),
        rdl_ingest::IngestOptions { tables: true },
    );
    rdl_ingest::connectors::job::register(&mut w, e.s.storage.clone(), connectors());
    rdl_lake::job::register(&mut w, e.s.storage.clone(), e.lake.clone());
    while w.run_once().await.unwrap().is_some() {}
}

async fn sql(e: &Env, tok: &str, tid: &str, pid: &str, q: &str, pins: Value) -> Value {
    let (st, v) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query"),
        Some(tok),
        Some(json!({"sql": q, "snapshots": pins})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{v}");
    v["rows"].clone()
}

#[tokio::test]
async fn admins_connect_researchers_import_and_refresh_safely() {
    let e = env().await;
    let src = source_db().await;
    let (admin, researcher) = (token("ada"), token("rex"));
    // An organisation with a researcher, and a project.
    let (_, t) = call(
        &e.s,
        "POST",
        "/v1/tenants",
        Some(&admin),
        Some(json!({"name": "Uni"})),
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
    let wid = ws["id"].as_str().unwrap();
    let (_, p) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        Some(&researcher),
        Some(json!({"title": "Cohort"})),
    )
    .await;
    let pid = p["id"].as_str().unwrap().to_string();
    let conns = format!("/v1/tenants/{tid}/connections");
    let body = |host: &str| {
        json!({"name": format!("Registry {host}"), "kind": "postgres", "host": host, "port": 5432,
                                   "database_name": src.db, "username": src.user, "password": PASSWORD, "tls": "disable"})
    };

    // Only admins manage connections; passwords are write-only.
    assert_eq!(
        call(
            &e.s,
            "POST",
            &conns,
            Some(&researcher),
            Some(body("127.0.0.1"))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (st, c) = call(&e.s, "POST", &conns, Some(&admin), Some(body("127.0.0.1"))).await;
    assert_eq!(st, StatusCode::CREATED, "{c}");
    assert!(!c.to_string().contains(PASSWORD) && c.get("secret_ciphertext").is_none());
    let cid = c["id"].as_str().unwrap().to_string();
    let mut bad = body("127.0.0.1");
    bad["kind"] = json!("oracle");
    assert_eq!(
        call(&e.s, "POST", &conns, Some(&admin), Some(bad)).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // EN-1.5: a cloud metadata address is refused before any connection is made.
    let (_, meta) = call(
        &e.s,
        "POST",
        &conns,
        Some(&admin),
        Some(body("169.254.169.254")),
    )
    .await;
    let (_, r) = call(
        &e.s,
        "POST",
        &format!("{conns}/{}/test", meta["id"].as_str().unwrap()),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(r["ok"], false);
    assert!(
        r["error"].as_str().unwrap().contains("private or reserved"),
        "{r}"
    );

    // EN-2.4: Redshift speaks the PostgreSQL protocol; the test server stands in for it.
    let mut rs = body("127.0.0.1");
    rs["name"] = json!("Redshift stand-in");
    rs["kind"] = json!("redshift");
    let (st, rc) = call(&e.s, "POST", &conns, Some(&admin), Some(rs)).await;
    assert_eq!(st, StatusCode::CREATED, "{rc}");
    let (_, r) = call(
        &e.s,
        "POST",
        &format!("{conns}/{}/test", rc["id"].as_str().unwrap()),
        Some(&admin),
        None,
    )
    .await;
    assert_eq!(
        (r["ok"].clone(), r["tables"].clone()),
        (json!(true), json!(2)),
        "{r}"
    );

    // A working connection lists only what its user may read.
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
        (json!(true), json!(2)),
        "{r}"
    );
    let (st, tables) = call(
        &e.s,
        "GET",
        &format!("{conns}/{cid}/tables"),
        Some(&researcher),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{tables}");
    let names: Vec<&str> = tables
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["students", "visits"]);
    let cols = &tables[0]["columns"];
    assert_eq!(
        (cols[0]["name"].clone(), cols[0]["cursor"].clone()),
        (json!("id"), json!(true))
    );
    assert_eq!(cols[1]["cursor"], false);

    // Full import → a project table, through the normal pipeline.
    let imports = format!("/v1/tenants/{tid}/projects/{pid}/imports");
    let (st, started) = call(&e.s, "POST", &imports, Some(&researcher),
        Some(json!({"connection_id": cid, "schema": "public", "table": "students", "refresh_hours": 24}))).await;
    assert_eq!(st, StatusCode::CREATED, "{started}");
    let full_id = started["import"]["id"].as_str().unwrap().to_string();
    work(&e).await;
    let (_, list) = call(&e.s, "GET", &imports, Some(&researcher), None).await;
    let full = list
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == json!(full_id))
        .unwrap()
        .clone();
    assert_eq!(
        (full["last_status"].clone(), full["last_row_count"].clone()),
        (json!("succeeded"), json!(3)),
        "{full}"
    );
    assert!(full["next_run_at"].is_string());
    let table_id = full["table_id"].as_str().unwrap().to_string();
    let (_, project_tables) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        Some(&researcher),
        None,
    )
    .await;
    let alias = project_tables[0]["alias"].as_str().unwrap().to_string();
    let rows = sql(
        &e,
        &researcher,
        &tid,
        &pid,
        &format!(
            "SELECT id, name, score, enrolled, active, \"odd \"\"name\" FROM {alias} ORDER BY id"
        ),
        json!({}),
    )
    .await;
    assert_eq!(
        rows[0],
        json!(["1", "Ana", "71.50", "2026-01-05", true, "1"]),
        "{rows}"
    );
    assert_eq!(rows[2][1], Value::Null);
    let (_, files) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/files"),
        Some(&researcher),
        None,
    )
    .await;
    assert_eq!(files[0]["source"]["type"], "database", "{files}");
    assert_eq!(files[0]["source"]["table"], "public.students");

    // EN-2.5: reconciliation compares counts with the source.
    let reconcile = format!("/v1/tenants/{tid}/imports/{full_id}/reconcile");
    let (st, r) = call(&e.s, "GET", &reconcile, Some(&researcher), None).await;
    assert_eq!(st, StatusCode::OK, "{r}");
    assert_eq!(
        (
            r["source_rows"].clone(),
            r["imported_rows"].clone(),
            r["matches"].clone()
        ),
        (json!(3), json!(3), json!(true)),
        "{r}"
    );
    let name = r["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "name")
        .unwrap();
    assert_eq!(
        (
            name["source_non_null"].clone(),
            name["imported_non_null"].clone()
        ),
        (json!(2), json!(2)),
        "one name is null: {r}"
    );

    // Full refresh replaces the data; the earlier version stays queryable by its pin.
    let mut c2 = PgConnection::connect(&src.url).await.unwrap();
    c2.execute("UPDATE students SET name = 'Ann' WHERE id = 1; INSERT INTO students (id, name) VALUES (4, 'Dee'), (5, 'Eve')").await.unwrap();
    // Before the refresh the source has changed: reconciliation says so.
    let (_, r) = call(&e.s, "GET", &reconcile, Some(&researcher), None).await;
    assert_eq!(
        (
            r["source_rows"].clone(),
            r["imported_rows"].clone(),
            r["matches"].clone()
        ),
        (json!(5), json!(3), json!(false)),
        "{r}"
    );
    let (st, _) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/imports/{full_id}/run"),
        Some(&researcher),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    work(&e).await;
    let (_, versions) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/tables/{table_id}/versions"),
        Some(&researcher),
        None,
    )
    .await;
    assert_eq!(versions.as_array().unwrap().len(), 2, "{versions}");
    assert_eq!(
        (
            versions[0]["rows_added"].clone(),
            versions[0]["total_rows"].clone()
        ),
        (json!(5), json!(5))
    );
    let v1 = versions[1]["snapshot_id"].as_str().unwrap();
    assert_eq!(
        sql(
            &e,
            &researcher,
            &tid,
            &pid,
            &format!("SELECT count(*), min(name) FROM {alias}"),
            json!({})
        )
        .await,
        json!([["5", "Ann"]])
    );
    assert_eq!(
        sql(
            &e,
            &researcher,
            &tid,
            &pid,
            &format!("SELECT count(*), min(name) FROM {alias}"),
            json!({ alias.clone(): v1 })
        )
        .await,
        json!([["3", "Ana"]]),
        "pinned to version 1"
    );

    let (_, r) = call(&e.s, "GET", &reconcile, Some(&researcher), None).await;
    assert_eq!(
        (
            r["source_rows"].clone(),
            r["imported_rows"].clone(),
            r["matches"].clone()
        ),
        (json!(5), json!(5), json!(true)),
        "after the refresh: {r}"
    );

    // EN-2.5: a plan checks tables first (nothing is created), then imports them.
    let plan = format!("/v1/tenants/{tid}/projects/{pid}/imports/plan");
    let (st, dry) = call(&e.s, "POST", &plan, Some(&researcher), Some(json!({"connection_id": cid, "dry_run": true,
        "tables": [{"schema": "public", "table": "visits"}, {"schema": "public", "table": "missing"}]}))).await;
    assert_eq!(st, StatusCode::OK, "{dry}");
    assert_eq!(
        (dry[0]["ok"].clone(), dry[0]["import_id"].clone()),
        (json!(true), Value::Null),
        "{dry}"
    );
    assert_eq!(dry[1]["ok"], false);
    assert!(dry[1]["error"].as_str().unwrap().len() > 5, "{dry}");
    let (_, before) = call(&e.s, "GET", &imports, Some(&researcher), None).await;
    assert_eq!(
        before.as_array().unwrap().len(),
        1,
        "a dry run creates nothing"
    );
    let (_, made) = call(
        &e.s,
        "POST",
        &plan,
        Some(&researcher),
        Some(json!({"connection_id": cid, "tables": [{"schema": "public", "table": "students"}]})),
    )
    .await;
    assert_eq!(
        made[0]["ok"], false,
        "the same table cannot be imported twice into a project: {made}"
    );
    assert_eq!(
        call(
            &e.s,
            "POST",
            &plan,
            Some(&researcher),
            Some(json!({"connection_id": cid, "tables": []}))
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // Incremental import: only new rows are appended; nothing new is a no-op.
    let (st, inc) = call(&e.s, "POST", &imports, Some(&researcher),
        Some(json!({"connection_id": cid, "schema": "public", "table": "visits", "mode": "incremental", "cursor_column": "id"}))).await;
    assert_eq!(st, StatusCode::CREATED, "{inc}");
    let inc_id = inc["import"]["id"].as_str().unwrap().to_string();
    work(&e).await;
    c2.execute(
        "INSERT INTO visits SELECT g, '2026-04-01'::timestamptz, g FROM generate_series(4, 5) g",
    )
    .await
    .unwrap();
    call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/imports/{inc_id}/run"),
        Some(&researcher),
        None,
    )
    .await;
    work(&e).await;
    call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/imports/{inc_id}/run"),
        Some(&researcher),
        None,
    )
    .await;
    work(&e).await;
    let (_, list) = call(&e.s, "GET", &imports, Some(&researcher), None).await;
    let inc = list
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == json!(inc_id))
        .unwrap()
        .clone();
    assert_eq!(
        (
            inc["last_status"].clone(),
            inc["last_row_count"].clone(),
            inc["cursor_value"].clone()
        ),
        (json!("succeeded"), json!(0), json!("5")),
        "{inc}"
    );
    let (_, project_tables) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        Some(&researcher),
        None,
    )
    .await;
    let visits = project_tables
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == inc["table_id"])
        .unwrap()["alias"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        sql(
            &e,
            &researcher,
            &tid,
            &pid,
            &format!("SELECT count(*), count(DISTINCT id) FROM {visits}"),
            json!({})
        )
        .await,
        json!([["5", "5"]])
    );

    // Bad input is refused; a table the user cannot read fails with a plain reason.
    assert_eq!(call(&e.s, "POST", &imports, Some(&researcher), Some(json!({"connection_id": cid, "schema": "public", "table": "visits", "mode": "incremental"}))).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, denied) = call(
        &e.s,
        "POST",
        &imports,
        Some(&researcher),
        Some(json!({"connection_id": cid, "schema": "public", "table": "secret"})),
    )
    .await;
    work(&e).await;
    let (_, list) = call(&e.s, "GET", &imports, Some(&researcher), None).await;
    let d = list
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == denied["import"]["id"])
        .unwrap()
        .clone();
    assert_eq!(d["last_status"], "failed");
    assert!(
        d["last_error"]
            .as_str()
            .unwrap()
            .contains("not found, or this connection's user cannot read it"),
        "{d}"
    );

    // Audited without the password; stored encrypted.
    let (_, log) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&admin),
        None,
    )
    .await;
    let log = log.to_string();
    for a in [
        "connection.create",
        "connection.test",
        "import.create",
        "import.run",
        "dataset_table.replace",
    ] {
        assert!(log.contains(a), "{a} missing");
    }
    assert!(!log.contains(PASSWORD));
    let stored: Vec<u8> =
        sqlx::query_scalar("SELECT secret_ciphertext FROM data_connections WHERE id = $1::uuid")
            .bind(&cid)
            .fetch_one(e.t.admin.pool())
            .await
            .unwrap();
    assert!(!String::from_utf8_lossy(&stored).contains(PASSWORD));

    // Stop importing and remove the connection; imported tables stay.
    assert_eq!(
        call(
            &e.s,
            "DELETE",
            &format!("/v1/tenants/{tid}/imports/{full_id}"),
            Some(&researcher),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &e.s,
            "DELETE",
            &format!("{conns}/{cid}"),
            Some(&researcher),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &e.s,
            "DELETE",
            &format!("{conns}/{cid}"),
            Some(&admin),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    let (_, project_tables) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        Some(&researcher),
        None,
    )
    .await;
    assert_eq!(project_tables.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn connectors_off_says_so() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let tok = token("off");
    let (_, me) = call(&s, "GET", "/v1/me", Some(&tok), None).await;
    let tid = me["personal_tenant_id"].as_str().unwrap();
    let (st, v) = call(&s, "POST", &format!("/v1/tenants/{tid}/connections"), Some(&tok),
        Some(json!({"name": "x", "kind": "postgres", "host": "db.example.org", "port": 5432, "database_name": "d", "username": "u", "password": "p"}))).await;
    assert_eq!(
        (st, v["error"]["code"].as_str()),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Some("connectors_unavailable")
        )
    );
}

#[tokio::test]
async fn iceberg_catalog_connections_have_their_own_rules() {
    let e = env().await;
    let admin = token("ice");
    let (_, me) = call(&e.s, "GET", "/v1/me", Some(&admin), None).await;
    let tid = me["personal_tenant_id"].as_str().unwrap().to_string();
    let (_, ws) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&admin),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let wid = ws["id"].as_str().unwrap();
    let (_, p) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        Some(&admin),
        Some(json!({"title": "Lake"})),
    )
    .await;
    let pid = p["id"].as_str().unwrap();
    let conns = format!("/v1/tenants/{tid}/connections");
    let catalog = json!({"name": "Partner lake", "kind": "iceberg_rest", "host": "catalog.example.org", "port": 443,
                         "path": "/api/catalog", "oauth_scope": "PRINCIPAL_ROLE:ALL", "database_name": "research",
                         "username": "", "password": "a-token"});

    // A catalog may use a bearer token (no client id); path and scope are kept.
    let (st, c) = call(&e.s, "POST", &conns, Some(&admin), Some(catalog.clone())).await;
    assert_eq!(st, StatusCode::CREATED, "{c}");
    assert_eq!(
        (
            c["path"].as_str(),
            c["oauth_scope"].as_str(),
            c["username"].as_str()
        ),
        (Some("/api/catalog"), Some("PRINCIPAL_ROLE:ALL"), Some(""))
    );
    assert!(!c.to_string().contains("a-token"));

    // Databases still need a user, and have no path or scope.
    for (field, value) in [
        ("username", json!("")),
        ("path", json!("/x")),
        ("oauth_scope", json!("s")),
    ] {
        let mut db = json!({"name": format!("db {field}"), "kind": "postgres", "host": "db.example.org", "port": 5432,
                            "database_name": "d", "username": "u", "password": "p"});
        db[field] = value;
        assert_eq!(
            call(&e.s, "POST", &conns, Some(&admin), Some(db)).await.0,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{field}"
        );
    }
    // A path must be a plain URL path.
    for path in ["api/catalog", "/a?b=c", "/a b", "/a#x"] {
        let mut bad = catalog.clone();
        bad["name"] = json!(format!("bad {path}"));
        bad["path"] = json!(path);
        assert_eq!(
            call(&e.s, "POST", &conns, Some(&admin), Some(bad)).await.0,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{path}"
        );
    }

    // Catalog tables are imported whole.
    let imports = format!("/v1/tenants/{tid}/projects/{pid}/imports");
    let (st, v) = call(&e.s, "POST", &imports, Some(&admin),
        Some(json!({"connection_id": c["id"], "schema": "registry.public", "table": "students", "mode": "incremental", "cursor_column": "id"}))).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{v}");

    // EN-2.2: folders in object storage. GCS takes a service account key (about
    // 2.4 kB) and no user; folder tables are imported whole too.
    let key = format!(
        "{{\"type\":\"service_account\",\"private_key\":\"{}\"}}",
        "k".repeat(2300)
    );
    let (st, g) = call(&e.s, "POST", &conns, Some(&admin), Some(json!({"name": "Lab bucket", "kind": "gcs_files", "host": "storage.googleapis.com",
        "port": 443, "path": "/curated", "database_name": "uni-lab", "username": "", "password": key}))).await;
    assert_eq!(st, StatusCode::CREATED, "{g}");
    assert!(!g.to_string().contains("service_account"));
    // EN-2.3: Snowflake needs a warehouse; others may not have one.
    let sf = |wh: &str| {
        json!({"name": format!("SF {wh}"), "kind": "snowflake", "host": "uni.snowflakecomputing.com", "port": 443,
        "database_name": "RESEARCH", "username": "LOADER", "password": "pat", "warehouse": wh, "role_name": "READER"})
    };
    assert_eq!(
        call(&e.s, "POST", &conns, Some(&admin), Some(sf("")))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (st, c) = call(&e.s, "POST", &conns, Some(&admin), Some(sf("WH_XS"))).await;
    assert_eq!(
        (st, c["warehouse"].as_str(), c["role_name"].as_str()),
        (StatusCode::CREATED, Some("WH_XS"), Some("READER")),
        "{c}"
    );
    // KI-044: an encrypted key (`openssl pkcs8 -topk8 -v2 aes-256-cbc`, a test key)
    // is decrypted with its passphrase on the way in; the passphrase is not kept.
    let encrypted = include_str!("fixtures/snowflake_key_encrypted.pem");
    let sf_key = |name: &str, pass: &str| {
        json!({"name": name, "kind": "snowflake", "host": "uni.snowflakecomputing.com", "port": 443,
        "database_name": "RESEARCH", "username": "LOADER", "password": encrypted, "key_passphrase": pass, "warehouse": "WH_XS"})
    };
    let (st, v) = call(
        &e.s,
        "POST",
        &conns,
        Some(&admin),
        Some(sf_key("SF key", "wrong")),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    assert!(v.to_string().contains("passphrase"), "{v}");
    let (st, v) = call(
        &e.s,
        "POST",
        &conns,
        Some(&admin),
        Some(sf_key("SF key", "snowflake-pass")),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{v}");
    assert!(!v.to_string().contains("PRIVATE KEY") && !v.to_string().contains("snowflake-pass"));
    let mut pg_pass = sf_key("pg pass", "x");
    pg_pass["kind"] = json!("postgres");
    assert_eq!(
        call(&e.s, "POST", &conns, Some(&admin), Some(pg_pass))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let pg_with_wh = json!({"name": "pg wh", "kind": "postgres", "host": "db.example.org", "port": 5432, "database_name": "d", "username": "u", "password": "p", "warehouse": "WH"});
    assert_eq!(
        call(&e.s, "POST", &conns, Some(&admin), Some(pg_with_wh))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // EN-2.4: Databricks needs a SQL warehouse id, the user (a client id) is optional;
    // BigQuery has no user and is reached only at its Google host.
    let dbx = json!({"name": "Lakehouse", "kind": "databricks", "host": "adb-1.azuredatabricks.net", "port": 443,
        "database_name": "main", "username": "", "password": "dapi-1", "warehouse": "abc123"});
    assert_eq!(
        call(&e.s, "POST", &conns, Some(&admin), Some(dbx.clone()))
            .await
            .0,
        StatusCode::CREATED
    );
    let mut no_wh = dbx;
    no_wh["name"] = json!("Lakehouse 2");
    no_wh["warehouse"] = json!("");
    assert_eq!(
        call(&e.s, "POST", &conns, Some(&admin), Some(no_wh))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let bq = |host: &str| {
        json!({"name": format!("BQ {host}"), "kind": "bigquery", "host": host, "port": 443,
        "database_name": "uni-research", "username": "", "password": "{\"type\":\"service_account\"}"})
    };
    assert_eq!(
        call(
            &e.s,
            "POST",
            &conns,
            Some(&admin),
            Some(bq("bigquery.googleapis.com"))
        )
        .await
        .0,
        StatusCode::CREATED
    );
    assert_eq!(
        call(
            &e.s,
            "POST",
            &conns,
            Some(&admin),
            Some(bq("evil.example.org"))
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (st, s3) = call(&e.s, "POST", &conns, Some(&admin), Some(json!({"name": "S3 lake", "kind": "s3_files", "host": "s3.eu-west-1.amazonaws.com",
        "port": 443, "path": "/data", "database_name": "lake", "username": "AKIA1", "password": "secret"}))).await;
    assert_eq!(st, StatusCode::CREATED, "{s3}");
    let (st, v) = call(&e.s, "POST", &imports, Some(&admin),
        Some(json!({"connection_id": s3["id"], "schema": "delta", "table": "events", "mode": "incremental", "cursor_column": "id"}))).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
}
