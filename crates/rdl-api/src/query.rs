//! `POST /v1/tenants/{t}/projects/{p}/query`: read-only SQL (US-6.3, TD-020).
//!
//! The query context holds only the project's tables from the RLS-protected
//! registry, each pinned to its registered snapshot, so a caller can name
//! nothing outside their tenant and project. Every run is audited (SQL hash,
//! never result data); policy violations are also security events.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, Router};
use rdl_core::{Action, ProjectId, TenantId};
use rdl_db::AuditEvent;
use rdl_lake::query::{QueryError, QueryTable};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new().route(
        "/v1/tenants/{tenant_id}/projects/{project_id}/query",
        post(run_query),
    )
}

/// Concurrent queries per tenant (mandatory concurrency limit, doc 04 §6).
#[derive(Default)]
pub struct QuerySlots(Mutex<HashMap<Uuid, Arc<Semaphore>>>);

impl QuerySlots {
    fn try_acquire(&self, tenant: Uuid, max: u32) -> Option<OwnedSemaphorePermit> {
        let sem = {
            let mut m = self.0.lock().unwrap_or_else(|p| p.into_inner());
            m.entry(tenant)
                .or_insert_with(|| Arc::new(Semaphore::new(max as usize)))
                .clone()
        };
        sem.try_acquire_owned().ok()
    }
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct QueryRequest {
    /// One read-only statement (`SELECT`, `WITH`, `VALUES`). Tables are the
    /// project's, by alias: `SELECT * FROM visits`.
    pub sql: String,
    /// Pin tables to earlier versions for a reproducible re-run:
    /// alias → snapshot id (decimal string). Unpinned tables use their
    /// current version.
    #[serde(default)]
    pub snapshots: HashMap<String, String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct QueryColumn {
    pub name: String,
    pub data_type: String,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct QueryResponse {
    pub columns: Vec<QueryColumn>,
    /// Row-major values. 64-bit integers, decimals, dates and timestamps are
    /// strings; other numbers are JSON numbers; SQL NULL is null.
    #[schema(value_type = Vec<Vec<serde_json::Value>>)]
    pub rows: Vec<Vec<serde_json::Value>>,
    pub row_count: usize,
    /// More rows existed than the row limit.
    pub truncated: bool,
    pub elapsed_ms: u64,
    /// The tables the query could use (aliases).
    pub tables: Vec<String>,
    /// The exact snapshot of every table the query could read (alias →
    /// snapshot id): pass it back as `snapshots` to reproduce the result.
    pub snapshots: HashMap<String, String>,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/query", tag = "query",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = QueryRequest,
    responses(
        (status = 200, body = QueryResponse),
        (status = 400, description = "Invalid SQL or unknown table/column (`query_rejected`)", body = crate::error::ErrorBody),
        (status = 403, description = "Not a read-only single statement (`query_forbidden`), or role lacks query access", body = crate::error::ErrorBody),
        (status = 404, body = crate::error::ErrorBody),
        (status = 422, description = "Memory or time limit reached (`query_memory_limit`, `query_timeout`)", body = crate::error::ErrorBody),
        (status = 429, description = "Too many concurrent queries in this tenant", body = crate::error::ErrorBody),
        (status = 503, description = "Querying is not enabled", body = crate::error::ErrorBody)))]
pub async fn run_query(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<QueryRequest>,
) -> ApiResult<Json<QueryResponse>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    let lake = s.lake.as_ref().ok_or_else(|| {
        ApiError::Status(
            StatusCode::SERVICE_UNAVAILABLE,
            "query_unavailable",
            "Querying is not enabled on this deployment.".into(),
        )
    })?;
    let q = s.settings.query;
    let _permit = s
        .query_slots
        .try_acquire(tenant_id, q.max_concurrent_per_tenant)
        .ok_or_else(|| {
            ApiError::Status(
                StatusCode::TOO_MANY_REQUESTS,
                "query_concurrency",
                format!(
                    "This workspace already runs {} queries. Wait for one to finish.",
                    q.max_concurrent_per_tenant
                ),
            )
        })?;
    let registered = s.db.list_dataset_tables(&scope, project).await?;
    // A pin must name a table of this project and one of its recorded versions.
    let mut pins: HashMap<&str, i64> = HashMap::new();
    if !req.snapshots.is_empty() {
        let versions = s.db.list_project_table_versions(&scope, project).await?;
        for (alias, snap) in &req.snapshots {
            let reject = |m: String| ApiError::Status(StatusCode::BAD_REQUEST, "query_rejected", m);
            let table = registered
                .iter()
                .find(|t| &t.alias == alias)
                .ok_or_else(|| reject(format!("No table named {alias} in this project.")))?;
            let id: i64 = snap
                .parse()
                .map_err(|_| reject(format!("{snap} is not a snapshot id.")))?;
            if !versions
                .iter()
                .any(|v| v.table_id == table.id && v.snapshot_id == id)
            {
                return Err(reject(format!(
                    "Snapshot {snap} is not a version of {alias}."
                )));
            }
            pins.insert(alias.as_str(), id);
        }
    }
    let tables: Vec<QueryTable> = registered
        .iter()
        .map(|t| QueryTable {
            alias: t.alias.clone(),
            ident: rdl_lake::TableIdent::new(
                rdl_lake::NamespaceIdent::new(t.catalog_namespace.clone()),
                t.table_name.clone(),
            ),
            snapshot_id: pins.get(t.alias.as_str()).copied().unwrap_or(t.snapshot_id),
        })
        .collect();
    let used: HashMap<String, String> = tables
        .iter()
        .map(|t| (t.alias.clone(), t.snapshot_id.to_string()))
        .collect();
    let sql_sha256 = hex::encode(Sha256::digest(req.sql.as_bytes()));
    let result = lake.query(&tables, &req.sql, q.limits()).await;

    let (ev, kind) = match &result {
        Ok(r) => (
            AuditEvent::success("query.run", "project", project_id).with_metadata(
                serde_json::json!({
                    "sql_sha256": sql_sha256, "sql_bytes": req.sql.len(), "rows": r.rows.len(),
                    "truncated": r.truncated, "elapsed_ms": r.elapsed_ms, "snapshots": used,
                }),
            ),
            None,
        ),
        Err(e) => {
            let kind = match e {
                QueryError::Rejected(_) => "rejected",
                QueryError::Forbidden(_) => "forbidden",
                QueryError::MemoryLimit => "memory_limit",
                QueryError::Timeout => "timeout",
                QueryError::Internal(_) => "internal",
            };
            (
                AuditEvent::failure("query.run", "project", project_id).with_metadata(
                    serde_json::json!({
                        "sql_sha256": sql_sha256, "sql_bytes": req.sql.len(), "error": kind, "snapshots": used,
                    }),
                ),
                Some(kind),
            )
        }
    };
    if let Err(e) = s.db.record_audit(&scope, ev).await {
        // Fail closed: an unaudited query result is not returned.
        return Err(ApiError::Internal(anyhow::anyhow!(
            "could not audit the query: {e}"
        )));
    }
    if kind == Some("forbidden") {
        let _ =
            s.db.record_security_event(
                "query.policy_violation",
                Some(u.user_id),
                Some(TenantId(tenant_id)),
                "query.run",
                serde_json::json!({ "project_id": project_id, "sql_sha256": sql_sha256 }),
            )
            .await;
    }
    match result {
        Ok(r) => Ok(Json(QueryResponse {
            columns: r
                .columns
                .into_iter()
                .map(|c| QueryColumn {
                    name: c.name,
                    data_type: c.data_type,
                })
                .collect(),
            row_count: r.rows.len(),
            rows: r.rows,
            truncated: r.truncated,
            elapsed_ms: r.elapsed_ms,
            tables: registered.into_iter().map(|t| t.alias).collect(),
            snapshots: used,
        })),
        Err(QueryError::Rejected(m)) => Err(ApiError::Status(
            StatusCode::BAD_REQUEST,
            "query_rejected",
            m,
        )),
        Err(QueryError::Forbidden(m)) => Err(ApiError::Status(
            StatusCode::FORBIDDEN,
            "query_forbidden",
            m,
        )),
        Err(QueryError::MemoryLimit) => Err(ApiError::Status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "query_memory_limit",
            "The query needs more memory than its limit. Filter or aggregate more.".into(),
        )),
        Err(QueryError::Timeout) => Err(ApiError::Status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "query_timeout",
            format!(
                "The query did not finish within {} seconds.",
                q.timeout_secs
            ),
        )),
        Err(QueryError::Internal(m)) => Err(ApiError::Internal(anyhow::anyhow!(m))),
    }
}
