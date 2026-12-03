//! US-1.4: database statements appear as client spans in the request's
//! trace, with the SQL's placeholders and never the values bound to them.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::Request;
use jsonwebtoken::{EncodingKey, Header, encode};
use opentelemetry::trace::{SpanKind, TracerProvider as _};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};
use rdl_api::telemetry::DbSpans;
use tower::ServiceExt;
use tracing_subscriber::Layer;
use tracing_subscriber::layer::SubscriberExt;

#[tokio::test]
async fn database_statements_are_spans_in_the_request_trace() {
    let spans = InMemorySpanExporter::default();
    let tp = SdkTracerProvider::builder()
        .with_simple_exporter(spans.clone())
        .build();
    opentelemetry::global::set_text_map_propagator(TraceContextPropagator::new());
    let subscriber = tracing_subscriber::registry()
        .with(
            tracing_opentelemetry::layer()
                .with_tracer(tp.tracer("test"))
                .with_filter(tracing_subscriber::filter::LevelFilter::INFO),
        )
        .with(DbSpans::new(tp.tracer("rdl-db")).with_filter(DbSpans::<()>::filter()));
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let s = common::state_with(common::dev_auth()).await;
    let email = "db-spans-unique@example.org";
    let claims = serde_json::json!({ "sub": "db-spans", "iss": "rdl-test", "aud": "rdl-api",
        "exp": common::now() + 3600, "email": email });
    let tok = encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap();
    let trace_id = "5bf92f3577b34da6a3ce929d0e0e4736";
    let req = Request::builder()
        .uri("/v1/me")
        .header("authorization", format!("Bearer {tok}"))
        .header("traceparent", format!("00-{trace_id}-00f067aa0ba902b7-01"))
        .body(Body::empty())
        .unwrap();
    let res = rdl_api::app(s).oneshot(req).await.unwrap();
    assert_eq!(res.status(), 200);
    let _ = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap();

    tp.force_flush().unwrap();
    let finished = spans.get_finished_spans().unwrap();
    let root = finished.iter().find(|sp| sp.name == "GET /v1/me").unwrap();
    let db: Vec<_> = finished
        .iter()
        .filter(|sp| sp.span_kind == SpanKind::Client)
        .collect();
    assert!(
        !db.is_empty(),
        "no database spans: {:?}",
        finished.iter().map(|s| &s.name).collect::<Vec<_>>()
    );
    for sp in &db {
        assert_eq!(
            sp.span_context.trace_id().to_string(),
            trace_id,
            "{}",
            sp.name
        );
        assert!(sp.start_time <= sp.end_time);
        let attr = |k: &str| {
            sp.attributes
                .iter()
                .find(|kv| kv.key.as_str() == k)
                .map(|kv| kv.value.to_string())
        };
        assert_eq!(attr("db.system.name").as_deref(), Some("postgresql"));
        let text = attr("db.query.text").unwrap();
        assert!(!text.contains(email), "a bound value leaked: {text}");
    }
    // The statement that looks the user up binds the email: placeholders only.
    assert!(
        db.iter()
            .any(|sp| sp.attributes.iter().any(
                |kv| kv.key.as_str() == "db.query.text" && kv.value.to_string().contains("$1")
            )),
        "expected parameterised SQL"
    );
    // Database spans hang under the request (directly or through its children).
    let ids: Vec<_> = finished
        .iter()
        .map(|sp| sp.span_context.span_id())
        .collect();
    assert!(
        db.iter().all(|sp| ids.contains(&sp.parent_span_id)
            || sp.parent_span_id == root.span_context.span_id())
    );
}
