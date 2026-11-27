//! US-4.1, 4.2, 4.5, 4.7: resumable uploads into immutable quarantine.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{call, dev_auth, state_with};
use http_body_util::BodyExt;
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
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

async fn put_bytes(s: &AppState, uri: &str, tok: &str, body: Vec<u8>) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("PUT")
        .uri(uri)
        .header("authorization", format!("Bearer {tok}"))
        .header("content-type", "application/octet-stream")
        .body(Body::from(body))
        .unwrap();
    let res = rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    let st = res.status();
    let b = res.into_body().collect().await.unwrap().to_bytes();
    (st, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

/// Alice's personal tenant, workspace and a project.
async fn setup(s: &AppState, sub: &str) -> (String, String, String) {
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

fn bytes(n: usize, seed: u8) -> Vec<u8> {
    (0..n)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

#[tokio::test]
async fn multipart_upload_with_a_resent_part_lands_in_quarantine_and_queues_ingestion() {
    let s = state_with(dev_auth()).await;
    let (tok, tid, pid) = setup(&s, "alice").await;
    let parts = [
        bytes(3 * 1024 * 1024, 1),
        bytes(3 * 1024 * 1024, 2),
        bytes(1000, 3),
    ];
    let total: usize = parts.iter().map(Vec::len).sum();
    let (st, sess) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(&tok),
        Some(json!({"file_name": "../../Survey Results (2026).csv", "size": total})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    assert_eq!(
        sess["session"]["file_name"], "Survey_Results_2026_.csv",
        "sanitised"
    );
    assert_eq!(
        sess["session"]["original_name"],
        "../../Survey Results (2026).csv"
    );
    let uid = sess["session"]["id"].as_str().unwrap().to_string();

    // Part 2 first sent corrupted, then re-sent (resumability), parts out of order.
    let (st, _) = put_bytes(
        &s,
        &format!("/v1/tenants/{tid}/uploads/{uid}/parts/2"),
        &tok,
        bytes(3 * 1024 * 1024, 99),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "3 MB part must pass axum's default 2 MB extractor limit"
    );
    for (i, p) in parts.iter().enumerate().rev() {
        let (st, part) = put_bytes(
            &s,
            &format!("/v1/tenants/{tid}/uploads/{uid}/parts/{}", i + 1),
            &tok,
            p.clone(),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(part["sha256"], hex::encode(Sha256::digest(p)));
    }
    let (st, done) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{done}");
    let all: Vec<u8> = parts.concat();
    assert_eq!(done["file"]["sha256"], hex::encode(Sha256::digest(&all)));
    assert_eq!(done["file"]["size"], total);
    assert_eq!(done["file"]["status"], "quarantined");
    assert_eq!(done["job"]["kind"], "ingest.file");
    assert_eq!(done["job"]["status"], "queued");
    assert!(
        done["file"].get("quarantine_key").is_none(),
        "storage keys are not exposed"
    );

    // The assembled object is in the tenant's quarantine zone; staging parts are gone.
    let scope = rdl_core::TenantScope {
        tenant_id: rdl_core::TenantId(uuid::Uuid::parse_str(&tid).unwrap()),
        actor: rdl_core::UserId::new(),
        role: rdl_core::Role::Researcher,
    };
    let project = rdl_core::ProjectId(uuid::Uuid::parse_str(&pid).unwrap());
    let q = s
        .storage
        .list(&scope, project, rdl_storage::Zone::Quarantine)
        .await
        .unwrap();
    assert_eq!(q.len(), 1);
    assert!(q[0].key.ends_with("/Survey_Results_2026_.csv"));
    let k = rdl_storage::ObjectKey::new(
        &scope,
        project,
        rdl_storage::Zone::Quarantine,
        &format!("uploads/{uid}/Survey_Results_2026_.csv"),
    )
    .unwrap();
    assert_eq!(s.storage.get(&k).await.unwrap().to_vec(), all);
    assert!(
        s.storage
            .list(&scope, project, rdl_storage::Zone::Staging)
            .await
            .unwrap()
            .is_empty()
    );

    // Listing, single read, audit, and the session is closed.
    let (_, files) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/projects/{pid}/files"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(files.as_array().unwrap().len(), 1);
    let fid = done["file"]["id"].as_str().unwrap();
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/files/{fid}"),
            Some(&tok),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, audit) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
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
    assert!(
        actions.contains(&"dataset_file.upload") && actions.contains(&"job.enqueue"),
        "{actions:?}"
    );
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
            Some(&tok),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn incomplete_or_mismatched_uploads_are_rejected() {
    let s = state_with(dev_auth()).await;
    let (tok, tid, pid) = setup(&s, "alice").await;
    let (_, sess) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(&tok),
        Some(json!({"file_name":"a.csv","size": 30})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    let (st, e) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(
        (st, e["error"]["message"].as_str().unwrap()),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Invalid request: no parts uploaded."
        )
    );
    put_bytes(
        &s,
        &format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"),
        &tok,
        vec![1; 10],
    )
    .await;
    put_bytes(
        &s,
        &format!("/v1/tenants/{tid}/uploads/{uid}/parts/3"),
        &tok,
        vec![1; 10],
    )
    .await;
    let (st, e) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        e["error"]["message"]
            .as_str()
            .unwrap()
            .contains("part 2 is missing")
    );
    put_bytes(
        &s,
        &format!("/v1/tenants/{tid}/uploads/{uid}/parts/2"),
        &tok,
        vec![1; 9],
    )
    .await;
    let (st, e) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(&tok),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(
        e["error"]["message"]
            .as_str()
            .unwrap()
            .contains("29 bytes but 30")
    );
    // Bad part numbers and empty parts.
    assert_eq!(
        put_bytes(
            &s,
            &format!("/v1/tenants/{tid}/uploads/{uid}/parts/0"),
            &tok,
            vec![1]
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        put_bytes(
            &s,
            &format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"),
            &tok,
            vec![]
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // Size limits.
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(&tok),
        Some(json!({"file_name":"a.csv","size": 0})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(&tok),
        Some(json!({"file_name":"a.csv","size": 3_000_000_000_i64})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let too_big = vec![0u8; rdl_api::uploads::MAX_PART_BYTES + 64 * 1024 + 1];
    assert_eq!(
        put_bytes(
            &s,
            &format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"),
            &tok,
            too_big
        )
        .await
        .0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    // Abort closes the session.
    assert_eq!(
        call(
            &s,
            "DELETE",
            &format!("/v1/tenants/{tid}/uploads/{uid}"),
            Some(&tok),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        put_bytes(
            &s,
            &format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"),
            &tok,
            vec![1]
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn sessions_are_private_to_their_owner_and_tenant() {
    let s = state_with(dev_auth()).await;
    let (alice, tid, pid) = setup(&s, "alice").await;
    let (bob, bob_tid, bob_pid) = setup(&s, "bob").await;
    let (_, sess) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(&alice),
        Some(json!({"file_name":"a.csv","size": 3})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    // Bob, another tenant, cannot touch Alice's session through either tenant id.
    assert_eq!(
        put_bytes(
            &s,
            &format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"),
            &bob,
            vec![1, 2, 3]
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        put_bytes(
            &s,
            &format!("/v1/tenants/{bob_tid}/uploads/{uid}/parts/1"),
            &bob,
            vec![1, 2, 3]
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    // Nor start an upload into Alice's project from his own tenant.
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{bob_tid}/projects/{pid}/uploads"),
            Some(&bob),
            Some(json!({"file_name":"x.csv","size": 3}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    // A read-only member of Alice's tenant can list files but not upload, and
    // cannot use Alice's session.
    let ro = token("rita");
    call(&s, "GET", "/v1/me", Some(&ro), None).await;
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&alice),
        Some(json!({"email":"rita@example.org","role":"read_only"})),
    )
    .await;
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
            Some(&ro),
            Some(json!({"file_name":"x.csv","size": 3}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/projects/{pid}/files"),
            Some(&ro),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    let collab = token("carl");
    call(&s, "GET", "/v1/me", Some(&collab), None).await;
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&alice),
        Some(json!({"email":"carl@example.org","role":"researcher"})),
    )
    .await;
    assert_eq!(
        put_bytes(
            &s,
            &format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"),
            &collab,
            vec![1, 2, 3]
        )
        .await
        .0,
        StatusCode::NOT_FOUND,
        "sessions belong to their creator"
    );
    let _ = bob_pid;
}

#[tokio::test]
async fn profile_endpoint_returns_the_latest_profile_for_members_only() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let (tok, tid, pid) = setup(&s, "alice").await;
    let csv = b"x,y\n1,a\n2,b\n".to_vec();
    let (_, sess) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(&tok),
        Some(json!({"file_name":"t.csv","size": csv.len()})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    put_bytes(
        &s,
        &format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"),
        &tok,
        csv,
    )
    .await;
    let (_, done) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(&tok),
        None,
    )
    .await;
    let fid = done["file"]["id"].as_str().unwrap().to_string();
    let uri = format!("/v1/tenants/{tid}/files/{fid}/profile");
    assert_eq!(
        call(&s, "GET", &uri, Some(&tok), None).await.0,
        StatusCode::NOT_FOUND,
        "not profiled yet"
    );

    // Run ingestion and profiling with a worker connection to the same database.
    let mut w = rdl_jobs::Worker::new(t.worker.clone(), rdl_jobs::WorkerConfig::new("t"));
    rdl_ingest::register(
        &mut w,
        s.storage.clone(),
        std::sync::Arc::new(rdl_ingest::scan::DisabledScanner),
    );
    while w.run_once().await.unwrap().is_some() {}

    let (st, p) = call(&s, "GET", &uri, Some(&tok), None).await;
    assert_eq!(st, StatusCode::OK, "{p}");
    assert_eq!(
        (
            p["version"].as_i64(),
            p["row_count"].as_i64(),
            p["column_count"].as_i64()
        ),
        (Some(1), Some(2), Some(2))
    );
    assert_eq!(p["columns"][1]["name"], "y");
    // Reading a profile (it holds example values) is a data access (US-10.2).
    let (_, audit) = call(
        &s,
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
            .any(|a| a["action"] == "dataset_file.profile_read" && a["resource_id"] == json!(fid)),
        "{audit}"
    );
    let other = token("mallory");
    assert_eq!(
        call(&s, "GET", &uri, Some(&other), None).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn table_endpoints_return_the_files_iceberg_table_for_members_only() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let (tok, tid, pid) = setup(&s, "tabby").await;
    let csv = b"x,y\n1,a\n2,b\n3,c\n".to_vec();
    let (_, sess) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(&tok),
        Some(json!({"file_name":"t.csv","size": csv.len()})),
    )
    .await;
    let uid = sess["session"]["id"].as_str().unwrap().to_string();
    put_bytes(
        &s,
        &format!("/v1/tenants/{tid}/uploads/{uid}/parts/1"),
        &tok,
        csv,
    )
    .await;
    let (_, done) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(&tok),
        None,
    )
    .await;
    let fid = done["file"]["id"].as_str().unwrap().to_string();
    let file_uri = format!("/v1/tenants/{tid}/files/{fid}/table");
    let list_uri = format!("/v1/tenants/{tid}/projects/{pid}/tables");
    assert_eq!(
        call(&s, "GET", &file_uri, Some(&tok), None).await.0,
        StatusCode::NOT_FOUND,
        "no table yet"
    );

    let dir = tempfile::tempdir().unwrap();
    let lake = rdl_lake::LakeSettings::Memory {
        root: dir.path().to_path_buf(),
    }
    .connect()
    .await
    .unwrap()
    .unwrap();
    let mut w = rdl_jobs::Worker::new(t.worker.clone(), rdl_jobs::WorkerConfig::new("t"));
    rdl_ingest::register_with(
        &mut w,
        s.storage.clone(),
        std::sync::Arc::new(rdl_ingest::scan::DisabledScanner),
        rdl_ingest::IngestOptions { tables: true },
    );
    rdl_lake::job::register(&mut w, s.storage.clone(), lake);
    while w.run_once().await.unwrap().is_some() {}

    let (st, tbl) = call(&s, "GET", &file_uri, Some(&tok), None).await;
    assert_eq!(st, StatusCode::OK, "{tbl}");
    assert_eq!(
        (tbl["row_count"].as_i64(), tbl["column_count"].as_i64()),
        (Some(3), Some(2))
    );
    assert_eq!(tbl["dataset_file_id"], fid.as_str());
    assert!(tbl["table_name"].as_str().unwrap().starts_with("ds_"));
    assert!(
        tbl["snapshot_id"].as_str().unwrap().parse::<i64>().is_ok(),
        "snapshot id is a decimal string"
    );
    assert!(
        tbl.get("location").is_none(),
        "storage location is internal"
    );
    assert!(
        !tbl.to_string().contains("tenants/"),
        "no storage paths in the response"
    );
    let (st, list) = call(&s, "GET", &list_uri, Some(&tok), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 1);

    let other = token("mallory-t");
    call(&s, "GET", "/v1/me", Some(&other), None).await;
    assert_eq!(
        call(&s, "GET", &file_uri, Some(&other), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&s, "GET", &list_uri, Some(&other), None).await.0,
        StatusCode::NOT_FOUND
    );
}
