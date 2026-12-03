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
use tracing_subscriber::Layer;
use tracing_subscriber::filter::Targets;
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

fn env_filter() -> EnvFilter {
    EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,tower_http=info"))
}

/// Database statements as client spans (US-1.4). sqlx reports each statement
/// when it finishes (a `sqlx::query` event with a summary, the SQL and the
/// time taken); this layer records it as a span under the current one,
/// started that long ago, and ignores statements outside any span. The SQL carries placeholders (`$1`), never values.
pub struct DbSpans<T> {
    tracer: T,
}

impl<T> DbSpans<T> {
    pub fn new(tracer: T) -> Self {
        Self { tracer }
    }

    /// The events this layer needs (sqlx logs statements at debug).
    pub fn filter() -> Targets {
        Targets::new().with_target("sqlx::query", tracing::Level::DEBUG)
    }
}

#[derive(Default)]
struct Statement {
    summary: String,
    sql: String,
    elapsed: f64,
    rows: Option<u64>,
}

impl tracing::field::Visit for Statement {
    fn record_str(&mut self, f: &tracing::field::Field, v: &str) {
        match f.name() {
            "summary" => self.summary = v.to_string(),
            "db.statement" => self.sql = v.to_string(),
            _ => {}
        }
    }
    fn record_f64(&mut self, f: &tracing::field::Field, v: f64) {
        if f.name() == "elapsed_secs" {
            self.elapsed = v;
        }
    }
    fn record_u64(&mut self, f: &tracing::field::Field, v: u64) {
        if f.name() == "rows_returned" || f.name() == "rows_affected" {
            self.rows = Some(self.rows.unwrap_or(0) + v);
        }
    }
    fn record_debug(&mut self, f: &tracing::field::Field, v: &dyn std::fmt::Debug) {
        if f.name() == "summary" && self.summary.is_empty() {
            self.summary = format!("{v:?}").trim_matches('"').to_string();
        }
    }
}

impl<S, T> Layer<S> for DbSpans<T>
where
    S: tracing::Subscriber,
    T: opentelemetry::trace::Tracer + Send + Sync + 'static,
    T::Span: Send + Sync + 'static,
{
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        use opentelemetry::trace::{Span as _, SpanKind};
        if event.metadata().target() != "sqlx::query" {
            return;
        }
        // Only within a traced request or job: a statement outside one
        // (migrations, pool housekeeping) would be a trace of its own.
        let parent = Span::current().context();
        if !opentelemetry::trace::TraceContextExt::has_active_span(&parent) {
            return;
        }
        let mut st = Statement::default();
        event.record(&mut st);
        let end = std::time::SystemTime::now();
        let start = end
            .checked_sub(std::time::Duration::from_secs_f64(st.elapsed.max(0.0)))
            .unwrap_or(end);
        let name: String = st.summary.trim_end_matches(" …").chars().take(80).collect();
        let mut attrs = vec![
            KeyValue::new("db.system.name", "postgresql"),
            KeyValue::new("db.query.summary", name.clone()),
            KeyValue::new(
                "db.query.text",
                st.sql.chars().take(2000).collect::<String>(),
            ),
        ];
        if let Some(n) = st.rows {
            attrs.push(KeyValue::new("db.response.returned_rows", n as i64));
        }
        let mut span = self
            .tracer
            .span_builder(if name.is_empty() {
                "db".to_string()
            } else {
                name
            })
            .with_kind(SpanKind::Client)
            .with_start_time(start)
            .with_attributes(attrs)
            .start_with_context(&self.tracer, &parent);
        span.end_with_timestamp(end);
    }
}

/// Install the global subscriber (and OTLP exporters when enabled).
pub fn init(log_json: bool, otel_enabled: bool) -> anyhow::Result<TelemetryGuard> {
    global::set_text_map_propagator(TraceContextPropagator::new());
    let filter = env_filter();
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
        let layer = tracing_opentelemetry::layer()
            .with_tracer(tp.tracer(SERVICE_NAME))
            .with_filter(env_filter());
        let db = DbSpans::new(tp.tracer("rdl-db")).with_filter(DbSpans::<()>::filter());
        (Some(tp), Some(mp), Some(layer.and_then(db)))
    } else {
        (None, None, None)
    };
    // Each layer has its own filter: the statement events that become
    // database spans are not printed as logs.
    let registry = tracing_subscriber::registry().with(otel_layer);
    if log_json {
        registry
            .with(tracing_subscriber::fmt::layer().json().with_filter(filter))
            .try_init()?;
    } else {
        registry
            .with(tracing_subscriber::fmt::layer().with_filter(filter))
            .try_init()?;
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
