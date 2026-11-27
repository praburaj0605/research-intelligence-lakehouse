//! US-5.3–5.5: column meanings and join suggestions, reviewed by researchers (TD-044).

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::Request;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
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

fn csv(header: &str, rows: impl Iterator<Item = String>) -> Vec<u8> {
    let mut s = format!("{header}\n");
    for r in rows {
        s.push_str(&r);
        s.push('\n');
    }
    s.into_bytes()
}

#[tokio::test]
async fn suggestions_are_computed_from_data_and_reviewed() {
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
            let mut w = rdl_jobs::Worker::new(t, rdl_jobs::WorkerConfig::new("sug"));
            rdl_ingest::register_with(
                &mut w,
                s.storage.clone(),
                Arc::new(rdl_ingest::scan::DisabledScanner),
                rdl_ingest::IngestOptions { tables: true },
            );
            rdl_lake::job::register(&mut w, s.storage.clone(), lake.clone());
            rdl_lake::suggest::register(&mut w, lake);
            while w.run_once().await.unwrap().is_some() {}
        }
    };
    let alice = token("sug-alice");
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

    // 20 students (unique ids, weight in kg); 60 visits referring to 18 of them.
    upload(
        &s,
        &alice,
        &tid,
        &pid,
        "students.csv",
        &csv(
            "student_id,weight_kg,email",
            (1..=20).map(|i| format!("{i},{}.5,s{i}@school.example", 40 + i)),
        ),
    )
    .await;
    upload(
        &s,
        &alice,
        &tid,
        &pid,
        "visits.csv",
        &csv(
            "visit_id,student_id,visit_date",
            (1..=60).map(|i| format!("{},{},2024-01-{:02}", 1000 + i, 1 + i % 18, 1 + i % 28)),
        ),
    )
    .await;
    work().await;

    assert_eq!(
        ok(&s, "GET", &format!("{p}/suggestions"), &alice, None).await,
        json!([])
    );
    let job = ok(
        &s,
        "POST",
        &format!("{p}/suggestions/refresh"),
        &alice,
        None,
    )
    .await;
    assert_eq!(job["kind"], "project.suggest");
    // A second click while it is queued returns the same job.
    let again = ok(
        &s,
        "POST",
        &format!("{p}/suggestions/refresh"),
        &alice,
        None,
    )
    .await;
    assert_eq!(again["id"], job["id"]);
    work().await;

    let list = ok(&s, "GET", &format!("{p}/suggestions"), &alice, None).await;
    let list = list.as_array().unwrap();
    let joins: Vec<&Value> = list.iter().filter(|x| x["kind"] == "join").collect();
    assert_eq!(
        joins.len(),
        1,
        "only the student_id pair overlaps: {list:?}"
    );
    let j = joins[0];
    assert_eq!(j["proposal"]["left"]["table"], "visits");
    assert_eq!(j["proposal"]["right"]["table"], "students");
    assert_eq!(j["proposal"]["cardinality"], "many_to_one");
    assert_eq!(j["proposal"]["left_coverage"], 1.0);
    assert_eq!(j["proposal"]["right_coverage"], 0.9);
    assert!(j["confidence"].as_f64().unwrap() > 0.9, "{j}");
    let meaning = |table: &str, col: &str| {
        list.iter()
            .find(|x| {
                x["kind"] == "column_meaning"
                    && x["proposal"]["table"] == table
                    && x["proposal"]["column"] == col
            })
            .cloned()
    };
    assert_eq!(
        meaning("students", "weight_kg").unwrap()["proposal"]["unit"],
        "kg"
    );
    assert_eq!(
        meaning("students", "email").unwrap()["proposal"]["role"],
        "contact"
    );
    assert_eq!(
        meaning("visits", "visit_date").unwrap()["proposal"]["role"],
        "date"
    );
    assert_eq!(
        meaning("visits", "student_id").unwrap()["proposal"]["role"],
        "identifier"
    );
    assert!(
        !list
            .iter()
            .any(|x| x.to_string().contains("@school.example")),
        "no values stored"
    );

    // US-5.6: tables can be found by what their columns mean.
    let found = |q: &'static str| {
        let (s, alice, tid) = (s.clone(), alice.clone(), tid.clone());
        async move {
            let hits = ok(
                &s,
                "GET",
                &format!("/v1/tenants/{tid}/datasets/search?q={q}"),
                &alice,
                None,
            )
            .await;
            let mut v: Vec<String> = hits
                .as_array()
                .unwrap()
                .iter()
                .map(|h| h["alias"].as_str().unwrap().to_string())
                .collect();
            v.sort();
            v
        }
    };
    assert_eq!(found("contact").await, ["students"]);
    assert_eq!(found("kg").await, ["students"]);
    assert_eq!(found("date").await, ["visits"]);

    // Review: edit a meaning (accepted), reject the contact, accept the join.
    let w = meaning("students", "weight_kg").unwrap();
    let id = |v: &Value| v["id"].as_str().unwrap().to_string();
    let put = |sid: String, body: Value| {
        let (s, alice, tid) = (s.clone(), alice.clone(), tid.clone());
        async move {
            call(
                &s,
                "PUT",
                &format!("/v1/tenants/{tid}/suggestions/{sid}"),
                Some(&alice),
                Some(body),
            )
            .await
        }
    };
    let (st, v) = put(id(&w), json!({"status": "accepted", "unit": "g"})).await;
    assert!(st.is_success(), "{v}");
    assert_eq!(
        (v["status"].as_str(), v["decision"]["unit"].as_str()),
        (Some("accepted"), Some("g"))
    );
    assert!(v["decided_at"].is_string());
    let (st, _) = put(id(&w), json!({"status": "accepted", "role": "colour"})).await;
    assert_eq!(st.as_u16(), 422);
    let (st, _) = put(id(j), json!({"status": "accepted", "unit": "kg"})).await;
    assert_eq!(st.as_u16(), 422, "a join has no unit");
    put(
        id(&meaning("students", "email").unwrap()),
        json!({"status": "rejected"}),
    )
    .await;
    let (st, _) = put(
        id(j),
        json!({"status": "accepted", "note": "checked against the codebook"}),
    )
    .await;
    assert!(st.is_success());
    assert!(
        found("contact").await.is_empty(),
        "a rejected meaning is not searchable"
    );
    assert_eq!(found("g").await, ["students"]);

    // A refresh keeps every decision.
    ok(
        &s,
        "POST",
        &format!("{p}/suggestions/refresh"),
        &alice,
        None,
    )
    .await;
    work().await;
    let after = ok(&s, "GET", &format!("{p}/suggestions"), &alice, None).await;
    let by = |sid: &str| {
        after
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == sid)
            .cloned()
            .unwrap()
    };
    assert_eq!(by(&id(&w))["decision"]["unit"], "g");
    assert_eq!(
        by(&id(&meaning("students", "email").unwrap()))["status"],
        "rejected"
    );
    assert_eq!(by(&id(j))["status"], "accepted");
    assert_eq!(after.as_array().unwrap().len(), list.len());
    // Undo returns it to proposed.
    let (_, v) = put(id(&w), json!({"status": "proposed"})).await;
    assert_eq!(
        (
            v["status"].as_str(),
            v["decided_at"].is_null(),
            v["decision"].is_null()
        ),
        (Some("proposed"), true, true)
    );

    // Audit.
    let audit = ok(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit?limit=200"),
        &alice,
        None,
    )
    .await;
    let n = |a: &str| {
        audit["events"]
            .as_array()
            .map(|r| r.iter().filter(|x| x["action"] == a).count())
            .unwrap_or(0)
    };
    assert_eq!(n("suggestion.refresh"), 2);
    assert_eq!(n("suggestion.decide"), 4);

    // Another tenant cannot see or decide them.
    let mallory = token("sug-mallory");
    ok(&s, "GET", "/v1/me", &mallory, None).await;
    let (st, _) = call(&s, "GET", &format!("{p}/suggestions"), Some(&mallory), None).await;
    assert!(matches!(st.as_u16(), 403 | 404));
    let (st, _) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/suggestions/{}", id(j)),
        Some(&mallory),
        Some(json!({"status": "rejected"})),
    )
    .await;
    assert!(matches!(st.as_u16(), 403 | 404));

    // An archived project is read-only.
    ok(&s, "POST", &format!("{p}/archive"), &alice, None).await;
    let (st, _) = call(
        &s,
        "POST",
        &format!("{p}/suggestions/refresh"),
        Some(&alice),
        None,
    )
    .await;
    assert_eq!(st.as_u16(), 409);
    let (st, _) = put(id(j), json!({"status": "rejected"})).await;
    assert_eq!(st.as_u16(), 409);
}
