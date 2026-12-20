//! Tamper evidence for the audit log (AM-5.5, TD-078): export events with
//! their chain hashes, and have the database recompute the chain.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::routes::scope_for;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use rdl_core::Action;
use rdl_db::ChainedAuditRecord;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/tenants/{tenant_id}/audit/export", get(export))
        .route("/v1/tenants/{tenant_id}/audit/verify", get(verify))
}

#[derive(Deserialize, IntoParams)]
pub struct ExportQuery {
    /// Return events after this chain position (default 0).
    after_seq: Option<i64>,
    /// At most this many events (1-1000, default 500).
    limit: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct ExportPage {
    events: Vec<ChainedAuditRecord>,
    /// Pass as `after_seq` for the next page; absent at the end.
    next_after_seq: Option<i64>,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/audit/export", tag = "audit",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ExportQuery),
    responses((status = 200, description = "Events oldest first, with chain hashes, for an external archive or SIEM", body = ExportPage),
              (status = 403, body = crate::error::ErrorBody)))]
pub async fn export(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Query(q): Query<ExportQuery>,
) -> ApiResult<Json<ExportPage>> {
    let scope = scope_for(&s, &u, tenant_id, Action::AuditRead).await?;
    let limit = q.limit.unwrap_or(500).clamp(1, 1000);
    let events =
        s.db.audit_export(&scope, q.after_seq.unwrap_or(0), limit)
            .await?;
    let next = (events.len() as i64 == limit)
        .then(|| events.last().map(|e| e.seq))
        .flatten();
    Ok(Json(ExportPage {
        events,
        next_after_seq: next,
    }))
}

#[derive(Serialize, ToSchema)]
pub struct ChainStatus {
    /// True when every event matches its hash and position.
    intact: bool,
    /// The first position that does not match, when not intact.
    first_broken_seq: Option<i64>,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/audit/verify", tag = "audit",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = ChainStatus), (status = 403, body = crate::error::ErrorBody)))]
pub async fn verify(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<ChainStatus>> {
    let scope = scope_for(&s, &u, tenant_id, Action::AuditRead).await?;
    let broken = s.db.audit_verify(&scope).await?;
    Ok(Json(ChainStatus {
        intact: broken.is_none(),
        first_broken_seq: broken,
    }))
}
