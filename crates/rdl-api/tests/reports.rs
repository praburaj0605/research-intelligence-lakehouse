//! M6: reports through the API: blocks, resolved document, finalize, exports.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use serde_json::{Value, json};
use std::io::Read;
use std::sync::Arc;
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

async fn upload(
    s: &AppState,
    tok: &str,
    tid: &str,
    pid: &str,
    name: &str,
    csv: &[u8],
    target: Option<&str>,
) {
    let (_, sess) = call(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(tok),
        Some(json!({"file_name": name, "size": csv.len(), "append_to_table_id": target})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"))
        .header("authorization", format!("Bearer {tok}"))
        .header("content-type", "application/octet-stream")
        .body(Body::from(csv.to_vec()))
        .unwrap();
    rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    call(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(tok),
        None,
    )
    .await;
}

async fn raw(s: &AppState, tok: &str, uri: &str) -> (StatusCode, Vec<u8>) {
    let req = Request::builder()
        .uri(uri)
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let res = rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    let st = res.status();
    (
        st,
        axum::body::to_bytes(res.into_body(), 16 << 20)
            .await
            .unwrap()
            .to_vec(),
    )
}

#[tokio::test]
async fn compose_finalize_and_export_a_report() {
    let (base, t) = common::state_and_db(dev_auth()).await;
    let dir = tempfile::tempdir().unwrap();
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.path().to_path_buf(),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let python = std::env::var("RDL_TEST_STATS_PYTHON")
        .ok()
        .filter(|p| !p.is_empty());
    let mut settings = (*base.settings).clone();
    settings.stats = rdl_stats::StatsSettings {
        enabled: true,
        python: python.clone().unwrap_or_else(|| "python3".into()),
        timeout_secs: 120,
        ..Default::default()
    };
    settings.reports.public_links = true;
    let s = AppState::new(t.db.clone(), settings.clone())
        .unwrap()
        .with_lake(Some(lake.clone()));
    let work = || {
        let (t, s, lake, stats) = (
            t.worker.clone(),
            s.clone(),
            lake.clone(),
            settings.stats.clone(),
        );
        async move {
            let mut w = rdl_jobs::Worker::new(t, rdl_jobs::WorkerConfig::new("reports"));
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
            rdl_stats::register(
                &mut w,
                s.storage.clone(),
                lake,
                stats,
                rdl_lake::query::QueryLimits::default(),
            );
            while w.run_once().await.unwrap().is_some() {}
        }
    };
    let (tok, tid, pid) = project(&s, "rep-alice").await;
    upload(
        &s,
        &tok,
        &tid,
        &pid,
        "scores.csv",
        b"school,score\nNorth,70\nNorth,90\nNorth,85\nSouth,64\nSouth,71\nSouth,60\n",
        None,
    )
    .await;
    work().await;

    // Evidence: a background query and (with the engine) a statistical run.
    let (_, q) = call(&s, "POST", &format!("/v1/tenants/{tid}/projects/{pid}/query-runs"), Some(&tok),
        Some(json!({"sql": "SELECT school, avg(score) AS mean FROM scores GROUP BY school ORDER BY school"}))).await;
    let (_, sr) = call(&s, "POST", &format!("/v1/tenants/{tid}/projects/{pid}/stats-runs"), Some(&tok),
        Some(json!({"analysis": "ttest", "table": "scores", "params": {"value": "score", "group": "school"}}))).await;
    if python.is_some() {
        work().await;
    }

    let (st, rep) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/reports"),
        Some(&tok),
        Some(json!({"title": "Scores by school"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{rep}");
    assert_eq!(
        rep["blocks"].as_array().unwrap().len(),
        5,
        "research report template"
    );
    let rid = rep["id"].as_str().unwrap().to_string();
    let url = format!("/v1/tenants/{tid}/reports/{rid}");

    // Blocks are validated.
    let (st, _) = call(
        &s,
        "PUT",
        &url,
        Some(&tok),
        Some(json!({"title": "x", "blocks": [{"type": "script", "src": "x"}]})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let mut blocks = vec![
        json!({"type": "text", "heading": "Research question", "body": "Do <b>North</b> students score higher?"}),
        json!({"type": "query_run", "id": q["id"], "note": "Means by school."}),
    ];
    if python.is_some() {
        blocks.push(json!({"type": "stats_run", "id": sr["id"]}));
    }
    // A run id from elsewhere is not resolved.
    let (btok, _, _) = project(&s, "rep-bob").await;

    blocks.push(json!({"type": "query_run", "id": uuid::Uuid::now_v7()}));
    let (st, rep) = call(
        &s,
        "PUT",
        &url,
        Some(&tok),
        Some(json!({"title": "Scores by school", "blocks": blocks})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rep}");

    // A run that is not in this project is reported as missing; finalize refuses.
    let (_, doc) = call(&s, "GET", &format!("{url}/document"), Some(&tok), None).await;
    let last = doc["blocks"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["type"], "missing", "{doc}");
    assert!(
        doc["caveats"][0]
            .as_str()
            .unwrap()
            .starts_with("Missing from the report")
    );
    let (st, _) = call(&s, "POST", &format!("{url}/finalize"), Some(&tok), None).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    work().await;
    blocks.pop();
    call(
        &s,
        "PUT",
        &url,
        Some(&tok),
        Some(json!({"title": "Scores by school", "blocks": blocks})),
    )
    .await;
    let (_, doc) = call(&s, "GET", &format!("{url}/document"), Some(&tok), None).await;
    assert_eq!(doc["blocks"][1]["type"], "query", "{doc}");
    assert_eq!(doc["blocks"][1]["evidence"], "Q1");
    assert_eq!(doc["blocks"][1]["preview"][0][0], "North");
    // A query's snapshots are listed with the data versions the report read.
    assert_eq!(
        doc["data_versions"][0][0], "scores",
        "{}",
        doc["data_versions"]
    );
    assert_eq!(doc["evidence"][0]["id"], "Q1");
    assert!(doc["evidence"][0]["snapshots"]["scores"].is_string());
    assert!(doc["document_sha256"].is_null(), "drafts have no hash");
    if python.is_some() {
        assert_eq!(doc["blocks"][2]["evidence"], "S1");
        assert!(
            doc["methods"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m.as_str().unwrap().contains("Welch")),
            "{doc}"
        );
        assert!(!doc["data_versions"].as_array().unwrap().is_empty());
    }

    // Finalize: frozen with a hash; edits refused; later data changes nothing.
    let (st, fin) = call(&s, "POST", &format!("{url}/finalize"), Some(&tok), None).await;
    assert_eq!(
        (st, fin["status"].as_str()),
        (StatusCode::OK, Some("final")),
        "{fin}"
    );
    let sha = fin["document_sha256"].as_str().unwrap().to_string();
    let (st, _) = call(
        &s,
        "PUT",
        &url,
        Some(&tok),
        Some(json!({"title": "Changed", "blocks": []})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        call(&s, "POST", &format!("{url}/finalize"), Some(&tok), None)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (_, tables) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        Some(&tok),
        None,
    )
    .await;
    upload(
        &s,
        &tok,
        &tid,
        &pid,
        "more.csv",
        b"school,score\nNorth,10\n",
        tables[0]["id"].as_str(),
    )
    .await;
    work().await;
    let (_, frozen) = call(&s, "GET", &format!("{url}/document"), Some(&tok), None).await;
    assert_eq!(frozen["document_sha256"], sha.as_str());
    assert_eq!(frozen["blocks"], doc["blocks"]);

    // Exports.
    let (st, md) = raw(&s, &tok, &format!("{url}/export/report.md")).await;
    let md = String::from_utf8(md).unwrap();
    assert_eq!(st, StatusCode::OK);
    assert!(
        md.starts_with("# Scores by school") && md.contains(&sha) && md.contains("## Evidence"),
        "{md}"
    );
    let (_, html) = raw(&s, &tok, &format!("{url}/export/report.html")).await;
    let html = String::from_utf8(html).unwrap();
    assert!(
        html.contains("&lt;b&gt;North&lt;/b&gt;") && !html.contains("<b>North"),
        "user text is escaped"
    );
    let (st, zip) = raw(&s, &tok, &format!("{url}/export/bundle.zip")).await;
    assert_eq!(st, StatusCode::OK);
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
    let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
    for n in [
        "report.md",
        "report.html",
        "document.json",
        "manifest.json",
        "queries/Q1.sql",
    ] {
        assert!(names.contains(&n.to_string()), "{n} missing from {names:?}");
    }
    if python.is_some() {
        for n in [
            "stats/S1/result.json",
            "stats/S1/reproduce.py",
            "stats/S1/input.csv",
        ] {
            assert!(names.contains(&n.to_string()), "{n} missing from {names:?}");
        }
    }
    let mut manifest = String::new();
    z.by_name("manifest.json")
        .unwrap()
        .read_to_string(&mut manifest)
        .unwrap();
    let manifest: Value = serde_json::from_str(&manifest).unwrap();
    assert_eq!(manifest["document_sha256"], sha.as_str());
    assert_eq!(manifest["files"].as_array().unwrap().len(), names.len() - 1);
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("{url}/export/report.exe"),
            Some(&tok),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    let (st, pdf) = raw(&s, &tok, &format!("{url}/export/report.pdf")).await;
    assert_eq!(st, StatusCode::OK);
    assert!(pdf.starts_with(b"%PDF-"), "not a PDF");

    // A public link carries no data from sensitive or restricted tables (TD-067).
    let shares = format!("{url}/shares");
    let public = json!({"audience": "link", "expires_in_days": 7});
    let (st, made) = call(&s, "POST", &shares, Some(&tok), Some(public.clone())).await;
    assert_eq!(st, StatusCode::CREATED, "{made}");
    let public_url = format!("/public/reports/{}", made["token"].as_str().unwrap());
    let anon = |uri: String| {
        let s = s.clone();
        async move {
            let req = Request::builder().uri(uri).body(Body::empty()).unwrap();
            rdl_api::app(s).oneshot(req).await.unwrap().status()
        }
    };
    assert_eq!(anon(public_url.clone()).await, StatusCode::OK);
    let (st, _) = call(
        &s,
        "PUT",
        &format!(
            "/v1/tenants/{tid}/tables/{}/classification",
            tables[0]["id"].as_str().unwrap()
        ),
        Some(&tok),
        Some(json!({"sensitivity": "sensitive", "note": "scores"})),
    )
    .await;
    assert!(st.is_success(), "{st}");
    assert_eq!(
        call(&s, "POST", &shares, Some(&tok), Some(public)).await.0,
        StatusCode::CONFLICT
    );
    // ...and a link made before the label closes at once.
    assert_eq!(anon(public_url).await, StatusCode::NOT_FOUND);
    let org = json!({"audience": "organisation", "expires_in_days": 7});
    assert_eq!(
        call(&s, "POST", &shares, Some(&tok), Some(org)).await.0,
        StatusCode::CREATED
    );

    // Other tenants see nothing; the trail is audited.
    assert_eq!(
        call(&s, "GET", &url, Some(&btok), None).await.0,
        StatusCode::NOT_FOUND
    );
    let (_, audit) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit?limit=50"),
        Some(&tok),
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
        "report.create",
        "report.update",
        "report.finalize",
        "report.export",
    ] {
        assert!(actions.contains(&a), "{a} not audited: {actions:?}");
    }
    let (_, list) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/reports"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(list.as_array().unwrap().len(), 1);
}
