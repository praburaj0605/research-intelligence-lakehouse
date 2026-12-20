//! Read-only SQL over a project's tables (US-6.3, 6.4, 6.6; TD-020/022).
//!
//! * `POST …/query`: interactive, small results inline.
//! * `POST …/query-runs`: background run on a worker; the full result is
//!   stored as Parquet in the project's artifacts zone, paged and exported.
//! * `POST …/query/explain`: the plan, without running it.
//! * `GET …/tables/{id}/preview`: the first rows of a table.
//!
//! The query context holds only the project's tables from the RLS-protected
//! registry, each pinned to a recorded snapshot. Every run is recorded in the
//! project's query history and audited (SQL hash and snapshots, never result
//! data); policy violations are also security events.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId, TenantScope};
use rdl_db::{AuditEvent, NewQueryRun, QueryOutcome, QueryRun};
use rdl_lake::query::QueryError;
use rdl_lake::runs::{apply_quotas, error_code, project_tables, snapshots_of};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/query",
            post(run_query),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/query/explain",
            post(explain_query),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/query-runs",
            post(create_query_run).get(list_query_runs),
        )
        .route(
            "/v1/tenants/{tenant_id}/query-runs/{run_id}",
            get(get_query_run),
        )
        .route(
            "/v1/tenants/{tenant_id}/query-runs/{run_id}/results",
            get(query_run_results),
        )
        .route(
            "/v1/tenants/{tenant_id}/query-runs/{run_id}/results.csv",
            get(query_run_csv),
        )
        .route(
            "/v1/tenants/{tenant_id}/query-runs/{run_id}/cancel",
            post(cancel_query_run),
        )
        .route(
            "/v1/tenants/{tenant_id}/tables/{table_id}/preview",
            get(preview_table),
        )
        .route(
            "/v1/tenants/{tenant_id}/quotas",
            get(get_quotas).put(set_quotas),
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
    /// The history entry of this run (nil for previews).
    pub run_id: Uuid,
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

fn unavailable() -> ApiError {
    ApiError::Status(
        StatusCode::SERVICE_UNAVAILABLE,
        "query_unavailable",
        "Querying is not enabled on this deployment.".into(),
    )
}

fn to_api(e: QueryError, timeout_secs: u64) -> ApiError {
    match e {
        QueryError::Rejected(m) => ApiError::Status(StatusCode::BAD_REQUEST, "query_rejected", m),
        QueryError::Forbidden(m) => ApiError::Status(StatusCode::FORBIDDEN, "query_forbidden", m),
        QueryError::MemoryLimit => ApiError::Status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "query_memory_limit",
            "The query needs more memory than its limit. Filter or aggregate more, or run it in the background."
                .into(),
        ),
        QueryError::Timeout => ApiError::Status(
            StatusCode::UNPROCESSABLE_ENTITY,
            "query_timeout",
            format!("The query did not finish within {timeout_secs} seconds. Run it in the background."),
        ),
        QueryError::Internal(m) => ApiError::Internal(anyhow::anyhow!(m)),
    }
}

/// Refuse a query when the tenant's daily quota is used up (US-6.5).
async fn check_daily_quota(
    s: &AppState,
    scope: &TenantScope,
    q: &rdl_db::TenantQuotas,
    project: ProjectId,
) -> ApiResult<()> {
    if let Some(m) = s.db.budget_breach(scope, project).await? {
        return Err(crate::budgets::breach(m));
    }
    if let Some(max) = q.queries_per_day
        && s.db.queries_today(scope).await? >= max as i64
    {
        return Err(ApiError::Status(
            StatusCode::TOO_MANY_REQUESTS,
            "quota_exceeded",
            format!("This workspace has used its {max} queries for today (UTC)."),
        ));
    }
    Ok(())
}

/// Audit a run (and record a security event for policy violations). Fails
/// closed: an unaudited result is not returned.
async fn audit_run(
    s: &AppState,
    scope: &TenantScope,
    project: Uuid,
    sql: &str,
    snapshots: &HashMap<String, String>,
    mode: &str,
    outcome: Result<serde_json::Value, &QueryError>,
) -> ApiResult<()> {
    let sha = hex::encode(Sha256::digest(sql.as_bytes()));
    // Audit metadata is capped at 4 KB: a large snapshot map is recorded by
    // hash and count (the full map is in the query history).
    let snap_json = serde_json::to_string(snapshots).unwrap_or_default();
    let snaps = if snap_json.len() > 1500 {
        serde_json::json!({ "count": snapshots.len(), "sha256": hex::encode(Sha256::digest(snap_json.as_bytes())) })
    } else {
        serde_json::to_value(snapshots).unwrap_or_default()
    };
    let mut meta = serde_json::json!({
        "sql_sha256": sha, "sql_bytes": sql.len(), "snapshots": snaps, "mode": mode,
    });
    let ev = match &outcome {
        Ok(extra) => {
            if let (Some(m), Some(x)) = (meta.as_object_mut(), extra.as_object()) {
                m.extend(x.clone());
            }
            AuditEvent::success("query.run", "project", project)
        }
        Err(e) => {
            meta["error"] = error_code(e).into();
            AuditEvent::failure("query.run", "project", project)
        }
    };
    s.db.record_audit(scope, ev.with_metadata(meta))
        .await
        .map_err(|e| ApiError::Internal(anyhow::anyhow!("could not audit the query: {e}")))?;
    if let Err(QueryError::Forbidden(_)) = outcome {
        let _ =
            s.db.record_security_event(
                "query.policy_violation",
                Some(scope.actor),
                Some(scope.tenant_id),
                "query.run",
                serde_json::json!({ "project_id": project, "sql_sha256": sha }),
            )
            .await;
    }
    Ok(())
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/query", tag = "query",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = QueryRequest,
    responses(
        (status = 200, body = QueryResponse),
        (status = 400, description = "Invalid SQL, unknown table/column or bad snapshot pin (`query_rejected`)", body = crate::error::ErrorBody),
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
    let lake = s.lake.as_ref().ok_or_else(unavailable)?;
    let q = s.settings.query;
    let quotas = s.db.tenant_quotas(&scope).await?;
    check_daily_quota(&s, &scope, &quotas, project).await?;
    let limits = apply_quotas(q.limits(), &quotas, true);
    let concurrency = quotas
        .max_concurrent_queries
        .map_or(q.max_concurrent_per_tenant, |c| {
            (c.max(1) as u32).min(q.max_concurrent_per_tenant)
        });
    let _permit = s
        .query_slots
        .try_acquire(tenant_id, concurrency)
        .ok_or_else(|| {
            ApiError::Status(
                StatusCode::TOO_MANY_REQUESTS,
                "query_concurrency",
                format!(
                    "This workspace already runs {concurrency} queries. Wait for one to finish."
                ),
            )
        })?;
    let started = Instant::now();
    let (used, result) = match project_tables(&s.db, &scope, project, &req.snapshots).await {
        Ok(t) => (snapshots_of(&t), lake.query(&t, &req.sql, limits).await),
        Err(e) => (HashMap::new(), Err(e)),
    };
    let sha = hex::encode(Sha256::digest(req.sql.as_bytes()));
    let snapshots = serde_json::to_value(&used).unwrap_or_default();
    let outcome = match &result {
        Ok(r) => QueryOutcome {
            status: "succeeded",
            row_count: Some(r.rows.len() as i64),
            truncated: Some(r.truncated),
            elapsed_ms: Some(r.elapsed_ms as i64),
            columns: serde_json::to_value(&r.columns).ok(),
            ..Default::default()
        },
        Err(e) => QueryOutcome {
            status: "failed",
            error_code: Some(error_code(e)),
            error_message: Some(e.to_string().chars().take(1000).collect()),
            elapsed_ms: Some(started.elapsed().as_millis() as i64),
            ..Default::default()
        },
    };
    // Oversize SQL is rejected before it reaches the history.
    let run_id = if req.sql.len() <= rdl_lake::query::MAX_SQL_BYTES {
        let new = NewQueryRun {
            project,
            sql: &req.sql,
            sql_sha256: &sha,
            snapshots: &snapshots,
        };
        s.db.record_interactive_run(&scope, &new, &outcome).await?
    } else {
        Uuid::nil()
    };
    crate::telemetry::record_query("interactive", outcome.status, started.elapsed());
    let extra = result.as_ref().map(|r| {
        serde_json::json!({
            "rows": r.rows.len(), "truncated": r.truncated, "elapsed_ms": r.elapsed_ms, "query_run_id": run_id,
        })
    });
    audit_run(
        &s,
        &scope,
        project_id,
        &req.sql,
        &used,
        "interactive",
        extra,
    )
    .await?;
    let r = result.map_err(|e| to_api(e, q.timeout_secs))?;
    let mut tables: Vec<String> = used.keys().cloned().collect();
    tables.sort();
    Ok(Json(QueryResponse {
        run_id,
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
        tables,
        snapshots: used,
    }))
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ExplainResponse {
    /// Logical and physical plans as text.
    pub plan: String,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/query/explain", tag = "query",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = QueryRequest,
    responses((status = 200, body = ExplainResponse), (status = 400, body = crate::error::ErrorBody),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn explain_query(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<QueryRequest>,
) -> ApiResult<Json<ExplainResponse>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    let lake = s.lake.as_ref().ok_or_else(unavailable)?;
    let q = s.settings.query;
    let tables = project_tables(&s.db, &scope, project, &req.snapshots)
        .await
        .map_err(|e| to_api(e, q.timeout_secs))?;
    let plan = lake
        .explain(&tables, &req.sql, q.limits())
        .await
        .map_err(|e| to_api(e, q.timeout_secs))?;
    Ok(Json(ExplainResponse { plan }))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/query-runs", tag = "query",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = QueryRequest,
    responses((status = 202, description = "Queued; poll the run", body = QueryRun), (status = 400, body = crate::error::ErrorBody),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 503, body = crate::error::ErrorBody)))]
pub async fn create_query_run(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(req): Json<QueryRequest>,
) -> ApiResult<(StatusCode, Json<QueryRun>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    if s.lake.is_none() {
        return Err(unavailable());
    }
    let q = s.settings.query;
    check_daily_quota(&s, &scope, &s.db.tenant_quotas(&scope).await?, project).await?;
    // Validate the statement and pins now, so a bad query fails fast.
    if let Err(e) = rdl_lake::query::check_sql(&req.sql) {
        audit_run(
            &s,
            &scope,
            project_id,
            &req.sql,
            &HashMap::new(),
            "job",
            Err(&e),
        )
        .await?;
        return Err(to_api(e, q.timeout_secs));
    }
    let tables = project_tables(&s.db, &scope, project, &req.snapshots)
        .await
        .map_err(|e| to_api(e, q.timeout_secs))?;
    // The run reads exactly these snapshots, even if tables change meanwhile.
    let used = snapshots_of(&tables);
    let sha = hex::encode(Sha256::digest(req.sql.as_bytes()));
    let snapshots = serde_json::to_value(&used).unwrap_or_default();
    let new = NewQueryRun {
        project,
        sql: &req.sql,
        sql_sha256: &sha,
        snapshots: &snapshots,
    };
    let run = s.db.create_query_job(&scope, &new).await?;
    let extra = Ok(serde_json::json!({ "query_run_id": run.id }));
    audit_run(&s, &scope, project_id, &req.sql, &used, "job", extra).await?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct RunListParams {
    /// Only the caller's runs.
    #[serde(default)]
    pub mine: bool,
    /// At most this many (default 50, max 200).
    pub limit: Option<i64>,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/query-runs", tag = "query",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id"), RunListParams),
    responses((status = 200, description = "Query history, newest first", body = [QueryRun]), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_query_runs(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Query(p): Query<RunListParams>,
) -> ApiResult<Json<Vec<QueryRun>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    Ok(Json(
        s.db.list_query_runs(&scope, project, p.mine, p.limit.unwrap_or(50))
            .await?,
    ))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/query-runs/{run_id}", tag = "query",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Query run id")),
    responses((status = 200, body = QueryRun), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_query_run(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<QueryRun>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    Ok(Json(s.db.get_query_run(&scope, run_id).await?))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/query-runs/{run_id}/cancel", tag = "query",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Query run id")),
    responses((status = 200, description = "Cancellation requested; a running query stops within one heartbeat", body = QueryRun),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn cancel_query_run(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<QueryRun>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let run = s.db.get_query_run(&scope, run_id).await?;
    if run.actor_id != u.user_id.as_uuid() {
        scope_for(&s, &u, tenant_id, Action::JobCancelAny).await?;
    }
    let job = run
        .job_id
        .ok_or_else(|| ApiError::Invalid("interactive queries cannot be cancelled".into()))?;
    s.db.cancel_job(&scope, job).await?;
    Ok(Json(s.db.get_query_run(&scope, run_id).await?))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct PageParams {
    /// First row (default 0).
    #[serde(default)]
    pub offset: usize,
    /// Rows per page (default 500, max 5000).
    pub limit: Option<usize>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ResultPage {
    pub columns: Vec<QueryColumn>,
    #[schema(value_type = Vec<Vec<serde_json::Value>>)]
    pub rows: Vec<Vec<serde_json::Value>>,
    pub offset: usize,
    pub total_rows: i64,
}

/// A finished run's stored result, spooled to a local file.
async fn stored_result(
    s: &AppState,
    scope: &TenantScope,
    run: &QueryRun,
) -> ApiResult<tempfile::TempPath> {
    if run.status != "succeeded" {
        return Err(ApiError::Conflict(format!(
            "has no result (status {})",
            run.status
        )));
    }
    // The key is rebuilt from the scope: a stored key never points elsewhere.
    let key = rdl_lake::runs::result_key(scope, ProjectId(run.project_id), run.id)
        .map_err(|e| ApiError::Internal(e.into()))?;
    if run.result_key.as_deref() != Some(key.as_str()) {
        return Err(ApiError::NotFound);
    }
    let bytes = s
        .storage
        .get(&key)
        .await
        .map_err(|e| ApiError::Internal(e.into()))?;
    let f = tempfile::NamedTempFile::new().map_err(|e| ApiError::Internal(e.into()))?;
    tokio::fs::write(f.path(), &bytes)
        .await
        .map_err(|e| ApiError::Internal(e.into()))?;
    Ok(f.into_temp_path())
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/query-runs/{run_id}/results", tag = "query",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Query run id"), PageParams),
    responses((status = 200, body = ResultPage), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Not finished, or failed", body = crate::error::ErrorBody)))]
pub async fn query_run_results(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
    Query(p): Query<PageParams>,
) -> ApiResult<Json<ResultPage>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let run = s.db.get_query_run(&scope, run_id).await?;
    let path = stored_result(&s, &scope, &run).await?;
    let limit = p.limit.unwrap_or(500).clamp(1, 5000);
    let offset = p.offset;
    let rows = tokio::task::spawn_blocking(move || {
        rdl_lake::query::read_result_page(&path, offset, limit)
    })
    .await
    .map_err(|e| ApiError::Internal(e.into()))?
    .map_err(|e| to_api(e, 0))?;
    let columns: Vec<rdl_lake::query::ResultColumn> =
        serde_json::from_value(run.columns.clone().unwrap_or_default()).unwrap_or_default();
    Ok(Json(ResultPage {
        columns: columns
            .into_iter()
            .map(|c| QueryColumn {
                name: c.name,
                data_type: c.data_type,
            })
            .collect(),
        rows,
        offset,
        total_rows: run.row_count.unwrap_or(0),
    }))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/query-runs/{run_id}/results.csv", tag = "query",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Query run id")),
    responses((status = 200, description = "The full result as CSV (audited as `query.export`)", content_type = "text/csv"),
              (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody)))]
pub async fn query_run_csv(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<impl IntoResponse> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let run = s.db.get_query_run(&scope, run_id).await?;
    if !s.db.tenant_quotas(&scope).await?.allow_export {
        s.db.record_audit(
            &scope,
            AuditEvent::failure("query.export", "query_run", run_id)
                .with_metadata(serde_json::json!({ "format": "csv", "reason": "export_disabled" })),
        )
        .await?;
        return Err(ApiError::Status(
            StatusCode::FORBIDDEN,
            "export_disabled",
            "Downloading results is turned off for this workspace.".into(),
        ));
    }
    let read: Vec<String> = run
        .snapshots
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let label = sensitivity_guard(
        &s,
        &scope,
        ProjectId(run.project_id),
        &read,
        "query.export",
        "query_run",
        run_id,
    )
    .await?;
    let path = stored_result(&s, &scope, &run).await?;
    let csv = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        rdl_lake::query::write_result_csv(&path, &mut out).map(|_| out)
    })
    .await
    .map_err(|e| ApiError::Internal(e.into()))?
    .map_err(|e| to_api(e, 0))?;
    s.db.record_audit(
        &scope,
        AuditEvent::success("query.export", "query_run", run_id).with_metadata(
            serde_json::json!({ "format": "csv", "rows": run.row_count, "bytes": csv.len(), "sensitivity": label }),
        ),
    )
    .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"query-{run_id}.csv\""),
            ),
        ],
        csv,
    ))
}

#[derive(Debug, Deserialize, IntoParams)]
pub struct PreviewParams {
    /// Rows (default 50, max 500).
    pub limit: Option<usize>,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/tables/{table_id}/preview", tag = "tables",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("table_id" = Uuid, Path, description = "Dataset table id"), PreviewParams),
    responses((status = 200, body = QueryResponse), (status = 404, body = crate::error::ErrorBody),
              (status = 503, body = crate::error::ErrorBody)))]
pub async fn preview_table(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, table_id)): Path<(Uuid, Uuid)>,
    Query(p): Query<PreviewParams>,
) -> ApiResult<Json<QueryResponse>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let table = s.db.get_dataset_table(&scope, table_id).await?;
    let lake = s.lake.as_ref().ok_or_else(unavailable)?;
    let q = s.settings.query;
    let limit = p.limit.unwrap_or(50).clamp(1, 500);
    let t = rdl_lake::query::QueryTable {
        alias: "t".into(),
        ident: rdl_lake::TableIdent::new(
            rdl_lake::NamespaceIdent::new(table.catalog_namespace.clone()),
            table.table_name.clone(),
        ),
        snapshot_id: table.snapshot_id,
    };
    let r = lake
        .query(
            std::slice::from_ref(&t),
            &format!("SELECT * FROM t LIMIT {limit}"),
            q.limits(),
        )
        .await
        .map_err(|e| to_api(e, q.timeout_secs))?;
    s.db.record_audit(
        &scope,
        AuditEvent::success("table.preview", "dataset_table", table_id).with_metadata(
            serde_json::json!({ "rows": r.rows.len(), "snapshot_id": table.snapshot_id.to_string() }),
        ),
    )
    .await?;
    let snapshots = HashMap::from([(table.alias.clone(), table.snapshot_id.to_string())]);
    Ok(Json(QueryResponse {
        run_id: Uuid::nil(),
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
        tables: vec![table.alias],
        snapshots,
    }))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/quotas", tag = "query",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, description = "Query policy and quotas (null = platform default)", body = rdl_db::TenantQuotas),
              (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_quotas(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<rdl_db::TenantQuotas>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantRead).await?;
    Ok(Json(s.db.tenant_quotas(&scope).await?))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/quotas", tag = "query",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    request_body = rdl_db::TenantQuotas,
    responses((status = 200, body = rdl_db::TenantQuotas), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn set_quotas(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(q): Json<rdl_db::TenantQuotas>,
) -> ApiResult<Json<rdl_db::TenantQuotas>> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    Ok(Json(s.db.set_tenant_quotas(&scope, &q).await?))
}

/// Refuse downloads of sensitive or restricted data (US-10.1, TD-031); returns
/// the strictest label read so a permitted export can be audited with it.
pub(crate) async fn sensitivity_guard(
    s: &AppState,
    scope: &rdl_core::TenantScope,
    project: ProjectId,
    tables: &[String],
    action: &'static str,
    resource_type: &'static str,
    id: Uuid,
) -> ApiResult<Option<String>> {
    let Some((table, label)) = s.db.strictest_label(scope, project, tables).await? else {
        return Ok(None);
    };
    if rdl_db::export_blocked(&label) {
        s.db.record_audit(
            scope,
            AuditEvent::failure(action, resource_type, id).with_metadata(
                serde_json::json!({ "reason": "sensitivity", "table": table, "label": label }),
            ),
        )
        .await?;
        return Err(ApiError::Status(
            StatusCode::FORBIDDEN,
            "export_blocked",
            format!(
                "{table} is labelled {label}; its data cannot be downloaded. You can still view and analyse it here."
            ),
        ));
    }
    Ok(Some(label))
}
