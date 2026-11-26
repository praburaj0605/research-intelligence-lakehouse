//! US-10.3: archive (read-only), restore, erasure and retention.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use rdl_core::{ProjectId, TenantId, UserId};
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

async fn upload(s: &AppState, tok: &str, tid: &str, pid: &str) -> StatusCode {
    let csv = b"school,score\nNorth,70\nSouth,64\n".to_vec();
    let (st, sess) = call(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/projects/{pid}/uploads"),
        Some(tok),
        Some(json!({"file_name": "s.csv", "size": csv.len()})),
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
        .body(Body::from(csv))
        .unwrap();
    rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    call(
        s,
        "POST",
        &format!("/v1/tenants/{tid}/uploads/{uid}/complete"),
        Some(tok),
        None,
    )
    .await
    .0
}

#[tokio::test]
async fn archive_restore_delete_and_retention() {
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
            let mut w = rdl_jobs::Worker::new(t, rdl_jobs::WorkerConfig::new("ret"));
            rdl_ingest::register_with(
                &mut w,
                s.storage.clone(),
                Arc::new(rdl_ingest::scan::DisabledScanner),
                rdl_ingest::IngestOptions { tables: true },
            );
            rdl_lake::job::register(&mut w, s.storage.clone(), lake.clone());
            rdl_lake::retention::register(&mut w, s.storage.clone(), Some(lake));
            while w.run_once().await.unwrap().is_some() {}
        }
    };
    let alice = token("ret-alice");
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
        Some(json!({"title": "Old study"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let p = format!("/v1/tenants/{tid}/projects/{pid}");
    assert!(upload(&s, &alice, &tid, &pid).await.is_success());

    // Not while its jobs run.
    let (st, r) = call(&s, "POST", &format!("{p}/archive"), Some(&alice), None).await;
    assert_eq!(st, StatusCode::CONFLICT, "{r}");
    work().await;
    let tables = ok(&s, "GET", &format!("{p}/tables"), &alice, None).await;
    assert_eq!(tables.as_array().unwrap().len(), 1);
    let scope =
        t.db.resolve_scope(
            UserId(uuid::Uuid::parse_str(me["user_id"].as_str().unwrap()).unwrap()),
            TenantId(uuid::Uuid::parse_str(&tid).unwrap()),
        )
        .await
        .unwrap()
        .unwrap();
    let project = ProjectId(uuid::Uuid::parse_str(&pid).unwrap());
    let objects = |s: AppState, scope: rdl_core::TenantScope| async move {
        let mut n = 0;
        for z in [
            rdl_storage::Zone::Raw,
            rdl_storage::Zone::Staging,
            rdl_storage::Zone::Quarantine,
            rdl_storage::Zone::Artifacts,
        ] {
            n += s.storage.list(&scope, project, z).await.unwrap().len();
        }
        n
    };
    assert!(objects(s.clone(), scope.clone()).await > 0);

    // Archived: readable, read-only.
    let v = ok(&s, "POST", &format!("{p}/archive"), &alice, None).await;
    assert!(v["archived_at"].is_string());
    assert_eq!(
        call(&s, "POST", &format!("{p}/archive"), Some(&alice), None)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(&s, "GET", &format!("{p}/files"), Some(&alice), None)
            .await
            .0,
        StatusCode::OK
    );
    let (st, r) = call(
        &s,
        "POST",
        &format!("{p}/reports"),
        Some(&alice),
        Some(json!({"title": "R"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{r}");
    assert!(r["error"]["message"].as_str().unwrap().contains("archived"));
    assert_eq!(upload(&s, &alice, &tid, &pid).await, StatusCode::CONFLICT);
    let (st, _) = call(
        &s,
        "PATCH",
        &format!(
            "/v1/tenants/{tid}/tables/{}",
            tables[0]["id"].as_str().unwrap()
        ),
        Some(&alice),
        Some(json!({"title": "x"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "content edits are refused too");

    // Restore, then archive again.
    ok(&s, "POST", &format!("{p}/restore"), &alice, None).await;
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("{p}/reports"),
            Some(&alice),
            Some(json!({"title": "R"}))
        )
        .await
        .0,
        StatusCode::CREATED
    );
    ok(&s, "POST", &format!("{p}/archive"), &alice, None).await;

    // Deletion: confirmed by title, irreversible, erases tables, files and rows.
    let (st, _) = call(
        &s,
        "POST",
        &format!("{p}/deletion"),
        Some(&alice),
        Some(json!({"confirm_title": "old study"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let (st, d) = call(
        &s,
        "POST",
        &format!("{p}/deletion"),
        Some(&alice),
        Some(json!({"confirm_title": "Old study", "reason": "Study closed"})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{d}");
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("{p}/deletion"),
            Some(&alice),
            Some(json!({"confirm_title": "Old study"}))
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(&s, "POST", &format!("{p}/restore"), Some(&alice), None)
            .await
            .0,
        StatusCode::CONFLICT,
        "no restore once deletion is requested"
    );
    work().await;
    assert_eq!(
        call(&s, "GET", &p, Some(&alice), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        objects(s.clone(), scope.clone()).await,
        0,
        "every stored object is gone"
    );
    let job = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/jobs/{}", d["job_id"].as_str().unwrap()),
        &alice,
        None,
    )
    .await;
    assert_eq!(job["status"], "succeeded", "{job}");
    let audit = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit?limit=100"),
        &alice,
        None,
    )
    .await;
    let ev = audit["events"].as_array().unwrap();
    let done = ev
        .iter()
        .find(|e| e["action"] == "project.delete")
        .expect("deletion audited");
    assert_eq!(done["metadata"]["tables_purged"], 1);
    assert!(done["metadata"]["objects_deleted"].as_u64().unwrap() > 0);
    for a in [
        "project.archive",
        "project.restore",
        "project.delete_request",
    ] {
        assert!(
            ev.iter().any(|e| e["action"] == a),
            "{a} kept in the audit trail"
        );
    }
    // The table's lake files are gone too.
    fn walk(d: &std::path::Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            if e.path().is_dir() {
                walk(&e.path(), out);
            } else {
                // Only files count: a local filesystem keeps empty directories.
                out.push(e.path().to_string_lossy().into_owned());
            }
        }
    }
    let mut paths = Vec::new();
    walk(dir.path(), &mut paths);
    let simple = uuid::Uuid::parse_str(&pid).unwrap().simple().to_string();
    assert!(
        !paths
            .iter()
            .any(|x| x.contains(&pid) || x.contains(&simple)),
        "lake files remain: {paths:?}"
    );

    // Retention: archived longer than the tenant keeps them → queued by the sweep.
    let q = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/quotas"),
        &alice,
        None,
    )
    .await;
    let mut q2 = q.clone();
    q2["archive_retention_days"] = json!(30);
    ok(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/quotas"),
        &alice,
        Some(q2),
    )
    .await;
    let old = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        &alice,
        Some(json!({"title": "Expired"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let fresh = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces/{wid}/projects"),
        &alice,
        Some(json!({"title": "Recent"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    for id in [&old, &fresh] {
        ok(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/projects/{id}/archive"),
            &alice,
            None,
        )
        .await;
    }
    sqlx::query("UPDATE projects SET archived_at = now() - interval '31 days' WHERE id = $1")
        .bind(uuid::Uuid::parse_str(&old).unwrap())
        .execute(t.admin.pool())
        .await
        .unwrap();
    assert_eq!(rdl_lake::retention::sweep(&t.worker).await.unwrap(), 1);
    assert_eq!(
        rdl_lake::retention::sweep(&t.worker).await.unwrap(),
        0,
        "queued once"
    );
    work().await;
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/projects/{old}"),
            Some(&alice),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/projects/{fresh}"),
            Some(&alice),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
}
