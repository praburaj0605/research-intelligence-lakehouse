//! Research Intelligence Lakehouse API (modular monolith entry point).

pub mod access_reviews;
pub mod activity;
pub mod agents;
pub mod ai;
pub mod audit_chain;
pub mod auth;
pub mod budgets;
pub mod config;
pub mod connectors;
pub mod design;
pub mod dns;
pub mod domains;
pub mod email;
pub mod error;
pub mod meaning;
pub mod my_data;
pub mod platform;
pub mod policy;
pub mod project_members;
pub mod query;
pub mod ratelimit;
pub mod report_shares;
pub mod reports;
mod routes;
pub mod scim;
pub mod settings;
pub mod stats;
pub mod suggestions;
pub mod support;
pub mod teams;
pub mod tenant_members;
pub mod uploads;
pub mod workspace_owners;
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
    /// Iceberg lake for queries; `None` when `lake.catalog = disabled`.
    pub lake: Option<rdl_lake::Lake>,
    /// Per-tenant query concurrency (US-6.3).
    pub query_slots: Arc<query::QuerySlots>,
    /// Request rate limiting per caller (KI-033).
    pub rate_limiter: Arc<ratelimit::RateLimiter>,
    /// Database connectors (TD-051); `None` when disabled.
    pub connectors: Option<Arc<rdl_ingest::connectors::job::ImportSettings>>,
    /// Embedding models for search by meaning (TD-068), by provider name ("" = default).
    pub embedders: Arc<std::collections::HashMap<String, Arc<dyn rdl_ai::embed::Embedder>>>,
    /// TXT lookups for domain verification (AM-2.5).
    pub dns: Arc<dyn dns::TxtResolver>,
}

impl AppState {
    pub fn new(db: Db, settings: config::Settings) -> anyhow::Result<Self> {
        settings.validate()?;
        let auth = Arc::new(auth::Authenticator::from_settings(&settings.auth)?);
        let storage = settings.storage.build()?;
        let rate_limiter = Arc::new(ratelimit::RateLimiter::new(settings.rate_limit.clone()));
        let connectors = if settings.connectors.enabled {
            Some(Arc::new(settings.connectors.import_settings()?))
        } else {
            None
        };
        let embedders = Arc::new(meaning::embedders(&settings));
        Ok(Self {
            embedders,
            connectors,
            rate_limiter,
            db,
            settings: Arc::new(settings),
            auth,
            storage,
            users: Arc::default(),
            lake: None,
            query_slots: Arc::default(),
            dns: Arc::new(dns::DohResolver::default()),
        })
    }

    /// Attach a connected lake (see `LakeSettings::connect`).
    pub fn with_lake(mut self, lake: Option<rdl_lake::Lake>) -> Self {
        self.lake = lake;
        self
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
        .merge(query::router())
        .merge(ai::router())
        .merge(stats::router())
        .merge(reports::router())
        .merge(design::router())
        .merge(suggestions::router())
        .merge(activity::router())
        .merge(project_members::router())
        .merge(settings::router())
        .merge(tenant_members::router())
        .merge(teams::router())
        .merge(workspace_owners::router())
        .merge(support::router())
        .merge(domains::router())
        .merge(policy::router())
        .merge(budgets::router())
        .merge(access_reviews::router())
        .merge(audit_chain::router())
        .merge(my_data::router())
        .merge(platform::router())
        .merge(connectors::router())
        .merge(scim::router())
        .merge(agents::router())
        .merge(report_shares::router())
        .layer(tower_http::limit::RequestBodyLimitLayer::new(max_body));
    let parts = uploads::part_router().layer(tower_http::limit::RequestBodyLimitLayer::new(
        uploads::MAX_PART_BYTES + 64 * 1024,
    ));
    let agent_large = agents::large_router().layer(tower_http::limit::RequestBodyLimitLayer::new(
        agents::LARGE_BODY_BYTES,
    ));
    let limiter = state.rate_limiter.clone();
    api.merge(parts)
        .merge(agent_large)
        .with_state(state)
        .layer(axum::middleware::from_fn_with_state(
            limiter,
            ratelimit::limit,
        ))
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
