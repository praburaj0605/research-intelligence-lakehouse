//! US-5.4 / US-5.5 (TD-044): a refresh replaces proposed suggestions and
//! never changes one a researcher decided; suggestions are tenant-isolated.

#![allow(clippy::unwrap_used)]

use rdl_core::{ProjectId, TenantId, TenantScope, UserId, WorkspaceId};
use rdl_db::testing::test_db;
use rdl_db::{Db, DbError, NewProject, NewSuggestion};
use serde_json::json;

async fn tenant(db: &Db, subject: &str) -> (TenantScope, ProjectId) {
    let u = db
        .upsert_user(subject, Some(&format!("{subject}@example.org")), None)
        .await
        .unwrap();
    let t = db
        .create_org_tenant(UserId(u.id), &format!("{subject} lab"))
        .await
        .unwrap();
    let scope = db
        .resolve_scope(UserId(u.id), TenantId(t.id))
        .await
        .unwrap()
        .unwrap();
    let ws = db.create_workspace(&scope, "Main").await.unwrap();
    let p = db
        .create_project(
            &scope,
            WorkspaceId(ws.id),
            NewProject {
                title: "Study".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    (scope, ProjectId(p.id))
}

fn meaning(col: &str, unit: &str) -> NewSuggestion {
    NewSuggestion {
        kind: "column_meaning",
        subject_key: format!("t:{col}"),
        proposal: json!({"table": "t", "column": col, "role": "measure", "unit": unit}),
        confidence: 0.8,
        evidence: vec![format!("the name gives the unit {unit}")],
    }
}

#[tokio::test]
async fn refresh_keeps_decisions_and_replaces_proposals() {
    let t = test_db().await;
    let db = &t.db;
    let (scope, project) = tenant(db, "sug-db-a").await;
    let first = [
        meaning("height", "cm"),
        meaning("weight", "kg"),
        meaning("gone", "mm"),
    ];
    assert_eq!(
        db.refresh_suggestions(&scope, project, &first)
            .await
            .unwrap(),
        3
    );
    let all = db.list_suggestions(&scope, project).await.unwrap();
    let height = all.iter().find(|s| s.subject_key == "t:height").unwrap();
    db.decide_suggestion(&scope, height.id, "accepted", None)
        .await
        .unwrap();

    // The data changed: new units, and "gone" is no longer found.
    let second = [meaning("height", "m"), meaning("weight", "g")];
    assert_eq!(
        db.refresh_suggestions(&scope, project, &second)
            .await
            .unwrap(),
        1,
        "only the proposed one is updated"
    );
    let all = db.list_suggestions(&scope, project).await.unwrap();
    assert_eq!(
        all.len(),
        2,
        "a proposed suggestion whose subject is gone is removed"
    );
    let get = |k: &str| all.iter().find(|s| s.subject_key == k).unwrap();
    assert_eq!(get("t:height").status, "accepted");
    assert_eq!(
        get("t:height").proposal["unit"],
        "cm",
        "what the researcher accepted does not change under them"
    );
    assert_eq!(get("t:weight").proposal["unit"], "g");

    // Another tenant sees nothing and cannot decide.
    let (other, other_project) = tenant(db, "sug-db-b").await;
    assert!(
        db.list_suggestions(&other, project)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        db.decide_suggestion(&other, get("t:weight").id, "rejected", None)
            .await,
        Err(DbError::NotFound)
    ));
    assert!(
        db.list_suggestions(&other, other_project)
            .await
            .unwrap()
            .is_empty()
    );
}
