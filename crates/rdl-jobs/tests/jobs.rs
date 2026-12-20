//! JOB-1 / US-2.4: durable jobs with retained tenant scope.

#![allow(clippy::unwrap_used)]

use rdl_core::{ProjectId, Role, TenantId, TenantScope, UserId, WorkspaceId};
use rdl_db::testing::{TestDb, test_db};
use rdl_db::{DbError, NewJob};
use rdl_jobs::{JobError, Processed, Worker, WorkerConfig};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

async fn org(t: &TestDb, sub: &str) -> (TenantScope, ProjectId) {
    let u =
        t.db.upsert_user(sub, Some(&format!("{sub}@example.org")), None)
            .await
            .unwrap();
    let tenant =
        t.db.create_org_tenant(UserId(u.id), &format!("{sub} lab"))
            .await
            .unwrap();
    let s =
        t.db.resolve_scope(UserId(u.id), TenantId(tenant.id))
            .await
            .unwrap()
            .unwrap();
    let ws = t.db.create_workspace(&s, "Main").await.unwrap();
    let p =
        t.db.create_project(
            &s,
            WorkspaceId(ws.id),
            rdl_db::NewProject {
                title: "P".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    (s, ProjectId(p.id))
}

fn new_job(kind: &str, key: &str) -> NewJob {
    NewJob {
        kind: kind.into(),
        idempotency_key: key.into(),
        project_id: None,
        payload: serde_json::json!({"n": 1}),
        max_attempts: 3,
    }
}

fn cfg(id: &str) -> WorkerConfig {
    let mut c = WorkerConfig::new(id);
    c.heartbeat = Duration::from_millis(50);
    c.lease = Duration::from_secs(5);
    c
}

/// Make every queued job runnable now (skips backoff in tests).
async fn make_runnable(t: &TestDb) {
    sqlx::query("UPDATE jobs SET run_after = now() WHERE status = 'queued'")
        .execute(t.admin.pool())
        .await
        .unwrap();
}

#[tokio::test]
async fn enqueue_is_idempotent_and_audited_once() {
    let t = test_db().await;
    let (s, _) = org(&t, "alice").await;
    let (a, created_a) =
        t.db.enqueue_job(&s, new_job("test.echo", "k1"))
            .await
            .unwrap();
    let (b, created_b) =
        t.db.enqueue_job(&s, new_job("test.echo", "k1"))
            .await
            .unwrap();
    assert!(created_a && !created_b);
    assert_eq!(a.id, b.id);
    assert_eq!(a.status, "queued");
    let n =
        t.db.list_audit(&s, 50, None)
            .await
            .unwrap()
            .iter()
            .filter(|e| e.action == "job.enqueue")
            .count();
    assert_eq!(n, 1);
}

#[tokio::test]
async fn handler_runs_with_the_enqueuing_actors_scope_and_result_is_stored() {
    let t = test_db().await;
    let (s, project) = org(&t, "alice").await;
    let mut j = new_job("test.echo", "k1");
    j.project_id = Some(project);
    let (job, _) = t.db.enqueue_job(&s, j).await.unwrap();
    let seen = Arc::new(Mutex::new(None));
    let mut w = Worker::new(t.worker.clone(), cfg("w1"));
    let seen2 = seen.clone();
    w.register("test.echo", move |ctx| {
        let seen = seen2.clone();
        async move {
            // Tenant data is reachable through the rebuilt scope...
            let p = ctx
                .db
                .get_project(&ctx.scope, ProjectId(ctx.job.project_id.unwrap()))
                .await
                .unwrap();
            *seen.lock().unwrap() = Some((
                ctx.scope.tenant_id,
                ctx.scope.actor,
                ctx.scope.role,
                p.title,
            ));
            ctx.set_progress(0.5);
            Ok(serde_json::json!({ "echo": ctx.job.payload["n"] }))
        }
    });
    let (_, outcome) = w.run_once().await.unwrap().unwrap();
    assert_eq!(outcome, Processed::Succeeded);
    let (tenant, actor, role, title) = seen.lock().unwrap().clone().unwrap();
    assert_eq!(
        (tenant, actor, role, title.as_str()),
        (s.tenant_id, s.actor, Role::TenantAdmin, "P")
    );
    let done = t.db.get_job(&s, job.id).await.unwrap();
    assert_eq!(done.status, "succeeded");
    assert_eq!(done.result, Some(serde_json::json!({"echo": 1})));
    assert_eq!(done.progress, Some(1.0));
    assert_eq!(done.attempts, 1);
    assert!(done.finished_at.is_some());
    assert!(w.run_once().await.unwrap().is_none(), "queue drained");
}

#[tokio::test]
async fn retryable_failure_backs_off_then_succeeds() {
    let t = test_db().await;
    let (s, _) = org(&t, "alice").await;
    let (job, _) =
        t.db.enqueue_job(&s, new_job("test.flaky", "k1"))
            .await
            .unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let mut w = Worker::new(t.worker.clone(), cfg("w1"));
    let c = calls.clone();
    w.register("test.flaky", move |_| {
        let c = c.clone();
        async move {
            if c.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(JobError::retryable("temporary outage"))
            } else {
                Ok(serde_json::json!({}))
            }
        }
    });
    assert_eq!(w.run_once().await.unwrap().unwrap().1, Processed::Retrying);
    let j = t.db.get_job(&s, job.id).await.unwrap();
    assert_eq!((j.status.as_str(), j.attempts), ("queued", 1));
    assert_eq!(j.error.as_deref(), Some("temporary outage"));
    let delay = (j.run_after - chrono_now(&t).await).num_seconds();
    assert!((3..=6).contains(&delay), "first backoff ≈ 5 s, got {delay}");
    assert!(
        w.run_once().await.unwrap().is_none(),
        "not runnable during backoff"
    );
    make_runnable(&t).await;
    assert_eq!(w.run_once().await.unwrap().unwrap().1, Processed::Succeeded);
    let j = t.db.get_job(&s, job.id).await.unwrap();
    assert_eq!(
        (j.status.as_str(), j.attempts, j.error),
        ("succeeded", 2, None)
    );
}

async fn chrono_now(t: &TestDb) -> chrono::DateTime<chrono::Utc> {
    sqlx::query_scalar("SELECT now()")
        .fetch_one(t.admin.pool())
        .await
        .unwrap()
}

#[tokio::test]
async fn permanent_failure_and_exhausted_retries_fail_terminally_and_are_audited() {
    let t = test_db().await;
    let (s, _) = org(&t, "alice").await;
    let (perm, _) =
        t.db.enqueue_job(&s, new_job("test.bad", "perm"))
            .await
            .unwrap();
    let mut j = new_job("test.flaky", "exhaust");
    j.max_attempts = 2;
    let (exh, _) = t.db.enqueue_job(&s, j).await.unwrap();
    let mut w = Worker::new(t.worker.clone(), cfg("w1"));
    w.register("test.bad", |_| async {
        Err(JobError::permanent("file is not valid CSV"))
    });
    w.register("test.flaky", |_| async {
        Err(JobError::retryable("still down"))
    });
    for _ in 0..4 {
        make_runnable(&t).await;
        if w.run_once().await.unwrap().is_none() {
            break;
        }
    }
    let p = t.db.get_job(&s, perm.id).await.unwrap();
    assert_eq!((p.status.as_str(), p.attempts), ("failed", 1));
    let e = t.db.get_job(&s, exh.id).await.unwrap();
    assert_eq!((e.status.as_str(), e.attempts), ("failed", 2));
    let fails: Vec<_> =
        t.db.list_audit(&s, 50, None)
            .await
            .unwrap()
            .into_iter()
            .filter(|a| a.action == "job.fail")
            .collect();
    assert_eq!(fails.len(), 2);
    assert!(
        fails
            .iter()
            .all(|f| f.outcome == "failure" && f.actor_id == Some(s.actor.as_uuid()))
    );
}

#[tokio::test]
async fn concurrent_workers_never_run_a_job_twice() {
    let t = test_db().await;
    let (s, _) = org(&t, "alice").await;
    for i in 0..30 {
        t.db.enqueue_job(&s, new_job("test.count", &format!("k{i}")))
            .await
            .unwrap();
    }
    let ran = Arc::new(Mutex::new(Vec::new()));
    let mut handles = vec![];
    for wid in 0..4 {
        let mut w = Worker::new(t.worker.clone(), cfg(&format!("w{wid}")));
        let ran = ran.clone();
        w.register("test.count", move |ctx| {
            let ran = ran.clone();
            async move {
                ran.lock().unwrap().push(ctx.job.id);
                tokio::time::sleep(Duration::from_millis(5)).await;
                Ok(serde_json::json!({}))
            }
        });
        handles.push(tokio::spawn(async move {
            while w.run_once().await.unwrap().is_some() {}
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
    let ran = ran.lock().unwrap();
    let unique: HashSet<_> = ran.iter().collect();
    assert_eq!(ran.len(), 30, "every job ran");
    assert_eq!(unique.len(), 30, "no job ran twice");
}

#[tokio::test]
async fn expired_lease_is_recovered_and_the_stale_worker_is_fenced_out() {
    let t = test_db().await;
    let (s, _) = org(&t, "alice").await;
    let (job, _) =
        t.db.enqueue_job(&s, new_job("test.echo", "k1"))
            .await
            .unwrap();
    // Worker A claims with a 1 s lease and then "crashes".
    let claimed = t
        .worker
        .claim_job("crashed-worker", &["test.echo".into()], 1)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, job.id);
    tokio::time::sleep(Duration::from_millis(1300)).await;
    let mut b = Worker::new(t.worker.clone(), cfg("w-b"));
    b.register("test.echo", |_| async {
        Ok(serde_json::json!({"by": "b"}))
    });
    assert_eq!(b.run_once().await.unwrap().unwrap().1, Processed::Succeeded);
    let j = t.db.get_job(&s, job.id).await.unwrap();
    assert_eq!((j.status.as_str(), j.attempts), ("succeeded", 2));
    // The stale worker wakes up: none of its writes may land.
    assert!(matches!(
        t.worker
            .complete_job(job.id, "crashed-worker", &serde_json::json!({}))
            .await,
        Err(DbError::LeaseLost)
    ));
    assert!(matches!(
        t.worker
            .heartbeat_job(job.id, "crashed-worker", 5, None)
            .await,
        Err(DbError::LeaseLost)
    ));
    assert_eq!(
        t.db.get_job(&s, job.id).await.unwrap().result,
        Some(serde_json::json!({"by": "b"}))
    );
}

#[tokio::test]
async fn cancelling_a_queued_job_prevents_it_from_running() {
    let t = test_db().await;
    let (s, _) = org(&t, "alice").await;
    let (job, _) =
        t.db.enqueue_job(&s, new_job("test.echo", "k1"))
            .await
            .unwrap();
    let c = t.db.cancel_job(&s, job.id).await.unwrap();
    assert_eq!(c.status, "cancelled");
    let mut w = Worker::new(t.worker.clone(), cfg("w1"));
    w.register("test.echo", |_| async { panic!("must not run") });
    assert!(w.run_once().await.unwrap().is_none());
    // Idempotent; audited.
    assert_eq!(
        t.db.cancel_job(&s, job.id).await.unwrap().status,
        "cancelled"
    );
    assert!(
        t.db.list_audit(&s, 50, None)
            .await
            .unwrap()
            .iter()
            .any(|e| e.action == "job.cancel")
    );
}

#[tokio::test]
async fn cancelling_a_running_job_stops_it_at_the_next_heartbeat() {
    let t = test_db().await;
    let (s, _) = org(&t, "alice").await;
    let (job, _) =
        t.db.enqueue_job(&s, new_job("test.slow", "k1"))
            .await
            .unwrap();
    let finished = Arc::new(AtomicUsize::new(0));
    let mut w = Worker::new(t.worker.clone(), cfg("w1"));
    let f = finished.clone();
    w.register("test.slow", move |_| {
        let f = f.clone();
        async move {
            tokio::time::sleep(Duration::from_secs(30)).await;
            f.fetch_add(1, Ordering::SeqCst);
            Ok(serde_json::json!({}))
        }
    });
    let db = t.db.clone();
    let s2 = s.clone();
    let canceller = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        db.cancel_job(&s2, job.id).await.unwrap()
    });
    let started = std::time::Instant::now();
    let (_, outcome) = w.run_once().await.unwrap().unwrap();
    assert_eq!(
        canceller.await.unwrap().status,
        "running",
        "flagged while running"
    );
    assert_eq!(outcome, Processed::Cancelled);
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "stopped promptly"
    );
    assert_eq!(finished.load(Ordering::SeqCst), 0, "handler was aborted");
    assert_eq!(t.db.get_job(&s, job.id).await.unwrap().status, "cancelled");
}

#[tokio::test]
async fn revoked_access_stops_queued_work() {
    let t = test_db().await;
    let (admin_scope, _) = org(&t, "alice").await;
    let bob =
        t.db.upsert_user("bob", Some("bob@example.org"), None)
            .await
            .unwrap();
    t.db.invite_member(&admin_scope, "bob@example.org", Role::Researcher)
        .await
        .unwrap();
    t.db.accept_invitations(UserId(bob.id), "bob@example.org", None)
        .await
        .unwrap();
    let bob_scope =
        t.db.resolve_scope(UserId(bob.id), admin_scope.tenant_id)
            .await
            .unwrap()
            .unwrap();
    let (job, _) =
        t.db.enqueue_job(&bob_scope, new_job("test.echo", "k1"))
            .await
            .unwrap();
    sqlx::query("DELETE FROM memberships WHERE user_id = $1")
        .bind(bob.id)
        .execute(t.admin.pool())
        .await
        .unwrap();
    let mut w = Worker::new(t.worker.clone(), cfg("w1"));
    w.register("test.echo", |_| async {
        panic!("must not run for a revoked actor")
    });
    assert_eq!(w.run_once().await.unwrap().unwrap().1, Processed::Failed);
    let j = t.db.get_job(&admin_scope, job.id).await.unwrap();
    assert_eq!(j.status, "failed");
    assert!(j.error.unwrap().contains("no longer has access"));
}

#[tokio::test]
async fn job_rows_are_tenant_isolated_for_the_api_role() {
    let t = test_db().await;
    let (sa, _) = org(&t, "alice").await;
    let (sb, pb) = org(&t, "bob").await;
    let (jb, _) =
        t.db.enqueue_job(&sb, new_job("test.echo", "k1"))
            .await
            .unwrap();
    assert!(matches!(
        t.db.get_job(&sa, jb.id).await,
        Err(DbError::NotFound)
    ));
    assert!(matches!(
        t.db.cancel_job(&sa, jb.id).await,
        Err(DbError::NotFound)
    ));
    assert!(t.db.list_jobs(&sa, 50).await.unwrap().is_empty());
    // A job in tenant A cannot reference tenant B's project.
    let mut j = new_job("test.echo", "k2");
    j.project_id = Some(pb);
    assert!(matches!(
        t.db.enqueue_job(&sa, j).await,
        Err(DbError::NotFound)
    ));
    // Same idempotency key in another tenant is a different job.
    let (ja, created) =
        t.db.enqueue_job(&sa, new_job("test.echo", "k1"))
            .await
            .unwrap();
    assert!(created && ja.id != jb.id);
    // API role without context sees no jobs; the worker role sees the whole queue.
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs")
        .fetch_one(t.db.pool())
        .await
        .unwrap();
    assert_eq!(n, 0);
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs")
        .fetch_one(t.worker.pool())
        .await
        .unwrap();
    assert_eq!(n, 2);
    // ...but the worker role still cannot read tenant data without a scope.
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM projects")
        .fetch_one(t.worker.pool())
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[tokio::test]
async fn panicking_handler_is_retried_and_progress_is_reported() {
    let t = test_db().await;
    let (s, _) = org(&t, "alice").await;
    let (job, _) =
        t.db.enqueue_job(&s, new_job("test.panic", "k1"))
            .await
            .unwrap();
    let (job2, _) =
        t.db.enqueue_job(&s, new_job("test.progress", "k2"))
            .await
            .unwrap();
    let mut w = Worker::new(t.worker.clone(), cfg("w1"));
    w.register("test.panic", |_| async { panic!("boom") });
    let progress_seen = Arc::new(Mutex::new(None));
    let db = t.db.clone();
    let s2 = s.clone();
    let ps = progress_seen.clone();
    w.register("test.progress", move |ctx| {
        let (db, s2, ps) = (db.clone(), s2.clone(), ps.clone());
        async move {
            ctx.set_progress(0.4);
            tokio::time::sleep(Duration::from_millis(200)).await;
            *ps.lock().unwrap() = db.get_job(&s2, ctx.job.id).await.unwrap().progress;
            Ok(serde_json::json!({}))
        }
    });
    let mut outcomes = vec![];
    while let Some((j, o)) = w.run_once().await.unwrap() {
        outcomes.push((j.id, o));
    }
    assert!(outcomes.contains(&(job.id, Processed::Retrying)));
    assert!(outcomes.contains(&(job2.id, Processed::Succeeded)));
    assert_eq!(
        *progress_seen.lock().unwrap(),
        Some(0.4),
        "progress persisted by heartbeat"
    );
    assert_eq!(
        t.db.get_job(&s, job.id).await.unwrap().error.as_deref(),
        Some("job handler panicked")
    );
}

/// AM-1.7 (KI-047): a suspended organisation's queued jobs wait; reinstating releases them.
#[tokio::test]
async fn suspended_organisations_jobs_are_not_claimed() {
    let t = test_db().await;
    let (s, _) = org(&t, "alice").await;
    t.db.enqueue_job(&s, new_job("test.echo", "k1"))
        .await
        .unwrap();
    make_runnable(&t).await;
    let set = |status: &'static str| {
        let admin = t.admin.pool().clone();
        let id = s.tenant_id.as_uuid();
        async move {
            sqlx::query("UPDATE tenants SET status = $2 WHERE id = $1")
                .bind(id)
                .bind(status)
                .execute(&admin)
                .await
                .unwrap();
        }
    };
    let kinds = vec!["test.echo".to_string()];
    for status in ["suspended", "pending_deletion"] {
        set(status).await;
        assert!(
            t.worker.claim_job("w", &kinds, 30).await.unwrap().is_none(),
            "{status}"
        );
    }
    set("active").await;
    assert!(t.worker.claim_job("w", &kinds, 30).await.unwrap().is_some());
}
