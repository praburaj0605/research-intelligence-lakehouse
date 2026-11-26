//! Statistical runs (M5: US-8.1–8.4, US-8.7, US-9.1–9.3; TD-028).

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId, TenantScope};
use rdl_db::{AuditEvent, NewStatsRun, StatsRun};
use serde::Deserialize;
use std::collections::HashMap;
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/stats-runs",
            post(create_stats_run).get(list_stats_runs),
        )
        .route(
            "/v1/tenants/{tenant_id}/stats-runs/{run_id}",
            get(get_stats_run),
        )
        .route(
            "/v1/tenants/{tenant_id}/stats-runs/{run_id}/rerun",
            post(rerun_stats_run),
        )
        .route(
            "/v1/tenants/{tenant_id}/stats-runs/{run_id}/code",
            get(stats_run_code),
        )
        .route(
            "/v1/tenants/{tenant_id}/stats-runs/{run_id}/input.csv",
            get(stats_run_input_csv),
        )
}

fn unavailable() -> ApiError {
    ApiError::Status(
        StatusCode::SERVICE_UNAVAILABLE,
        "stats_unavailable",
        "Statistical analysis is not set up on this deployment.".into(),
    )
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateStatsRun {
    /// One of `describe`, `correlation`, `ttest`, `chisquare`, `anova`, `regression`.
    pub analysis: String,
    /// The project table to analyse (its SQL name).
    pub table: String,
    /// Analysis parameters, e.g. `{"kind": "two_sample", "value": "score", "group": "school"}`.
    #[schema(value_type = std::collections::HashMap<String, serde_json::Value>)]
    pub params: serde_json::Value,
    /// Pin the table to a snapshot id (decimal string); omitted = the current version.
    #[serde(default)]
    pub snapshot_id: Option<String>,
    /// Seed for sampled figure points (results do not depend on it).
    #[serde(default)]
    pub seed: Option<i32>,
}

#[allow(clippy::too_many_arguments)] // one run: every field is part of it
async fn submit(
    s: &AppState,
    scope: &TenantScope,
    project: ProjectId,
    analysis: &str,
    table: &str,
    params: &serde_json::Value,
    pins: &serde_json::Value,
    seed: i32,
    rerun_of: Option<Uuid>,
) -> ApiResult<StatsRun> {
    if !s.settings.stats.enabled || s.lake.is_none() {
        return Err(unavailable());
    }
    if !rdl_db::STATS_ANALYSES.contains(&analysis) {
        return Err(ApiError::Invalid(format!(
            "analysis must be one of {}",
            rdl_db::STATS_ANALYSES.join(", ")
        )));
    }
    if serde_json::to_vec(params)
        .map(|b| b.len())
        .unwrap_or(usize::MAX)
        > 8192
    {
        return Err(ApiError::Invalid("params are too large".into()));
    }
    let columns =
        rdl_stats::input_columns(analysis, params).map_err(|e| ApiError::Invalid(e.to_string()))?;
    let tables = s.db.list_dataset_tables(scope, project).await?;
    if !tables.iter().any(|t| t.alias == table) {
        return Err(ApiError::Invalid(format!(
            "No table named {table} in this project."
        )));
    }
    // Pins are checked against the table's recorded versions before queueing.
    let pinmap: HashMap<String, String> = serde_json::from_value(pins.clone()).unwrap_or_default();
    if !pinmap.is_empty() {
        rdl_lake::runs::project_tables(&s.db, scope, project, &pinmap)
            .await
            .map_err(|e| ApiError::Invalid(e.to_string()))?;
    }
    let sql = rdl_stats::input_sql(table, columns.as_deref());
    Ok(s.db
        .create_stats_run(
            scope,
            &NewStatsRun {
                project,
                analysis,
                params,
                table_alias: table,
                sql: &sql,
                sql_sha256: &rdl_stats::sha256_hex(sql.as_bytes()),
                pins,
                seed,
                rerun_of,
            },
        )
        .await?)
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/stats-runs", tag = "stats",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = CreateStatsRun,
    responses((status = 202, description = "Queued; poll the run", body = StatsRun), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody),
              (status = 503, description = "No statistics engine (`stats_unavailable`)", body = crate::error::ErrorBody)))]
pub async fn create_stats_run(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<CreateStatsRun>,
) -> ApiResult<(StatusCode, Json<StatsRun>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    let pins = match &b.snapshot_id {
        Some(id) => serde_json::json!({ b.table.clone(): id }),
        None => serde_json::json!({}),
    };
    let seed = b.seed.unwrap_or(0);
    if seed < 0 {
        return Err(ApiError::Invalid("seed must not be negative".into()));
    }
    let run = submit(
        &s,
        &scope,
        project,
        &b.analysis,
        &b.table,
        &b.params,
        &pins,
        seed,
        None,
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/stats-runs", tag = "stats",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, description = "Recent runs, newest first", body = [StatsRun]), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_stats_runs(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<StatsRun>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    Ok(Json(s.db.list_stats_runs(&scope, project, 50).await?))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/stats-runs/{run_id}", tag = "stats",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Stats run id")),
    responses((status = 200, body = StatsRun), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_stats_run(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<StatsRun>> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    Ok(Json(s.db.get_stats_run(&scope, run_id).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct RerunRequest {
    /// `pinned`: the same snapshots (expect the same output hash). `latest`: the current version of the table.
    pub data: String,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/stats-runs/{run_id}/rerun", tag = "stats",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Stats run id")),
    request_body = RerunRequest,
    responses((status = 202, body = StatsRun), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "A pinned rerun needs a run that read its data", body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn rerun_stats_run(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<RerunRequest>,
) -> ApiResult<(StatusCode, Json<StatsRun>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let orig = s.db.get_stats_run(&scope, run_id).await?;
    let pins = match b.data.as_str() {
        "pinned" => orig.snapshots.clone().ok_or_else(|| {
            ApiError::Conflict(
                "has not read its data yet; rerun with the latest data instead".into(),
            )
        })?,
        "latest" => serde_json::json!({}),
        _ => return Err(ApiError::Invalid("data must be pinned or latest".into())),
    };
    let run = submit(
        &s,
        &scope,
        ProjectId(orig.project_id),
        &orig.analysis,
        &orig.table_alias,
        &orig.params,
        &pins,
        orig.seed,
        Some(orig.id),
    )
    .await?;
    Ok((StatusCode::ACCEPTED, Json(run)))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/stats-runs/{run_id}/code", tag = "stats",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Stats run id")),
    responses((status = 200, description = "A Python script that reproduces the run from its input", content_type = "text/x-python"),
              (status = 404, body = crate::error::ErrorBody)))]
pub async fn stats_run_code(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<impl IntoResponse> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let run = s.db.get_stats_run(&scope, run_id).await?;
    Ok((
        [
            (
                header::CONTENT_TYPE,
                "text/x-python; charset=utf-8".to_string(),
            ),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"reproduce_{run_id}.py\""),
            ),
        ],
        rdl_stats::reproduction_script(&run),
    ))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/stats-runs/{run_id}/input.csv", tag = "stats",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("run_id" = Uuid, Path, description = "Stats run id")),
    responses((status = 200, description = "The exact input the analysis read (audited as `stats.export`)", content_type = "text/csv"),
              (status = 403, description = "Downloads are turned off for this workspace", body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody)))]
pub async fn stats_run_input_csv(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, run_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<impl IntoResponse> {
    let scope = scope_for(&s, &u, tenant_id, Action::QueryRun).await?;
    let run = s.db.get_stats_run(&scope, run_id).await?;
    if !s.db.tenant_quotas(&scope).await?.allow_export {
        s.db.record_audit(
            &scope,
            AuditEvent::failure("stats.export", "stats_run", run_id)
                .with_metadata(serde_json::json!({ "reason": "export_disabled" })),
        )
        .await?;
        return Err(ApiError::Status(
            StatusCode::FORBIDDEN,
            "export_disabled",
            "Downloading data is turned off for this workspace.".into(),
        ));
    }
    let label = crate::query::sensitivity_guard(
        &s,
        &scope,
        ProjectId(run.project_id),
        std::slice::from_ref(&run.table_alias),
        "stats.export",
        "stats_run",
        run_id,
    )
    .await?;
    if run.status != "succeeded" {
        return Err(ApiError::Conflict(format!(
            "has no input (status {})",
            run.status
        )));
    }
    // Rebuilt from the scope: a stored key never points elsewhere.
    let key = rdl_stats::input_key(&scope, ProjectId(run.project_id), run.id)
        .map_err(|e| ApiError::Internal(e.into()))?;
    if run.input_key.as_deref() != Some(key.as_str()) {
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
    let path = f.into_temp_path();
    let csv = tokio::task::spawn_blocking(move || {
        let mut out = Vec::new();
        rdl_lake::query::write_result_csv(&path, &mut out).map(|_| out)
    })
    .await
    .map_err(|e| ApiError::Internal(e.into()))?
    .map_err(|e| ApiError::Internal(anyhow::anyhow!(e.to_string())))?;
    s.db.record_audit(
        &scope,
        AuditEvent::success("stats.export", "stats_run", run_id).with_metadata(
            serde_json::json!({ "rows": run.input_rows, "bytes": csv.len(), "sensitivity": label }),
        ),
    )
    .await?;
    Ok((
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"stats-input-{run_id}.csv\""),
            ),
        ],
        csv,
    ))
}
