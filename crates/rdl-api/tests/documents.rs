//! US-3.3: documents (PDF, DOCX, PNG, JPEG, Markdown) are scanned and kept
//! as uploaded, never parsed into tables; originals download under the same
//! rules as every other download.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use rdl_core::{TenantId, UserId};
use rdl_ingest::scan::{ScanFuture, Scanner, Verdict};
use serde_json::{Value, json};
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

/// Flags files containing the EICAR test string.
struct TestScanner;
impl Scanner for TestScanner {
    fn scan<'a>(&'a self, path: &'a std::path::Path) -> ScanFuture<'a> {
        Box::pin(async move {
            let b = tokio::fs::read(path).await.unwrap_or_default();
            Ok(if b.windows(5).any(|w| w == b"EICAR") {
                Verdict::Infected {
                    signature: "Eicar-Test-Signature".into(),
                }
            } else {
                Verdict::Clean
            })
        })
    }
    fn name(&self) -> &'static str {
        "test"
    }
}

async fn upload(s: &AppState, tok: &str, tid: &str, pid: &str, name: &str, bytes: &[u8]) -> String {
    let sess = ok(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        tok,
        Some(json!({"file_name": name, "size": bytes.len()})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    let req = Request::builder()
        .method("PUT")
        .uri(format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"))
        .header("authorization", format!("Bearer {tok}"))
        .header("content-type", "application/octet-stream")
        .body(Body::from(bytes.to_vec()))
        .unwrap();
    rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    let done = ok(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        tok,
        None,
    )
    .await;
    done["file"]["id"].as_str().unwrap().to_string()
}

async fn download(s: &AppState, path: &str, tok: &str) -> (StatusCode, String, Vec<u8>) {
    let req = Request::builder()
        .uri(path)
        .header("authorization", format!("Bearer {tok}"))
        .body(Body::empty())
        .unwrap();
    let res = rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    let st = res.status();
    let ct = res
        .headers()
        .get("content-type")
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    let b = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    (st, ct, b.to_vec())
}

const PDF: &[u8] = b"%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj\ntrailer << >>\n%%EOF\n";
const MD: &[u8] = b"# Sampling protocol\n\nSchools were sampled by district.\n";

#[tokio::test]
async fn documents_are_kept_as_uploaded_and_download_under_the_rules() {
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
            let mut w = rdl_jobs::Worker::new(t, rdl_jobs::WorkerConfig::new("docs"));
            rdl_ingest::register_with(
                &mut w,
                s.storage.clone(),
                Arc::new(TestScanner),
                rdl_ingest::IngestOptions { tables: true },
            );
            rdl_lake::job::register(&mut w, s.storage.clone(), lake);
            while w.run_once().await.unwrap().is_some() {}
        }
    };
    let tok = token("docs-alice");
    let me = ok(&s, "GET", "/v1/me", &tok, None).await;
    let tid = me["personal_tenant_id"].as_str().unwrap().to_string();
    let wid = ok(
        &s,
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
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        &tok,
        Some(json!({"title": "Study"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let pdf = upload(&s, &tok, &tid, &pid, "protocol.pdf", PDF).await;
    let md = upload(&s, &tok, &tid, &pid, "notes.md", MD).await;
    let infected = upload(
        &s,
        &tok,
        &tid,
        &pid,
        "virus.pdf",
        b"%PDF-1.7 EICAR-STANDARD-ANTIVIRUS-TEST-FILE",
    )
    .await;
    let csv = upload(
        &s,
        &tok,
        &tid,
        &pid,
        "names.csv",
        b"student,school\nAna,North\n",
    )
    .await;
    work().await;

    let file = |id: &str| format!("/v1/tenants/{tid}/files/{id}");
    for (id, format) in [(&pdf, "pdf"), (&md, "markdown")] {
        let f = ok(&s, "GET", &file(id), &tok, None).await;
        assert_eq!(
            (
                f["status"].as_str(),
                f["kind"].as_str(),
                f["format"].as_str()
            ),
            (Some("ready"), Some("document"), Some(format)),
            "{f}"
        );
        assert_eq!(f["row_count"], Value::Null);
    }
    let inf = ok(&s, "GET", &file(&infected), &tok, None).await;
    assert_eq!(inf["status"], "rejected", "{inf}");
    // Documents never become tables.
    let tables = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/tables"),
        &tok,
        None,
    )
    .await;
    let aliases: Vec<&str> = tables
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["alias"].as_str().unwrap())
        .collect();
    assert_eq!(aliases, ["names"]);
    let (st, _) = call(
        &s,
        "GET",
        &format!("{}/profile", file(&pdf)),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    // Downloads: byte for byte, with the right type; never an infected file.
    let (st, ct, body) = download(&s, &format!("{}/download", file(&pdf)), &tok).await;
    assert_eq!(
        (st, ct.as_str(), body.as_slice()),
        (StatusCode::OK, "application/pdf", PDF)
    );
    let (st, ct, body) = download(&s, &format!("{}/download", file(&md)), &tok).await;
    assert_eq!((st, body.as_slice()), (StatusCode::OK, MD));
    assert!(ct.starts_with("text/markdown"));
    let (st, _, _) = download(&s, &format!("{}/download", file(&infected)), &tok).await;
    assert_eq!(st, StatusCode::CONFLICT);
    // A dataset's original downloads too, until its table is labelled restricted.
    assert_eq!(
        download(&s, &format!("{}/download", file(&csv)), &tok)
            .await
            .0,
        StatusCode::OK
    );
    let names = tables[0]["id"].as_str().unwrap();
    ok(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/tables/{names}/classification"),
        &tok,
        Some(json!({"sensitivity": "restricted"})),
    )
    .await;
    let (st, _, body) = download(&s, &format!("{}/download", file(&csv)), &tok).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert!(String::from_utf8_lossy(&body).contains("restricted"));
    // Another tenant: nothing.
    let bob = token("docs-bob");
    let bme = ok(&s, "GET", "/v1/me", &bob, None).await;
    let btid = bme["personal_tenant_id"].as_str().unwrap();
    for path in [
        format!("/v1/tenants/{btid}/files/{pdf}/download"),
        format!("{}/download", file(&pdf)),
    ] {
        let (st, _, body) = download(&s, &path, &bob).await;
        assert!(
            matches!(st, StatusCode::NOT_FOUND | StatusCode::FORBIDDEN),
            "{path}: {st}"
        );
        assert!(!body.starts_with(b"%PDF"));
    }
    // With downloads turned off, nothing downloads.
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
    assert_eq!(
        download(&s, &format!("{}/download", file(&pdf)), &tok)
            .await
            .0,
        StatusCode::FORBIDDEN
    );

    // Downloads and refusals are audited.
    let audit = t.db.list_audit(&scope, 300, None).await.unwrap();
    let n = |outcome: &str| {
        audit
            .iter()
            .filter(|a| a.action == "dataset_file.download" && a.outcome == outcome)
            .count()
    };
    assert_eq!((n("success"), n("failure")), (3, 2));
}
