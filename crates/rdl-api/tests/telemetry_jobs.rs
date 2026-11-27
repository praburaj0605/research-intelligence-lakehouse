//! US-1.4: background jobs are traced and measured. The job span carries
//! the kind, the handler's own spans are its children, and the job metrics
//! carry only the kind and outcome (no tenant, user or payload).

#![allow(clippy::unwrap_used)]

mod common;

use opentelemetry::global;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};
use rdl_core::{TenantId, UserId};
use serde_json::json;
use tracing_subscriber::layer::SubscriberExt;

fn token(sub: &str) -> String {
    use jsonwebtoken::{EncodingKey, Header, encode};
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600, "email": format!("{sub}@example.org") });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

#[tokio::test]
async fn jobs_are_traced_and_measured_without_tenant_labels() {
    let spans = InMemorySpanExporter::default();
    let tp = SdkTracerProvider::builder()
        .with_simple_exporter(spans.clone())
        .build();
    let metrics = InMemoryMetricExporter::default();
    let mp = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(metrics.clone()).build())
        .build();
    global::set_meter_provider(mp.clone());
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(tp.tracer("test")));
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let (s, t) = common::state_and_db(common::dev_auth()).await;
    let tok = token("tel-jobs");
    let (_, me) = common::call(&s, "GET", "/v1/me", Some(&tok), None).await;
    let tid = me["personal_tenant_id"].as_str().unwrap();
    let scope =
        t.db.resolve_scope(
            UserId(uuid::Uuid::parse_str(me["user_id"].as_str().unwrap()).unwrap()),
            TenantId(uuid::Uuid::parse_str(tid).unwrap()),
        )
        .await
        .unwrap()
        .unwrap();
    t.db.enqueue_job(
        &scope,
        rdl_db::NewJob {
            kind: "test.traced".into(),
            idempotency_key: "tel-1".into(),
            project_id: None,
            payload: json!({"secret": "payload-value"}),
            max_attempts: 1,
        },
    )
    .await
    .unwrap();

    let mut w = rdl_jobs::Worker::new(t.worker.clone(), rdl_jobs::WorkerConfig::new("tel"));
    w.register("test.traced", |_ctx| async move {
        let inner = tracing::info_span!("inner_work");
        let _g = inner.enter();
        tracing::info!("working");
        Ok(json!({"ok": true}))
    });
    assert!(w.run_once().await.unwrap().is_some());

    tp.force_flush().unwrap();
    let finished = spans.get_finished_spans().unwrap();
    let job = finished
        .iter()
        .find(|sp| sp.name == "job")
        .expect("job span exported");
    let attrs: Vec<String> = job
        .attributes
        .iter()
        .map(|kv| format!("{}={}", kv.key, kv.value))
        .collect();
    assert!(
        attrs.iter().any(|a| a == "job.kind=test.traced"),
        "{attrs:?}"
    );
    let inner = finished
        .iter()
        .find(|sp| sp.name == "inner_work")
        .expect("handler span exported");
    assert_eq!(
        inner.parent_span_id,
        job.span_context.span_id(),
        "the handler runs inside the job span"
    );
    assert_eq!(inner.span_context.trace_id(), job.span_context.trace_id());

    mp.force_flush().unwrap();
    let exported = metrics.get_finished_metrics().unwrap();
    let found: Vec<String> = exported
        .iter()
        .flat_map(|rm| {
            rm.scope_metrics()
                .flat_map(|sm| sm.metrics().map(|m| format!("{} {:?}", m.name(), m.data())))
        })
        .filter(|m| m.starts_with("rdl.job."))
        .collect();
    for name in ["rdl.job.duration", "rdl.job.queue_wait"] {
        let m = found
            .iter()
            .find(|m| m.starts_with(name))
            .unwrap_or_else(|| panic!("{name} missing: {found:?}"));
        assert!(m.contains("test.traced"), "{m}");
        assert!(
            !m.contains(tid) && !m.contains("payload-value") && !m.contains("tenant"),
            "{m}"
        );
    }
    assert!(
        found
            .iter()
            .any(|m| m.starts_with("rdl.job.duration") && m.contains("succeeded")),
        "{found:?}"
    );
}
