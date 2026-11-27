//! US-2.5 / threat model T1–T6: tenant isolation beyond metadata, through
//! every data-bearing route: storage (results, inputs, bundles, exports),
//! search, query, statistics, reports and AI memory (copilot runs and their
//! traces). Tenant B knows every id of tenant A's resources; nothing comes
//! back, under B's tenant path or A's, and no response carries A's data.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use rdl_core::{TenantId, UserId};
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

/// A value only tenant A's data contains.
const MARKER: &str = "Zebrafinch-7731";

fn token(sub: &str) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600, "email": format!("{sub}@example.org") });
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

/// Status and raw body, for routes that answer CSV, zip or text.
async fn raw(s: &AppState, method: &str, path: &str, tok: &str) -> (StatusCode, String) {
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("authorization", format!("Bearer {tok}"))
        .header("content-type", "application/json")
        .body(Body::from(if method == "GET" { "" } else { "{}" }))
        .unwrap();
    let res = rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    let st = res.status();
    let b = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (st, String::from_utf8_lossy(&b).into_owned())
}

struct Who {
    tok: String,
    tid: String,
    pid: String,
    me: Value,
}

async fn person(s: &AppState, sub: &str) -> Who {
    let tok = token(sub);
    let me = ok(s, "GET", "/v1/me", &tok, None).await;
    let tid = me["personal_tenant_id"].as_str().unwrap().to_string();
    let wid = ok(
        s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        &tok,
        None,
    )
    .await[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let pid = ok(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        &tok,
        Some(json!({"title": format!("{sub} study")})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    Who { tok, tid, pid, me }
}

async fn upload(s: &AppState, w: &Who, name: &str, csv: &[u8]) {
    let sess = ok(
        s,
        "POST",
        &format!("/v1/tenants/{}/projects/{}/uploads", w.tid, w.pid),
        &w.tok,
        Some(json!({"file_name": name, "size": csv.len()})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/v1/tenants/{}/uploads/{uid}/parts/1", w.tid))
        .header("authorization", format!("Bearer {}", w.tok))
        .header("content-type", "application/octet-stream")
        .body(Body::from(csv.to_vec()))
        .unwrap();
    rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    ok(
        s,
        "POST",
        &format!("/v1/tenants/{}/uploads/{uid}/complete", w.tid),
        &w.tok,
        None,
    )
    .await;
}

#[tokio::test]
async fn another_tenant_reaches_nothing_through_any_data_route() {
    let (base, t) = common::state_and_db(dev_auth()).await;
    let dir = tempfile::tempdir().unwrap();
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.path().to_path_buf(),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let mut settings = (*base.settings).clone();
    settings.stats.enabled = true;
    let s = AppState::new(t.db.clone(), settings)
        .unwrap()
        .with_lake(Some(lake.clone()));
    let work = || {
        let (t, s, lake) = (t.worker.clone(), s.clone(), lake.clone());
        async move {
            let mut w = rdl_jobs::Worker::new(t, rdl_jobs::WorkerConfig::new("iso"));
            rdl_ingest::register_with(
                &mut w,
                s.storage.clone(),
                Arc::new(rdl_ingest::scan::DisabledScanner),
                rdl_ingest::IngestOptions { tables: true },
            );
            rdl_lake::job::register(&mut w, s.storage.clone(), lake.clone());
            rdl_lake::runs::register(
                &mut w,
                s.storage.clone(),
                lake.clone(),
                rdl_lake::query::QueryLimits::default(),
            );
            rdl_reports::export::register(
                &mut w,
                s.storage.clone(),
                lake,
                rdl_lake::query::QueryLimits::default(),
            );
            while w.run_once().await.unwrap().is_some() {}
        }
    };

    // Tenant A: data, a finished background query, a statistics run, a
    // report, an export and a copilot run with a trace.
    let a = person(&s, "iso-alice").await;
    let csv = format!("school,score,note\nNorth,70,{MARKER}\nSouth,64,{MARKER}\n");
    upload(&s, &a, "marked.csv", csv.as_bytes()).await;
    work().await;
    let pa = format!("/v1/tenants/{}/projects/{}", a.tid, a.pid);
    let table = ok(&s, "GET", &format!("{pa}/tables"), &a.tok, None).await[0].clone();
    let (table_id, file_id) = (
        table["id"].as_str().unwrap().to_string(),
        table["dataset_file_id"].as_str().unwrap().to_string(),
    );
    let qrun = ok(
        &s,
        "POST",
        &format!("{pa}/query-runs"),
        &a.tok,
        Some(json!({"sql": "SELECT * FROM marked"})),
    )
    .await;
    let qrun = qrun["id"].as_str().unwrap().to_string();
    let srun = ok(
        &s,
        "POST",
        &format!("{pa}/stats-runs"),
        &a.tok,
        Some(json!({"analysis": "describe", "table": "marked", "params": {"columns": ["score"]}})),
    )
    .await;
    let srun = srun["id"].as_str().unwrap().to_string();
    let report = ok(
        &s,
        "POST",
        &format!("{pa}/reports"),
        &a.tok,
        Some(json!({"title": format!("Report {MARKER}")})),
    )
    .await;
    let report = report["id"].as_str().unwrap().to_string();
    let export = ok(&s, "POST", &format!("{pa}/exports"), &a.tok, None).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    work().await;
    assert_eq!(
        ok(
            &s,
            "GET",
            &format!("/v1/tenants/{}/query-runs/{qrun}", a.tid),
            &a.tok,
            None
        )
        .await["status"],
        "succeeded"
    );
    let scope_a =
        t.db.resolve_scope(
            UserId(uuid::Uuid::parse_str(a.me["user_id"].as_str().unwrap()).unwrap()),
            TenantId(uuid::Uuid::parse_str(&a.tid).unwrap()),
        )
        .await
        .unwrap()
        .unwrap();
    let ai =
        t.db.create_ai_run(
            &scope_a,
            rdl_core::ProjectId(uuid::Uuid::parse_str(&a.pid).unwrap()),
            &format!("Question {MARKER}?"),
        )
        .await
        .unwrap();
    t.db.record_ai_step(
        &scope_a,
        ai.id,
        &rdl_db::NewAiStep {
            kind: "llm",
            name: "plan",
            ok: true,
            model: None,
            input_tokens: None,
            output_tokens: None,
            latency_ms: None,
            prompt_sha256: None,
            detail: json!({"prompt": MARKER}),
        },
    )
    .await
    .unwrap();
    // A can see its own data: the routes below work, so a 404 for B means isolation.
    let (st, body) = raw(
        &s,
        "GET",
        &format!("/v1/tenants/{}/query-runs/{qrun}/results.csv", a.tid),
        &a.tok,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(body.contains(MARKER));

    // Tenant B, a different person with its own tenant and project.
    let b = person(&s, "iso-bob").await;
    let pb = format!("/v1/tenants/{}/projects/{}", b.tid, b.pid);
    let resources = [
        format!("tables/{table_id}/preview"),
        format!("tables/{table_id}/versions"),
        format!("files/{file_id}"),
        format!("files/{file_id}/profile"),
        format!("files/{file_id}/table"),
        format!("query-runs/{qrun}"),
        format!("query-runs/{qrun}/results"),
        format!("query-runs/{qrun}/results.csv"),
        format!("stats-runs/{srun}"),
        format!("stats-runs/{srun}/code"),
        format!("stats-runs/{srun}/input.csv"),
        format!("reports/{report}"),
        format!("reports/{report}/document"),
        format!("reports/{report}/export/markdown"),
        format!("reports/{report}/export/bundle"),
        format!("copilot/{}", ai.id),
        format!("copilot/{}/steps", ai.id),
    ];
    let mut checked = 0;
    for r in &resources {
        // Under B's own tenant (A's ids), and under A's tenant (B is not a member).
        for tenant in [&b.tid, &a.tid] {
            let path = format!("/v1/tenants/{tenant}/{r}");
            let (st, body) = raw(&s, "GET", &path, &b.tok).await;
            assert!(
                matches!(st, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
                "GET {path}: {st} {body}"
            );
            assert!(!body.contains(MARKER), "GET {path} leaked A's data: {body}");
            checked += 1;
        }
    }
    // Project-level routes and actions on A's project.
    for (method, r) in [
        ("GET", "tables"),
        ("GET", "query-runs"),
        ("GET", "stats-runs"),
        ("GET", "reports"),
        ("GET", "copilot"),
        ("GET", "exports"),
        ("POST", "exports"),
    ] {
        let path = format!("{pa}/{r}");
        let (st, body) = raw(&s, method, &path, &b.tok).await;
        assert!(
            matches!(st, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
            "{method} {path}: {st} {body}"
        );
        assert!(!body.contains(MARKER), "{method} {path} leaked: {body}");
        checked += 1;
    }
    for path in [
        format!("{pa}/exports/{export}/download"),
        format!("{pb}/exports/{export}/download"),
    ] {
        let (st, body) = raw(&s, "GET", &path, &b.tok).await;
        assert!(
            matches!(st, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
            "GET {path}: {st}"
        );
        assert!(!body.contains(MARKER));
        checked += 1;
    }
    // Actions on A's runs through B's tenant.
    for r in [
        format!("query-runs/{qrun}/cancel"),
        format!("stats-runs/{srun}/rerun"),
        format!("reports/{report}/finalize"),
        format!("copilot/{}/approve", ai.id),
        format!("copilot/{}/reject", ai.id),
    ] {
        let path = format!("/v1/tenants/{}/{r}", b.tid);
        // A valid body, so the request reaches the access check.
        let (st, body) = call(
            &s,
            "POST",
            &path,
            Some(&b.tok),
            Some(json!({"data": "pinned"})),
        )
        .await;
        assert!(
            matches!(st, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
            "POST {path}: {st} {body}"
        );
        checked += 1;
    }
    // Changes to A's table and report through B's tenant.
    for (method, r, body) in [
        (
            "PATCH",
            format!("tables/{table_id}"),
            json!({"title": "taken"}),
        ),
        (
            "PUT",
            format!("tables/{table_id}/classification"),
            json!({"sensitivity": "public"}),
        ),
        (
            "PUT",
            format!("reports/{report}"),
            json!({"title": "taken", "blocks": []}),
        ),
    ] {
        let path = format!("/v1/tenants/{}/{r}", b.tid);
        let (st, v) = call(&s, method, &path, Some(&b.tok), Some(body)).await;
        assert!(
            matches!(st, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
            "{method} {path}: {st} {v}"
        );
        checked += 1;
    }
    assert_ne!(
        ok(&s, "GET", &format!("{pa}/tables"), &a.tok, None).await[0]["title"],
        "taken"
    );

    // Search: A's data is not found from B's tenant, and B cannot search A's.
    let (st, hits) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{}/datasets/search?q=marked", b.tid),
        Some(&b.tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        !hits.to_string().contains(&table_id) && !hits.to_string().contains("marked"),
        "{hits}"
    );
    let (st, _) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{}/datasets/search?q=marked", a.tid),
        Some(&b.tok),
        None,
    )
    .await;
    assert!(
        matches!(st, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
        "{st}"
    );

    // Query: A's alias does not resolve in B's project, in any form.
    for sql in [
        "SELECT * FROM marked",
        "SELECT * FROM \"marked\"",
        "SELECT note FROM marked WHERE note IS NOT NULL",
    ] {
        let (st, v) = call(
            &s,
            "POST",
            &format!("{pb}/query"),
            Some(&b.tok),
            Some(json!({"sql": sql})),
        )
        .await;
        assert!(!st.is_success(), "{sql}: {st} {v}");
        assert!(!v.to_string().contains(MARKER), "{sql}: {v}");
    }
    // Statistics on A's alias from B's project.
    let (st, v) = call(
        &s,
        "POST",
        &format!("{pb}/stats-runs"),
        Some(&b.tok),
        Some(json!({"analysis": "describe", "table": "marked", "params": {}})),
    )
    .await;
    assert!(!st.is_success(), "{st} {v}");

    // AI memory: B's copilot history is empty, and B's AI context has no A tables.
    let (st, runs) = call(&s, "GET", &format!("{pb}/copilot"), Some(&b.tok), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(runs.as_array().map(Vec::len), Some(0), "{runs}");
    let scope_b =
        t.db.resolve_scope(
            UserId(uuid::Uuid::parse_str(b.me["user_id"].as_str().unwrap()).unwrap()),
            TenantId(uuid::Uuid::parse_str(&b.tid).unwrap()),
        )
        .await
        .unwrap()
        .unwrap();
    let (tables_b, _) = rdl_ai::policy::ai_tables(
        &t.db,
        &scope_b,
        rdl_core::ProjectId(uuid::Uuid::parse_str(&b.pid).unwrap()),
    )
    .await
    .unwrap();
    assert!(
        tables_b.is_empty(),
        "B's AI context lists tables it does not own"
    );
    assert!(t.db.get_ai_run(&scope_b, ai.id).await.is_err());
    assert!(
        t.db.list_ai_steps(&scope_b, ai.id)
            .await
            .unwrap_or_default()
            .is_empty()
    );

    assert!(checked >= 48, "{checked} checks");
}
