//! US-10.3: project export archive (TD-036).

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use rdl_core::{TenantId, UserId};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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

async fn ok(s: &AppState, method: &str, path: &str, tok: &str, body: Option<Value>) -> Value {
    let (st, v) = call(s, method, path, Some(tok), body).await;
    assert!(st.is_success(), "{method} {path}: {st} {v}");
    v
}

async fn upload(s: &AppState, tok: &str, tid: &str, pid: &str, name: &str, csv: &[u8]) {
    let sess = ok(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        tok,
        Some(json!({"file_name": name, "size": csv.len()})),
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
    ok(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        tok,
        None,
    )
    .await;
}

async fn download(s: &AppState, path: &str, tok: &str) -> (StatusCode, Vec<u8>) {
    let req = Request::builder()
        .uri(path)
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let res = rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    let st = res.status();
    let b = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (st, b.to_vec())
}

fn unzip(bytes: &[u8]) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = std::collections::BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let mut b = Vec::new();
        f.read_to_end(&mut b).unwrap();
        out.insert(f.name().unwrap().to_string(), b);
    }
    out
}

const SCORES: &[u8] = b"school,score\nNorth,70\nSouth,64\n";
const NAMES: &[u8] = b"student,school\nAna,North\nBen,South\n";

#[tokio::test]
async fn project_export_archive_is_complete_and_respects_download_rules() {
    let (base, t) = common::state_and_db(dev_auth()).await;
    let dir = tempfile::tempdir().unwrap();
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.path().to_path_buf(),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let s = AppState::new(t.db.clone(), (*base.settings).clone())
        .unwrap()
        .with_lake(Some(lake.clone()));
    let work = || {
        let (t, s, lake) = (t.worker.clone(), s.clone(), lake.clone());
        async move {
            let mut w = rdl_jobs::Worker::new(t, rdl_jobs::WorkerConfig::new("exp"));
            rdl_ingest::register_with(
                &mut w,
                s.storage.clone(),
                Arc::new(rdl_ingest::scan::DisabledScanner),
                rdl_ingest::IngestOptions { tables: true },
            );
            rdl_lake::job::register(&mut w, s.storage.clone(), lake.clone());
            rdl_reports::export::register(
                &mut w,
                s.storage.clone(),
                lake,
                rdl_lake::query::QueryLimits::default(),
            );
            while w.run_once().await.unwrap().is_some() {}
        }
    };
    let alice = token("exp-alice");
    let me = ok(&s, "GET", "/v1/me", &alice, None).await;
    let tid = me["personal_tenant_id"].as_str().unwrap().to_string();
    let wid = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        &alice,
        None,
    )
    .await[0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let pid = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        &alice,
        Some(json!({"title": "Study"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let p = format!("/v1/tenants/{tid}/projects/{pid}");
    upload(&s, &alice, &tid, &pid, "scores.csv", SCORES).await;
    upload(&s, &alice, &tid, &pid, "names.csv", NAMES).await;
    work().await;
    let tables = ok(&s, "GET", &format!("{p}/tables"), &alice, None).await;
    let names = tables
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["alias"] == "names")
        .unwrap()
        .clone();
    ok(
        &s,
        "PUT",
        &format!(
            "/v1/tenants/{tid}/tables/{}/classification",
            names["id"].as_str().unwrap()
        ),
        &alice,
        Some(json!({"sensitivity": "restricted", "note": "student names"})),
    )
    .await;
    ok(
        &s,
        "POST",
        &format!("{p}/query"),
        &alice,
        Some(json!({"sql": "SELECT count(*) AS n FROM scores"})),
    )
    .await;

    // Someone outside the project cannot export it.
    let bob = token("exp-bob");
    ok(&s, "GET", "/v1/me", &bob, None).await;
    let (st, _) = call(&s, "POST", &format!("{p}/exports"), Some(&bob), None).await;
    assert!(
        st == StatusCode::FORBIDDEN || st == StatusCode::NOT_FOUND,
        "{st}"
    );

    let (st, e) = call(&s, "POST", &format!("{p}/exports"), Some(&alice), None).await;
    assert_eq!(st, StatusCode::ACCEPTED, "{e}");
    let id = e["id"].as_str().unwrap().to_string();
    // One at a time: a second request returns the export in progress.
    assert_eq!(
        ok(&s, "POST", &format!("{p}/exports"), &alice, None).await["id"],
        e["id"]
    );
    let (st, _) = download(&s, &format!("{p}/exports/{id}/download"), &alice).await;
    assert_eq!(st, StatusCode::CONFLICT);
    work().await;
    let list = ok(&s, "GET", &format!("{p}/exports"), &alice, None).await;
    let e = &list[0];
    assert_eq!(e["status"], "succeeded", "{e}");
    assert_eq!(e["data_included"], true);
    let (st, zip) = download(&s, &format!("{p}/exports/{id}/download"), &alice).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(zip.len() as i64, e["bytes"].as_i64().unwrap());
    assert_eq!(
        hex::encode(Sha256::digest(&zip)),
        e["sha256"].as_str().unwrap()
    );
    let files = unzip(&zip);
    let names_of: Vec<&String> = files.keys().collect();
    for want in [
        "project.json",
        "manifest.json",
        "tables/scores/data.parquet",
        "history/queries.json",
        "history/stats_runs.json",
        "history/copilot_runs.json",
        "history/reports.json",
    ] {
        assert!(files.contains_key(want), "{want} missing from {names_of:?}");
    }
    // The original file, byte for byte; the restricted table's data and original withheld.
    assert!(
        files
            .iter()
            .any(|(k, v)| k.starts_with("originals/") && k.ends_with("/scores.csv") && v == SCORES),
        "{names_of:?}"
    );
    assert!(
        !files
            .keys()
            .any(|k| k.contains("names")
                && (k.starts_with("tables/") || k.starts_with("originals/"))),
        "{names_of:?}"
    );
    let manifest: Value = serde_json::from_slice(&files["manifest.json"]).unwrap();
    assert!(
        manifest["notes"].to_string().contains("restricted"),
        "{manifest}"
    );
    assert_eq!(e["notes"], manifest["notes"]);
    // Every listed file's hash is right.
    for f in manifest["files"].as_array().unwrap() {
        let b = &files[f["path"].as_str().unwrap()];
        assert_eq!(
            hex::encode(Sha256::digest(b)),
            f["sha256"].as_str().unwrap(),
            "{}",
            f["path"]
        );
    }
    assert_eq!(manifest["files"].as_array().unwrap().len(), files.len() - 1);
    let project: Value = serde_json::from_slice(&files["project.json"]).unwrap();
    assert_eq!(project["project"]["title"], "Study");
    assert_eq!(project["tables"].as_array().unwrap().len(), 2);
    let queries: Value = serde_json::from_slice(&files["history/queries.json"]).unwrap();
    assert!(
        queries
            .to_string()
            .contains("SELECT count(*) AS n FROM scores")
    );

    // With downloads turned off: metadata and history only. Archived projects can be exported.
    let scope =
        t.db.resolve_scope(
            UserId(uuid::Uuid::parse_str(me["user_id"].as_str().unwrap()).unwrap()),
            TenantId(uuid::Uuid::parse_str(&tid).unwrap()),
        )
        .await
        .unwrap()
        .unwrap();
    let mut q = t.db.tenant_quotas(&scope).await.unwrap();
    q.allow_export = false;
    t.db.set_tenant_quotas(&scope, &q).await.unwrap();
    ok(&s, "POST", &format!("{p}/archive"), &alice, None).await;
    let id2 = ok(&s, "POST", &format!("{p}/exports"), &alice, None).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    work().await;
    let (st, zip2) = download(&s, &format!("{p}/exports/{id2}/download"), &alice).await;
    assert_eq!(st, StatusCode::OK);
    let files2 = unzip(&zip2);
    assert!(files2.contains_key("history/queries.json"));
    assert!(
        !files2
            .keys()
            .any(|k| k.starts_with("tables/") || k.starts_with("originals/")),
        "{:?}",
        files2.keys()
    );
    let m2: Value = serde_json::from_slice(&files2["manifest.json"]).unwrap();
    assert_eq!(m2["data_included"], false);

    // Exports and downloads are audited.
    let audit = t.db.list_audit(&scope, 200, None).await.unwrap();
    let count = |a: &str| audit.iter().filter(|r| r.action == a).count();
    assert_eq!(count("project.export"), 2);
    assert_eq!(count("project.export_download"), 2);
}
