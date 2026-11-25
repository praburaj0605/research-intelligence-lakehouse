//! Research Intelligence Lakehouse API (modular monolith entry point).

pub mod auth;
pub mod config;
pub mod error;
mod routes;
pub mod uploads;
pub use routes::ApiDoc;
pub mod telemetry;

use axum::Router;
use rdl_db::Db;
use std::sync::Arc;
use std::time::Duration;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::trace::TraceLayer;

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub settings: Arc<config::Settings>,
    pub auth: Arc<auth::Authenticator>,
    pub storage: rdl_storage::Storage,
    pub users: Arc<auth::user_cache::UserCache>,
}

impl AppState {
    pub fn new(db: Db, settings: config::Settings) -> anyhow::Result<Self> {
        settings.validate()?;
        let auth = Arc::new(auth::Authenticator::from_settings(&settings.auth)?);
        let storage = settings.storage.build()?;
        Ok(Self {
            db,
            settings: Arc::new(settings),
            auth,
            storage,
            users: Arc::default(),
        })
    }
}

/// Make the request id visible to the data layer so audit rows carry it.
async fn request_id_scope(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    let id = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.chars().take(128).collect::<String>())
        .unwrap_or_default();
    rdl_db::with_request_id(id, next.run(req)).await
}

pub fn app(state: AppState) -> Router {
    let timeout = Duration::from_secs(state.settings.request_timeout_secs);
    let max_body = state.settings.max_body_bytes;
    let api = routes::router()
        .merge(uploads::router())
        .layer(tower_http::limit::RequestBodyLimitLayer::new(max_body));
    let parts = uploads::part_router().layer(tower_http::limit::RequestBodyLimitLayer::new(
        uploads::MAX_PART_BYTES + 64 * 1024,
    ));
    api.merge(parts)
        .with_state(state)
        // route_layer: runs after routing, so MatchedPath is available.
        .route_layer(axum::middleware::from_fn(telemetry::record_metrics))
        .layer(axum::middleware::from_fn(request_id_scope))
        .layer(tower_http::timeout::TimeoutLayer::with_status_code(
            axum::http::StatusCode::REQUEST_TIMEOUT,
            timeout,
        ))
        .layer(TraceLayer::new_for_http().make_span_with(telemetry::make_span))
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
}
