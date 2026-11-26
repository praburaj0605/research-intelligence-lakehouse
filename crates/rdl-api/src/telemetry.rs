//! Observability (US-1.4): structured logs always; OpenTelemetry traces and
//! metrics exported over OTLP/HTTP when `RDL_OTEL_ENABLED=true`. The collector
//! endpoint and headers come from the standard `OTEL_EXPORTER_OTLP_*`
//! variables. Incoming W3C `traceparent` headers continue the caller's trace.

use axum::extract::{MatchedPath, Request};
use axum::middleware::Next;
use axum::response::Response;
use opentelemetry::metrics::{Histogram, Meter};
use opentelemetry::trace::TracerProvider as _;
use opentelemetry::{KeyValue, global};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::metrics::SdkMeterProvider;
use opentelemetry_sdk::propagation::TraceContextPropagator;
use opentelemetry_sdk::trace::SdkTracerProvider;
use std::sync::OnceLock;
use std::time::Instant;
use tracing::Span;
use tracing_opentelemetry::OpenTelemetrySpanExt;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

pub const SERVICE_NAME: &str = "rdl-api";

/// Flushes and shuts down exporters on drop.
pub struct TelemetryGuard {
    tracer: Option<SdkTracerProvider>,
    meter: Option<SdkMeterProvider>,
}

impl Drop for TelemetryGuard {
    fn drop(&mut self) {
        if let Some(t) = self.tracer.take() {
            let _ = t.shutdown();
        }
        if let Some(m) = self.meter.take() {
            let _ = m.shutdown();
        }
    }
}

fn resource() -> Resource {
    Resource::builder()
        .with_service_name(SERVICE_NAME)
        .with_attribute(KeyValue::new("service.version", env!("CARGO_PKG_VERSION")))
        .build()
}

/// Install the global subscriber (and OTLP exporters when enabled).
pub fn init(log_json: bool, otel_enabled: bool) -> anyhow::Result<TelemetryGuard> {
    global::set_text_map_propagator(TraceContextPropagator::new());
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("info,tower_http=info"));
    let (tracer, meter, otel_layer) = if otel_enabled {
        let spans = opentelemetry_otlp::SpanExporter::builder()
            .with_http()
            .build()?;
        let tp = SdkTracerProvider::builder()
            .with_batch_exporter(spans)
            .with_resource(resource())
            .build();
        let metrics = opentelemetry_otlp::MetricExporter::builder()
            .with_http()
            .build()?;
        let mp = SdkMeterProvider::builder()
            .with_periodic_exporter(metrics)
            .with_resource(resource())
            .build();
        global::set_meter_provider(mp.clone());
        let layer = tracing_opentelemetry::layer().with_tracer(tp.tracer(SERVICE_NAME));
        (Some(tp), Some(mp), Some(layer))
    } else {
        (None, None, None)
    };
    let registry = tracing_subscriber::registry().with(filter).with(otel_layer);
    if log_json {
        registry
            .with(tracing_subscriber::fmt::layer().json())
            .try_init()?;
    } else {
        registry.with(tracing_subscriber::fmt::layer()).try_init()?;
    }
    Ok(TelemetryGuard { tracer, meter })
}

/// Root span for each request, parented to the caller's trace when a valid
/// `traceparent` header is present. Only the route template is recorded,
/// never the raw path (which contains ids) or query string.
pub fn make_span(req: &Request) -> Span {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_owned())
        .unwrap_or_else(|| "unmatched".into());
    let request_id = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let span = tracing::info_span!(
        "http.request",
        otel.name = format!("{} {}", req.method(), route),
        otel.kind = "server",
        http.request.method = %req.method(),
        http.route = %route,
        http.response.status_code = tracing::field::Empty,
        request_id = %request_id,
    );
    let parent = global::get_text_map_propagator(|p| {
        p.extract(&opentelemetry_http::HeaderExtractor(req.headers()))
    });
    let _ = span.set_parent(parent);
    span
}

fn meter() -> Meter {
    global::meter(SERVICE_NAME)
}

fn duration_histogram() -> &'static Histogram<f64> {
    static H: OnceLock<Histogram<f64>> = OnceLock::new();
    H.get_or_init(|| {
        meter()
            .f64_histogram("http.server.request.duration")
            .with_unit("s")
            .with_description("Duration of HTTP server requests")
            .build()
    })
}

/// Records `http.server.request.duration` (OTel semantic conventions) with
/// method, route template and status code. No tenant or user ids, to keep
/// metric cardinality bounded and avoid leaking identifiers.
pub async fn record_metrics(req: Request, next: Next) -> Response {
    let start = Instant::now();
    let method = req.method().to_string();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_owned())
        .unwrap_or_else(|| "unmatched".into());
    let res = next.run(req).await;
    let status = res.status().as_u16();
    Span::current().record("http.response.status_code", status);
    duration_histogram().record(
        start.elapsed().as_secs_f64(),
        &[
            KeyValue::new("http.request.method", method),
            KeyValue::new("http.route", route),
            KeyValue::new("http.response.status_code", i64::from(status)),
        ],
    );
    res
}

fn query_histogram() -> &'static Histogram<f64> {
    static H: OnceLock<Histogram<f64>> = OnceLock::new();
    H.get_or_init(|| {
        meter()
            .f64_histogram("rdl.query.duration")
            .with_unit("s")
            .with_description("Duration of SQL queries by mode and outcome (US-6.6)")
            .build()
    })
}

/// Records `rdl.query.duration` with `mode` (interactive/job) and `outcome`.
/// No tenant, user or SQL attributes (bounded cardinality, no leakage).
pub fn record_query(mode: &'static str, outcome: &'static str, elapsed: std::time::Duration) {
    query_histogram().record(
        elapsed.as_secs_f64(),
        &[
            KeyValue::new("mode", mode),
            KeyValue::new("outcome", outcome),
        ],
    );
}
