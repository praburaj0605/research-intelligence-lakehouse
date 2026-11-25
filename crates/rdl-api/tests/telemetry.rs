//! US-1.4: incoming W3C trace context is continued, spans carry the route
//! template (not raw ids), and the request-duration metric is recorded.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::Request;
use opentelemetry::global;
use opentelemetry::trace::TracerProvider as _;
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider};
use tower::ServiceExt;
use tracing_subscriber::layer::SubscriberExt;

#[tokio::test]
async fn traces_continue_incoming_context_and_metrics_are_recorded() {
    let spans = InMemorySpanExporter::default();
    let tp = SdkTracerProvider::builder()
        .with_simple_exporter(spans.clone())
        .build();
    let metrics = InMemoryMetricExporter::default();
    let mp = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(metrics.clone()).build())
        .build();
    global::set_meter_provider(mp.clone());
    global::set_text_map_propagator(TraceContextPropagator::new());
    let subscriber = tracing_subscriber::registry()
        .with(tracing_opentelemetry::layer().with_tracer(tp.tracer("test")));
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let s = common::state_with(common::dev_auth()).await;
    let trace_id = "4bf92f3577b34da6a3ce929d0e0e4736";
    let req = Request::builder()
        .uri("/v1/tenants/01a212be-7f3a-71ed-ab32-21aeb55f5014/workspaces")
        .header("traceparent", format!("00-{trace_id}-00f067aa0ba902b7-01"))
        .body(Body::empty())
        .unwrap();
    let res = rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    assert_eq!(res.status(), 401);
    // The request span stays open until the response body has been consumed.
    let _ = http_body_util::BodyExt::collect(res.into_body())
        .await
        .unwrap();

    tp.force_flush().unwrap();
    let finished = spans.get_finished_spans().unwrap();
    let root = finished
        .iter()
        .find(|sp| sp.name.starts_with("GET "))
        .expect("http span exported");
    assert_eq!(
        root.span_context.trace_id().to_string(),
        trace_id,
        "must continue caller's trace"
    );
    assert_eq!(
        root.name, "GET /v1/tenants/{tenant_id}/workspaces",
        "route template, not raw ids"
    );
    let attrs: Vec<String> = root
        .attributes
        .iter()
        .map(|kv| format!("{}={}", kv.key, kv.value))
        .collect();
    assert!(
        attrs.iter().any(|a| a == "http.response.status_code=401"),
        "{attrs:?}"
    );
    assert!(
        !attrs.iter().any(|a| a.contains("01a212be")),
        "raw ids must not be in span attributes: {attrs:?}"
    );

    mp.force_flush().unwrap();
    let exported = metrics.get_finished_metrics().unwrap();
    let names: Vec<String> = exported
        .iter()
        .flat_map(|rm| {
            rm.scope_metrics()
                .flat_map(|sm| sm.metrics().map(|m| m.name().to_string()))
        })
        .collect();
    assert!(
        names.iter().any(|n| n == "http.server.request.duration"),
        "{names:?}"
    );
}
