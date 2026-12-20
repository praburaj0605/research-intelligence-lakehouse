//! US-6.3: read-only SQL over a project's tables through the API.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{call, dev_auth};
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
    let s = s.with_lake(Some(lake.clone()));
    Env {
        s,
        t,
        lake,
        _dir: dir,
    }
}

/// Personal tenant + project for `sub`: (token, tenant, project).
async fn project(s: &AppState, sub: &str) -> (String, String, String) {
    let tok = token(sub);
    let (_, me) = call(s, "GET", "/v1/me", Some(&tok), None).await;
    let tid = me["personal_tenant_id"].as_str().unwrap().to_string();
    let (_, ws) = call(
        s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&tok),
        None,
    )
    .await;
    let wid = ws[0]["id"].as_str().unwrap();
    let (_, p) = call(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        Some(&tok),
        Some(json!({"title":"Study"})),
    )
    .await;
    (tok, tid, p["id"].as_str().unwrap().to_string())
}

/// Upload a file over HTTP and run all jobs (ingest, profile, table).
async fn upload(e: &Env, tok: &str, tid: &str, pid: &str, name: &str, content: &[u8]) {
    let (_, sess) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(tok),
        Some(json!({"file_name": name, "size": content.len()})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"))
        .header("authorization", format!("Bearer {tok}"))
        .header("content-type", "application/octet-stream")
        .body(Body::from(content.to_vec()))
        .unwrap();
    assert!(
        rdl_api::app(e.s.clone())
            .oneshot(req)
            .await
            .unwrap()
            .status()
            .is_success()
    );
    let (st, _) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(tok),
        None,
    )
    .await;
    assert!(st.is_success());
    let mut w = rdl_jobs::Worker::new(e.t.worker.clone(), rdl_jobs::WorkerConfig::new("q"));
    rdl_ingest::register_with(
        &mut w,
        e.s.storage.clone(),
        std::sync::Arc::new(rdl_ingest::scan::DisabledScanner),
        rdl_ingest::IngestOptions { tables: true },
    );
    rdl_lake::job::register(&mut w, e.s.storage.clone(), e.lake.clone());
    while w.run_once().await.unwrap().is_some() {}
}

async fn query(e: &Env, tok: &str, tid: &str, pid: &str, sql: &str) -> (StatusCode, Value) {
    call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query"),
        Some(tok),
        Some(json!({ "sql": sql })),
    )
    .await
}

const VISITS: &[u8] = b"student,school,score\ns1,North,71.5\ns2,North,88\ns3,South,64.25\n";

#[tokio::test]
async fn members_query_their_projects_tables_by_alias() {
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "qa").await;
    upload(&e, &tok, &tid, &pid, "Student Visits.csv", VISITS).await;
    upload(
        &e,
        &tok,
        &tid,
        &pid,
        "student-visits.csv",
        b"student,flag\ns1,true\n",
    )
    .await;
    let (_, tables) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        Some(&tok),
        None,
    )
    .await;
    let mut aliases: Vec<&str> = tables
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["alias"].as_str().unwrap())
        .collect();
    aliases.sort();
    assert_eq!(
        aliases,
        ["student_visits", "student_visits_2"],
        "aliases unique per project"
    );

    let (st, r) = query(&e, &tok, &tid, &pid, "SELECT school, count(*) AS n, avg(score) AS mean FROM student_visits GROUP BY school ORDER BY school").await;
    assert_eq!(st, StatusCode::OK, "{r}");
    assert_eq!(r["columns"][0]["name"], "school");
    assert_eq!(
        r["rows"],
        json!([["North", "2", 79.75], ["South", "1", 64.25]])
    );
    assert_eq!(r["row_count"], 2);
    assert_eq!(r["truncated"], false);
    let (st, r) = query(
        &e,
        &tok,
        &tid,
        &pid,
        "SELECT v.student FROM student_visits v JOIN student_visits_2 f ON v.student = f.student",
    )
    .await;
    assert_eq!((st, r["rows"].clone()), (StatusCode::OK, json!([["s1"]])));

    // Audited with the SQL hash, never the result data.
    let (_, audit) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&tok),
        None,
    )
    .await;
    let runs: Vec<&Value> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["action"] == "query.run")
        .collect();
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0]["outcome"], "success");
    assert_eq!(
        runs[0]["metadata"]["sql_sha256"].as_str().unwrap().len(),
        64
    );
    assert!(
        !audit.to_string().contains("North"),
        "no result data in the audit log"
    );
}

#[tokio::test]
async fn another_tenant_cannot_reach_the_tables() {
    let e = env().await;
    let (ta, tida, pida) = project(&e.s, "qb-alice").await;
    upload(&e, &ta, &tida, &pida, "visits.csv", VISITS).await;
    let (tb, tidb, pidb) = project(&e.s, "qb-bob").await;
    // Bob can't even address Alice's project.
    assert_eq!(
        query(&e, &tb, &tida, &pida, "SELECT * FROM visits").await.0,
        StatusCode::NOT_FOUND
    );
    // In his own project the name means nothing, and the catalog name is unknown.
    let (_, t) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tida}/projects/{pida}/tables"),
        Some(&ta),
        None,
    )
    .await;
    let catalog_name = format!(
        "{}.{}",
        t[0]["catalog_namespace"].as_str().unwrap(),
        t[0]["table_name"].as_str().unwrap()
    );
    for sql in [
        "SELECT * FROM visits".to_string(),
        format!("SELECT * FROM {catalog_name}"),
    ] {
        let (st, r) = query(&e, &tb, &tidb, &pidb, &sql).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{sql}: {r}");
        assert_eq!(r["error"]["code"], "query_rejected");
        assert!(!r.to_string().contains("North"));
    }
}

#[tokio::test]
async fn writes_are_forbidden_and_recorded_as_security_events() {
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "qc").await;
    upload(&e, &tok, &tid, &pid, "visits.csv", VISITS).await;
    for sql in [
        "DELETE FROM visits",
        "SELECT 1; DROP TABLE visits",
        "CREATE TABLE x AS SELECT 1",
    ] {
        let (st, r) = query(&e, &tok, &tid, &pid, sql).await;
        assert_eq!(
            (st, r["error"]["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("query_forbidden")),
            "{sql}"
        );
    }
    let (st, r) = query(&e, &tok, &tid, &pid, "SELEC 1").await;
    assert_eq!(
        (st, r["error"]["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("query_rejected"))
    );
    let kinds: Vec<(String,)> =
        sqlx::query_as("SELECT kind FROM security_events WHERE action = 'query.run'")
            .fetch_all(e.t.security.pool())
            .await
            .unwrap();
    assert_eq!(
        kinds.len(),
        3,
        "one per forbidden statement, none for a typo"
    );
    assert!(kinds.iter().all(|k| k.0 == "query.policy_violation"));
    let (_, audit) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&tok),
        None,
    )
    .await;
    let failed = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["action"] == "query.run" && a["outcome"] == "failure")
        .count();
    assert_eq!(failed, 4);
    // The table is unchanged.
    let (_, r) = query(&e, &tok, &tid, &pid, "SELECT count(*) FROM visits").await;
    assert_eq!(r["rows"], json!([["3"]]));
}

#[tokio::test]
async fn auditors_cannot_query_and_disabled_lakes_say_so() {
    let e = env().await;
    let (ta, tid, pid) = project(&e.s, "qd-admin").await;
    let tr = token("qd-auditor");
    call(&e.s, "GET", "/v1/me", Some(&tr), None).await;
    let (st, _) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&ta),
        Some(json!({"email":"qd-auditor@example.org","role":"auditor"})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    call(&e.s, "GET", "/v1/me", Some(&tr), None).await; // accepts the invitation
    assert_eq!(
        query(&e, &tr, &tid, &pid, "SELECT 1").await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        query(&e, &ta, &tid, &pid, "SELECT 1").await.0,
        StatusCode::OK
    );

    let no_lake = e.s.clone().with_lake(None);
    let (st, r) = call(
        &no_lake,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query"),
        Some(&ta),
        Some(json!({"sql":"SELECT 1"})),
    )
    .await;
    assert_eq!(
        (st, r["error"]["code"].as_str()),
        (StatusCode::SERVICE_UNAVAILABLE, Some("query_unavailable"))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn limits_apply_per_query_and_per_tenant() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let dir = tempfile::tempdir().unwrap();
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.path().to_path_buf(),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let mut settings = (*s.settings).clone();
    settings.query.max_rows = 2;
    settings.query.timeout_secs = 1;
    settings.query.max_concurrent_per_tenant = 1;
    let s = AppState::new(t.db.clone(), settings)
        .unwrap()
        .with_lake(Some(lake.clone()));
    let e = Env {
        s,
        t,
        lake,
        _dir: dir,
    };
    let (tok, tid, pid) = project(&e.s, "qe").await;
    let (st, r) = query(&e, &tok, &tid, &pid, "SELECT * FROM generate_series(1, 10)").await;
    assert_eq!(
        (st, r["row_count"].clone(), r["truncated"].clone()),
        (StatusCode::OK, json!(2), json!(true))
    );
    // Two at once with a limit of one: the second is refused while the first runs.
    let heavy = "SELECT sum(v) FROM generate_series(1, 5000000000) AS t(v)";
    let (a, b) = tokio::join!(query(&e, &tok, &tid, &pid, heavy), async {
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        query(&e, &tok, &tid, &pid, "SELECT 1").await
    });
    assert_eq!(
        (a.0, a.1["error"]["code"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("query_timeout"))
    );
    assert_eq!(
        (b.0, b.1["error"]["code"].as_str()),
        (StatusCode::TOO_MANY_REQUESTS, Some("query_concurrency"))
    );
    assert_eq!(
        query(&e, &tok, &tid, &pid, "SELECT 1").await.0,
        StatusCode::OK,
        "slot released"
    );
}

/// Upload `content` as a new version of table `table_id`.
async fn append(
    e: &Env,
    tok: &str,
    tid: &str,
    pid: &str,
    table_id: &str,
    name: &str,
    content: &[u8],
) -> StatusCode {
    let (st, sess) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(tok),
        Some(json!({"file_name": name, "size": content.len(), "append_to_table_id": table_id})),
    )
    .await;
    if !st.is_success() {
        return st;
    }
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"))
        .header("authorization", format!("Bearer {tok}"))
        .header("content-type", "application/octet-stream")
        .body(Body::from(content.to_vec()))
        .unwrap();
    rdl_api::app(e.s.clone()).oneshot(req).await.unwrap();
    call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(tok),
        None,
    )
    .await;
    let mut w = rdl_jobs::Worker::new(e.t.worker.clone(), rdl_jobs::WorkerConfig::new("q"));
    rdl_ingest::register_with(
        &mut w,
        e.s.storage.clone(),
        std::sync::Arc::new(rdl_ingest::scan::DisabledScanner),
        rdl_ingest::IngestOptions { tables: true },
    );
    rdl_lake::job::register(&mut w, e.s.storage.clone(), e.lake.clone());
    while w.run_once().await.unwrap().is_some() {}
    StatusCode::OK
}

#[tokio::test]
async fn versions_are_listed_and_queries_can_be_pinned_to_them() {
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "qv").await;
    upload(&e, &tok, &tid, &pid, "visits.csv", VISITS).await;
    let (_, tables) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        Some(&tok),
        None,
    )
    .await;
    let table_id = tables[0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        append(
            &e,
            &tok,
            &tid,
            &pid,
            &table_id,
            "wave2.csv",
            b"student,school,score,grade\ns4,East,90,A\n"
        )
        .await,
        StatusCode::OK
    );

    let (st, versions) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/tables/{table_id}/versions"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{versions}");
    assert_eq!(versions.as_array().unwrap().len(), 2);
    assert_eq!(versions[0]["version"], 2);
    assert_eq!(versions[0]["added_columns"], json!(["grade"]));
    let v1 = versions[1]["snapshot_id"].as_str().unwrap().to_string();

    let (_, now) = query(&e, &tok, &tid, &pid, "SELECT count(*) FROM visits").await;
    assert_eq!(now["rows"], json!([["4"]]));
    let (st, then) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query"),
        Some(&tok),
        Some(json!({"sql": "SELECT count(*) FROM visits", "snapshots": {"visits": v1}})),
    )
    .await;
    assert_eq!(
        (st, then["rows"].clone()),
        (StatusCode::OK, json!([["3"]])),
        "{then}"
    );
    assert_eq!(
        then["snapshots"]["visits"],
        v1.as_str(),
        "the response names the snapshot it read"
    );

    // Pins must name a real version of a table in this project.
    for (pin, why) in [
        (json!({"visits": "123"}), "not a version"),
        (json!({"nope": v1}), "no such table"),
        (json!({"visits": "x"}), "not an id"),
    ] {
        let (st, r) = call(
            &e.s,
            "POST",
            &format!("/v1/tenants/{tid}/projects/{pid}/query"),
            Some(&tok),
            Some(json!({"sql": "SELECT 1", "snapshots": pin})),
        )
        .await;
        assert_eq!(
            (st, r["error"]["code"].as_str()),
            (StatusCode::BAD_REQUEST, Some("query_rejected")),
            "{why}"
        );
    }
    // The audit trail records the exact snapshots of every run.
    let (_, audit) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&tok),
        None,
    )
    .await;
    let pinned = audit["events"].as_array().unwrap().iter().find(|a| {
        a["action"] == "query.run" && a["metadata"]["snapshots"]["visits"] == v1.as_str()
    });
    assert!(pinned.is_some(), "{audit}");

    // Another tenant can neither list the versions nor append to the table.
    let (tb, tidb, pidb) = project(&e.s, "qv-bob").await;
    assert_eq!(
        call(
            &e.s,
            "GET",
            &format!("/v1/tenants/{tid}/tables/{table_id}/versions"),
            Some(&tb),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        append(&e, &tb, &tidb, &pidb, &table_id, "x.csv", b"a\n1\n").await,
        StatusCode::NOT_FOUND
    );
}

/// Run every queued job, including background query runs.
async fn work(e: &Env) {
    let mut w = rdl_jobs::Worker::new(e.t.worker.clone(), rdl_jobs::WorkerConfig::new("runs"));
    rdl_ingest::register_with(
        &mut w,
        e.s.storage.clone(),
        std::sync::Arc::new(rdl_ingest::scan::DisabledScanner),
        rdl_ingest::IngestOptions { tables: true },
    );
    rdl_lake::job::register(&mut w, e.s.storage.clone(), e.lake.clone());
    rdl_lake::runs::register(
        &mut w,
        e.s.storage.clone(),
        e.lake.clone(),
        e.s.settings.query.job_limits(),
    );
    while w.run_once().await.unwrap().is_some() {}
}

#[tokio::test]
async fn background_runs_store_page_and_export_results() {
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "qr").await;
    upload(&e, &tok, &tid, &pid, "visits.csv", VISITS).await;
    let (st, run) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query-runs"),
        Some(&tok),
        Some(json!({"sql": "SELECT student, score FROM visits ORDER BY student"})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{run}");
    assert_eq!(run["status"], "queued");
    let rid = run["id"].as_str().unwrap().to_string();
    // Results aren't there until the worker ran it.
    assert_eq!(
        call(
            &e.s,
            "GET",
            &format!("/v1/tenants/{tid}/query-runs/{rid}/results"),
            Some(&tok),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    work(&e).await;
    let (_, run) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/query-runs/{rid}"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(
        (run["status"].as_str(), run["row_count"].as_i64()),
        (Some("succeeded"), Some(3)),
        "{run}"
    );
    assert!(run["result_bytes"].as_i64().unwrap() > 0);
    assert!(
        run.get("result_key").is_none(),
        "storage keys stay internal"
    );

    let (st, page) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/query-runs/{rid}/results?offset=1&limit=1"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{page}");
    assert_eq!(page["rows"], json!([["s2", 88.0]]));
    assert_eq!(
        (
            page["total_rows"].as_i64(),
            page["columns"][0]["name"].as_str()
        ),
        (Some(3), Some("student"))
    );

    let req = Request::builder()
        .uri(format!("/v1/tenants/{tid}/query-runs/{rid}/results.csv"))
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let res = rdl_api::app(e.s.clone()).oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert!(
        res.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .contains("attachment")
    );
    let body = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap()
        .to_bytes();
    assert_eq!(
        std::str::from_utf8(&body).unwrap(),
        "student,score\ns1,71.5\ns2,88.0\ns3,64.25\n"
    );
    let (_, audit) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&tok),
        None,
    )
    .await;
    assert!(
        audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["action"] == "query.export"),
        "exports are audited"
    );
    // The background run's outcome is audited too (US-10.2).
    assert!(
        audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["action"] == "query.complete"
                && a["outcome"] == "success"
                && a["resource_id"] == json!(rid)),
        "{audit}"
    );

    // Another tenant sees none of it.
    let (tb, tidb, _) = project(&e.s, "qr-bob").await;
    for uri in [
        format!("/v1/tenants/{tid}/query-runs/{rid}"),
        format!("/v1/tenants/{tid}/query-runs/{rid}/results"),
        format!("/v1/tenants/{tidb}/query-runs/{rid}"),
    ] {
        assert_eq!(
            call(&e.s, "GET", &uri, Some(&tb), None).await.0,
            StatusCode::NOT_FOUND,
            "{uri}"
        );
    }
}

#[tokio::test]
async fn history_failures_cancellation_explain_and_preview() {
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "qh").await;
    upload(&e, &tok, &tid, &pid, "visits.csv", VISITS).await;
    query(&e, &tok, &tid, &pid, "SELECT 1").await;
    // A forbidden statement is refused before it is queued.
    let (st, _) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query-runs"),
        Some(&tok),
        Some(json!({"sql": "DROP TABLE visits"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // A run that fails during execution records why.
    let (_, bad) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query-runs"),
        Some(&tok),
        Some(json!({"sql": "SELECT nope FROM visits"})),
    )
    .await;
    work(&e).await;
    let (_, bad) = call(
        &e.s,
        "GET",
        &format!(
            "/v1/tenants/{tid}/query-runs/{}",
            bad["id"].as_str().unwrap()
        ),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(
        (bad["status"].as_str(), bad["error_code"].as_str()),
        (Some("failed"), Some("query_rejected")),
        "{bad}"
    );
    // A queued run can be cancelled; it never runs.
    let (_, q) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query-runs"),
        Some(&tok),
        Some(json!({"sql": "SELECT * FROM visits"})),
    )
    .await;
    let (st, c) = call(
        &e.s,
        "POST",
        &format!(
            "/v1/tenants/{tid}/query-runs/{}/cancel",
            q["id"].as_str().unwrap()
        ),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(
        (st, c["status"].as_str()),
        (StatusCode::OK, Some("cancelled")),
        "{c}"
    );
    work(&e).await;
    let (_, c) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/query-runs/{}", q["id"].as_str().unwrap()),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(c["status"], "cancelled");

    let (_, hist) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/query-runs"),
        Some(&tok),
        None,
    )
    .await;
    let modes: Vec<(&str, &str)> = hist
        .as_array()
        .unwrap()
        .iter()
        .map(|r| (r["mode"].as_str().unwrap(), r["status"].as_str().unwrap()))
        .collect();
    assert_eq!(
        modes,
        [
            ("job", "cancelled"),
            ("job", "failed"),
            ("interactive", "succeeded")
        ],
        "{hist}"
    );
    assert_eq!(hist[2]["sql_text"], "SELECT 1");

    let (st, ex) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query/explain"),
        Some(&tok),
        Some(json!({"sql": "SELECT school, count(*) FROM visits GROUP BY school"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ex}");
    let plan = ex["plan"].as_str().unwrap();
    assert!(
        plan.contains("logical_plan")
            && plan.contains("physical_plan")
            && plan.contains("Aggregate"),
        "{plan}"
    );
    let (_, tables) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        Some(&tok),
        None,
    )
    .await;
    let (st, pv) = call(
        &e.s,
        "GET",
        &format!(
            "/v1/tenants/{tid}/tables/{}/preview?limit=2",
            tables[0]["id"].as_str().unwrap()
        ),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(
        (st, pv["row_count"].as_i64()),
        (StatusCode::OK, Some(2)),
        "{pv}"
    );
}

#[tokio::test]
async fn tenant_admins_set_quotas_that_are_enforced() {
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "qq").await;
    upload(&e, &tok, &tid, &pid, "visits.csv", VISITS).await;
    let (st, q) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/quotas"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(
        (st, q["allow_export"].clone(), q["queries_per_day"].clone()),
        (StatusCode::OK, json!(true), json!(null))
    );
    // Researchers may read but not change quotas.
    let tr = token("qq-res");
    call(&e.s, "GET", "/v1/me", Some(&tr), None).await;
    call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&tok),
        Some(json!({"email":"qq-res@example.org","role":"researcher"})),
    )
    .await;
    call(&e.s, "GET", "/v1/me", Some(&tr), None).await;
    let body = json!({"queries_per_day": 3, "max_concurrent_queries": null, "max_interactive_rows": 1, "max_job_rows": null, "query_memory_mb": null, "allow_export": false});
    assert_eq!(
        call(
            &e.s,
            "PUT",
            &format!("/v1/tenants/{tid}/quotas"),
            Some(&tr),
            Some(body.clone())
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (st, q) = call(
        &e.s,
        "PUT",
        &format!("/v1/tenants/{tid}/quotas"),
        Some(&tok),
        Some(body),
    )
    .await;
    assert_eq!(
        (st, q["queries_per_day"].clone()),
        (StatusCode::OK, json!(3)),
        "{q}"
    );

    // Row cap: the tenant's 1 row is stricter than the platform's.
    let (_, r) = query(&e, &tok, &tid, &pid, "SELECT * FROM visits").await;
    assert_eq!(
        (r["row_count"].clone(), r["truncated"].clone()),
        (json!(1), json!(true))
    );
    // Export disabled.
    let (_, run) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query-runs"),
        Some(&tok),
        Some(json!({"sql":"SELECT 1"})),
    )
    .await;
    work(&e).await;
    let (st, r) = call(
        &e.s,
        "GET",
        &format!(
            "/v1/tenants/{tid}/query-runs/{}/results.csv",
            run["id"].as_str().unwrap()
        ),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(
        (st, r["error"]["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("export_disabled"))
    );
    // Daily quota: 2 runs so far today; the third is allowed, the fourth not.
    assert_eq!(
        query(&e, &tok, &tid, &pid, "SELECT 1").await.0,
        StatusCode::OK
    );
    let (st, r) = query(&e, &tok, &tid, &pid, "SELECT 1").await;
    assert_eq!(
        (st, r["error"]["code"].as_str()),
        (StatusCode::TOO_MANY_REQUESTS, Some("quota_exceeded"))
    );
    let (st, _) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query-runs"),
        Some(&tok),
        Some(json!({"sql":"SELECT 1"})),
    )
    .await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    let (_, audit) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&tok),
        None,
    )
    .await;
    assert!(
        audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["action"] == "tenant_quotas.update")
    );
}

#[tokio::test]
async fn many_tables_do_not_overflow_the_audit_record() {
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "qm").await;
    // 120 tables: the snapshot map alone is several KB.
    for i in 0..120 {
        upload(
            &e,
            &tok,
            &tid,
            &pid,
            &format!("wave_{i:03}_with_a_long_descriptive_name.csv"),
            b"a\n1\n",
        )
        .await;
    }
    let (st, r) = query(
        &e,
        &tok,
        &tid,
        &pid,
        "SELECT count(*) FROM wave_000_with_a_long_descriptive_name",
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{r}");
    assert_eq!(
        r["snapshots"].as_object().unwrap().len(),
        120,
        "the response still names every snapshot"
    );
    let (_, audit) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&tok),
        None,
    )
    .await;
    let run = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["action"] == "query.run")
        .unwrap();
    assert_eq!(run["metadata"]["snapshots"]["count"], 120);
}

#[tokio::test]
async fn datasets_are_searchable_and_metadata_is_editable() {
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "qs").await;
    upload(&e, &tok, &tid, &pid, "Student Visits 2024.csv", VISITS).await;
    upload(
        &e,
        &tok,
        &tid,
        &pid,
        "budget.csv",
        b"department,amount\nmaths,100\n",
    )
    .await;
    let search = |q: &str| {
        format!(
            "/v1/tenants/{tid}/datasets/search?q={}",
            q.replace(' ', "%20")
        )
    };
    // By title words (prefix), by column name, nothing for unrelated words.
    let (st, hits) = call(&e.s, "GET", &search("stud vis"), Some(&tok), None).await;
    assert_eq!(st, StatusCode::OK, "{hits}");
    assert_eq!(hits.as_array().unwrap().len(), 1);
    assert_eq!(hits[0]["title"], "Student Visits 2024.csv");
    assert_eq!(hits[0]["alias"], "student_visits_2024");
    let (_, hits) = call(&e.s, "GET", &search("score"), Some(&tok), None).await;
    assert_eq!(
        (
            hits.as_array().unwrap().len(),
            hits[0]["matched_columns"].clone()
        ),
        (1, json!(["score"]))
    );
    let (_, hits) = call(&e.s, "GET", &search("department"), Some(&tok), None).await;
    assert_eq!(hits[0]["alias"], "budget");
    assert_eq!(
        call(&e.s, "GET", &search("zebra"), Some(&tok), None)
            .await
            .1,
        json!([])
    );
    assert_eq!(
        call(&e.s, "GET", &search("'); DROP --"), Some(&tok), None)
            .await
            .1,
        json!([]),
        "operators are stripped"
    );

    // Edit title, description, tags and SQL name; the search follows.
    let tid_budget = hits[0]["table_id"].as_str().unwrap().to_string();
    let (st, t) = call(&e.s, "PATCH", &format!("/v1/tenants/{tid}/tables/{tid_budget}"), Some(&tok),
        Some(json!({"title": "School budgets", "description": "Per-department spending", "tags": ["Finance", "finance", " 2024 "], "alias": "budgets"}))).await;
    assert_eq!(st, StatusCode::OK, "{t}");
    assert_eq!(
        (t["alias"].as_str(), t["tags"].clone()),
        (Some("budgets"), json!(["2024", "finance"]))
    );
    let (_, hits) = call(&e.s, "GET", &search("finance spending"), Some(&tok), None).await;
    assert_eq!(hits[0]["title"], "School budgets");
    assert_eq!(
        query(&e, &tok, &tid, &pid, "SELECT count(*) FROM budgets")
            .await
            .0,
        StatusCode::OK,
        "the new SQL name works"
    );
    // Bad and duplicate SQL names are refused.
    for (alias, code) in [
        ("Bad-Name", StatusCode::UNPROCESSABLE_ENTITY),
        ("select", StatusCode::UNPROCESSABLE_ENTITY),
        ("student_visits_2024", StatusCode::CONFLICT),
    ] {
        let (st, _) = call(
            &e.s,
            "PATCH",
            &format!("/v1/tenants/{tid}/tables/{tid_budget}"),
            Some(&tok),
            Some(json!({"alias": alias})),
        )
        .await;
        assert_eq!(st, code, "{alias}");
    }
    // Other tenants find nothing and cannot edit.
    let (tb, tidb, _) = project(&e.s, "qs-bob").await;
    assert_eq!(
        call(
            &e.s,
            "GET",
            &format!("/v1/tenants/{tidb}/datasets/search?q=budgets"),
            Some(&tb),
            None
        )
        .await
        .1,
        json!([])
    );
    assert_eq!(
        call(&e.s, "GET", &search("budgets"), Some(&tb), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &e.s,
            "PATCH",
            &format!("/v1/tenants/{tidb}/tables/{tid_budget}"),
            Some(&tb),
            Some(json!({"title": "x"}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn fair_share_and_project_budgets_limit_queries_and_usage_alerts_at_80_percent() {
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "bg").await;
    let pool = e.t.admin.pool();
    let seed = |n: i64, project: String, actor_sub: &'static str| {
        let tid = tid.clone();
        async move {
            sqlx::query(
                "INSERT INTO query_runs (id, tenant_id, project_id, actor_id, mode, sql_text, sql_sha256, status)
                 SELECT gen_random_uuid(), $1::uuid, $2::uuid, u.id, 'interactive', 'SELECT 1', repeat('0', 64), 'succeeded'
                   FROM users u, generate_series(1, $3) WHERE u.email = $4",
            )
            .bind(&tid)
            .bind(&project)
            .bind(n as i32)
            .bind(format!("{actor_sub}@example.org"))
            .execute(pool)
            .await
            .unwrap();
        }
    };
    let (u, _) = (format!("/v1/tenants/{tid}/usage"), 0);
    let share = format!("/v1/tenants/{tid}/fair-share");
    let budget = format!("/v1/tenants/{tid}/projects/{pid}/budget");

    // Nothing set: a query runs and usage reports no limit and no alert.
    let (st, _) = query(&e, &tok, &tid, &pid, "SELECT 1").await;
    assert_eq!(st, StatusCode::OK);
    let (st, us) = call(&e.s, "GET", &u, Some(&tok), None).await;
    assert_eq!(st, StatusCode::OK, "{us}");
    assert_eq!(
        (
            us["queries"].clone(),
            us["alert"].clone(),
            us["limit"].clone()
        ),
        (json!(1), json!(false), json!(null))
    );

    // A person's limit cannot exceed the organisation's own.
    call(&e.s, "PUT", &format!("/v1/tenants/{tid}/quotas"), Some(&tok),
        Some(json!({"queries_per_day": 10, "max_concurrent_queries": null, "max_interactive_rows": null, "max_job_rows": null, "query_memory_mb": null, "allow_export": true}))).await;
    let (st, _) = call(
        &e.s,
        "PUT",
        &share,
        Some(&tok),
        Some(json!({"queries_per_day": 11})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let (st, _) = call(
        &e.s,
        "PUT",
        &share,
        Some(&tok),
        Some(json!({"queries_per_day": 5})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    // 4 of the person's 5 (1 real + 3 seeded): 80 percent of the organisation's 10 is 8.
    seed(3, pid.clone(), "bg").await;
    let (st, _) = query(&e, &tok, &tid, &pid, "SELECT 1").await; // the 5th
    assert_eq!(st, StatusCode::OK);
    let (st, r) = query(&e, &tok, &tid, &pid, "SELECT 1").await; // the 6th
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{r}");
    assert!(r.to_string().contains("You have used your 5"));

    // Usage: 5 of 10 is 50 percent; the person is at 100 percent of their share.
    let (_, us) = call(&e.s, "GET", &u, Some(&tok), None).await;
    assert_eq!(
        (
            us["queries"].clone(),
            us["percent"].clone(),
            us["alert"].clone()
        ),
        (json!(5), json!(50), json!(false))
    );
    assert_eq!(
        (
            us["users"][0]["limit"].clone(),
            us["users"][0]["alert"].clone()
        ),
        (json!(5), json!(true))
    );

    // A researcher who is not a project owner can change neither.
    let tr = token("bg-res");
    call(&e.s, "GET", "/v1/me", Some(&tr), None).await;
    call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&tok),
        Some(json!({"email":"bg-res@example.org","role":"researcher"})),
    )
    .await;
    call(&e.s, "GET", "/v1/me", Some(&tr), None).await;
    let (st, _) = call(
        &e.s,
        "PUT",
        &share,
        Some(&tr),
        Some(json!({"queries_per_day": 2})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(
        &e.s,
        "PUT",
        &budget,
        Some(&tr),
        Some(json!({"queries_per_day": 2})),
    )
    .await;
    assert!(
        st == StatusCode::FORBIDDEN || st == StatusCode::NOT_FOUND,
        "{st}"
    );
    // Lifting the share leaves the project budget.
    call(
        &e.s,
        "PUT",
        &share,
        Some(&tok),
        Some(json!({"queries_per_day": null})),
    )
    .await;
    let (st, _) = call(
        &e.s,
        "PUT",
        &budget,
        Some(&tok),
        Some(json!({"queries_per_day": 6})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = query(&e, &tok, &tid, &pid, "SELECT 1").await; // the 6th in the project
    assert_eq!(st, StatusCode::OK);
    let (st, r) = query(&e, &tok, &tid, &pid, "SELECT 1").await;
    assert_eq!(st, StatusCode::TOO_MANY_REQUESTS, "{r}");
    assert!(r.to_string().contains("This project has used its 6"));
    let (_, us) = call(&e.s, "GET", &u, Some(&tok), None).await;
    assert_eq!(
        (
            us["projects"][0]["limit"].clone(),
            us["projects"][0]["alert"].clone()
        ),
        (json!(6), json!(true))
    );
    assert_eq!(
        (us["queries"].clone(), us["alert"].clone()),
        (json!(6), json!(false)),
        "6 of 10 is below 80 percent"
    );
    seed(2, pid.clone(), "bg").await;
    let (_, us) = call(&e.s, "GET", &u, Some(&tok), None).await;
    assert_eq!(
        (us["percent"].clone(), us["alert"].clone()),
        (json!(80), json!(true)),
        "8 of 10 alerts"
    );
    // Counts are per person and per project: other people's and other projects'
    // queries do not use up this person's share or this project's budget.
    call(&e.s, "PUT", &format!("/v1/tenants/{tid}/quotas"), Some(&tok),
        Some(json!({"queries_per_day": 100, "max_concurrent_queries": null, "max_interactive_rows": null, "max_job_rows": null, "query_memory_mb": null, "allow_export": true}))).await;
    call(
        &e.s,
        "PUT",
        &budget,
        Some(&tok),
        Some(json!({"queries_per_day": null})),
    )
    .await;
    seed(3, pid.clone(), "bg-res").await;
    call(
        &e.s,
        "PUT",
        &share,
        Some(&tok),
        Some(json!({"queries_per_day": 9})),
    )
    .await; // tok has 6 + 2 seeded = 8
    let (st, _) = query(&e, &tok, &tid, &pid, "SELECT 1").await;
    assert_eq!(st, StatusCode::OK, "bg-res's 3 queries are not tok's");
    call(
        &e.s,
        "PUT",
        &share,
        Some(&tok),
        Some(json!({"queries_per_day": null})),
    )
    .await;
    let (_, ws) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&tok),
        None,
    )
    .await;
    let (_, other) = call(
        &e.s,
        "POST",
        &format!(
            "/v1/tenants/{tid}/workspaces/{}/projects",
            ws[0]["id"].as_str().unwrap()
        ),
        Some(&tok),
        Some(json!({"title":"Other"})),
    )
    .await;
    seed(5, other["id"].as_str().unwrap().to_string(), "bg").await;
    call(
        &e.s,
        "PUT",
        &budget,
        Some(&tok),
        Some(json!({"queries_per_day": 16})),
    )
    .await; // pid has 8+1+3 = 12 (+5 elsewhere)
    let (st, _) = query(&e, &tok, &tid, &pid, "SELECT 1").await;
    assert_eq!(
        st,
        StatusCode::OK,
        "queries in other projects are not this project's"
    );
}

#[tokio::test]
async fn platform_rules_beat_the_organisation_for_export_retention_and_mfa() {
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "lp").await;
    let pool = e.t.admin.pool();
    let csv = |run: String| format!("/v1/tenants/{tid}/query-runs/{run}/results.csv");
    let (_, run) = call(
        &e.s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/query-runs"),
        Some(&tok),
        Some(json!({"sql":"SELECT 1"})),
    )
    .await;
    work(&e).await;
    let run_id = run["id"].as_str().unwrap().to_string();
    let (st, _) = call(&e.s, "GET", &csv(run_id.clone()), Some(&tok), None).await;
    assert_eq!(st, StatusCode::OK);
    let (_, p) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/policy"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(
        (
            p["export_allowed"]["effective"].clone(),
            p["export_allowed"]["locked_by_platform"].clone()
        ),
        (json!(true), json!(false))
    );

    // Export off everywhere.
    sqlx::query("INSERT INTO platform_policy (key, bool_value) VALUES ('export', false)")
        .execute(pool)
        .await
        .unwrap();
    let (st, r) = call(&e.s, "GET", &csv(run_id.clone()), Some(&tok), None).await;
    assert_eq!(
        (st, r["error"]["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("export_disabled"))
    );
    let (_, p) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/policy"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(
        (
            p["export_allowed"]["effective"].clone(),
            p["export_allowed"]["locked_by_platform"].clone()
        ),
        (json!(false), json!(true))
    );
    sqlx::query("DELETE FROM platform_policy")
        .execute(pool)
        .await
        .unwrap();

    // Retention: at most 30 days, and "kept forever" is not allowed either.
    sqlx::query("INSERT INTO platform_policy (key, int_value) VALUES ('retention', 30)")
        .execute(pool)
        .await
        .unwrap();
    let quotas = |d: Value| json!({"queries_per_day": null, "max_concurrent_queries": null, "max_interactive_rows": null, "max_job_rows": null, "query_memory_mb": null, "allow_export": true, "archive_retention_days": d});
    let url = format!("/v1/tenants/{tid}/quotas");
    for (d, want) in [
        (json!(60), StatusCode::UNPROCESSABLE_ENTITY),
        (json!(null), StatusCode::UNPROCESSABLE_ENTITY),
        (json!(30), StatusCode::OK),
        (json!(7), StatusCode::OK),
    ] {
        let (st, _) = call(&e.s, "PUT", &url, Some(&tok), Some(quotas(d.clone()))).await;
        assert_eq!(st, want, "{d}");
    }
    sqlx::query("DELETE FROM platform_policy")
        .execute(pool)
        .await
        .unwrap();

    // MFA: a platform rule needs the sign-in to carry MFA; an organisation can ask for it too.
    let mfa = format!("/v1/tenants/{tid}/policy/mfa");
    sqlx::query("INSERT INTO platform_policy (key, bool_value) VALUES ('mfa', true)")
        .execute(pool)
        .await
        .unwrap();
    let (st, r) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/policy"),
        Some(&tok),
        None,
    )
    .await;
    assert_ne!(st, StatusCode::OK, "{r}");
    sqlx::query("DELETE FROM platform_policy")
        .execute(pool)
        .await
        .unwrap();
    let (st, p) = call(
        &e.s,
        "PUT",
        &mfa,
        Some(&tok),
        Some(json!({"required": true})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        (
            p["mfa_required"]["effective"].clone(),
            p["mfa_required"]["locked_by_platform"].clone()
        ),
        (json!(true), json!(false))
    );
    let (st, _) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&tok),
        None,
    )
    .await;
    assert_ne!(
        st,
        StatusCode::OK,
        "the organisation now requires MFA and this sign-in has none"
    );
}

#[tokio::test]
async fn platform_usage_counts_each_organisation_for_platform_roles_only() {
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "pu-a").await;
    let (_, tid_b, pid_b) = project(&e.s, "pu-b").await;
    let pool = e.t.admin.pool();
    sqlx::query("UPDATE tenants SET kind = 'organization' WHERE id = ANY($1::uuid[])")
        .bind(vec![tid.clone(), tid_b.clone()])
        .execute(pool)
        .await
        .unwrap();
    // A is used today by two people; B has one old query; one is outside 7 days.
    for (t, p, who, n, age) in [
        (&tid, &pid, "pu-a", 3, "0 days"),
        (&tid, &pid, "pu-b", 1, "0 days"),
        (&tid_b, &pid_b, "pu-b", 2, "3 days"),
        (&tid_b, &pid_b, "pu-a", 4, "20 days"),
    ] {
        sqlx::query(
            "INSERT INTO query_runs (id, tenant_id, project_id, actor_id, mode, sql_text, sql_sha256, status, created_at)
             SELECT gen_random_uuid(), $1::uuid, $2::uuid, u.id, 'interactive', 'SELECT 1', repeat('0', 64), 'succeeded', now() - $5::interval
               FROM users u, generate_series(1, $3) WHERE u.subject = $4",
        )
        .bind(t)
        .bind(p)
        .bind(n)
        .bind(who)
        .bind(age)
        .execute(pool)
        .await
        .unwrap();
    }
    // An ordinary member is refused.
    let (st, _) = call(&e.s, "GET", "/v1/platform/usage", Some(&tok), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    sqlx::query("INSERT INTO platform_members (user_id, role) SELECT id, 'platform_auditor' FROM users WHERE subject = 'pu-a'")
        .execute(pool)
        .await
        .unwrap();
    let (st0, me) = call(&e.s, "GET", "/v1/platform/me", Some(&tok), None).await;
    assert_eq!(
        (st0, me["role"].clone()),
        (StatusCode::OK, json!("platform_auditor")),
        "{me}"
    );
    let (st, u) = call(&e.s, "GET", "/v1/platform/usage", Some(&tok), None).await;
    assert_eq!(st, StatusCode::OK, "{u}");
    let row = |t: &str| {
        u.as_array()
            .unwrap()
            .iter()
            .find(|r| r["tenant_id"] == t)
            .unwrap()
            .clone()
    };
    let (a, b) = (row(&tid), row(&tid_b));
    assert_eq!(
        (&a["queries_today"], &a["queries_7d"], &a["active_users_7d"]),
        (&json!(4), &json!(4), &json!(2))
    );
    assert_eq!(
        (&b["queries_today"], &b["queries_7d"], &b["active_users_7d"]),
        (&json!(0), &json!(2), &json!(1))
    );
    assert!(!b["last_query_at"].is_null());
}

/// M7 rehearsal (W1, W2, W5): the pilot's synthetic education files go in through
/// the upload path and a researcher's first questions are answered over them.
/// Skipped when python3 is missing.
#[tokio::test]
async fn pilot_rehearsal_loads_the_synthetic_education_files_and_answers_questions() {
    let dir = tempfile::tempdir().unwrap();
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/pilot/synthetic_education_data.py");
    let made = std::process::Command::new("python3")
        .arg(&script)
        .arg(dir.path())
        .arg("300")
        .output();
    if !made.is_ok_and(|o| o.status.success()) {
        eprintln!("python3 not available; skipping the rehearsal");
        return;
    }
    let e = env().await;
    let (tok, tid, pid) = project(&e.s, "pilot").await;
    for f in ["students", "attendance", "assessments", "survey"] {
        let bytes = std::fs::read(dir.path().join(format!("{f}.csv"))).unwrap();
        upload(&e, &tok, &tid, &pid, &format!("{f}.csv"), &bytes).await;
    }
    let (_, tables) = call(
        &e.s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        Some(&tok),
        None,
    )
    .await;
    let mut names: Vec<&str> = tables
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["alias"].as_str().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["assessments", "attendance", "students", "survey"]);

    // Counts match what was generated: 300 students, 3 terms each, 2 subjects x 2 terms each.
    let (st, r) = query(&e, &tok, &tid, &pid,
        "SELECT (SELECT count(*) FROM students) AS a, (SELECT count(*) FROM attendance) AS b, (SELECT count(*) FROM assessments) AS c, (SELECT count(*) FROM survey) AS d").await;
    assert_eq!(st, StatusCode::OK, "{r}");
    assert_eq!(r["rows"], json!([["300", "900", "1200", "300"]]));

    // A join across files: mean maths score by family income, built in the data so low < high.
    let (st, r) = query(&e, &tok, &tid, &pid,
        "SELECT s.ses, avg(a.score) AS mean FROM students s JOIN assessments a ON a.student_id = s.student_id \
         WHERE a.subject = 'math' GROUP BY s.ses ORDER BY mean").await;
    assert_eq!(st, StatusCode::OK, "{r}");
    let order: Vec<&str> = r["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x[0].as_str().unwrap())
        .collect();
    assert_eq!(order, ["low", "middle", "high"], "{r}");

    // Missingness exercise: some scores are blank, and the blanks are not zero.
    let (st, r) = query(&e, &tok, &tid, &pid,
        "SELECT count(*) FILTER (WHERE score IS NULL) AS missing, count(*) FILTER (WHERE score = 0) AS zeros FROM assessments").await;
    assert_eq!(st, StatusCode::OK, "{r}");
    let (missing, zeros) = (
        r["rows"][0][0].as_str().unwrap().parse::<i64>().unwrap(),
        r["rows"][0][1].as_str().unwrap().parse::<i64>().unwrap(),
    );
    assert!(missing > 0 && zeros == 0, "{r}");
}
