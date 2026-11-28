//! Database connections and imports (EN-1.1, EN-1.2, EN-1.5, TD-051).
//!
//! Connections: organisation admins create, change, test and delete them
//! (`tenant.manage_settings`); anyone who can add data to a project may list
//! them and browse their tables. Passwords are write-only. Imports belong to a
//! project (`project.update` and project access); each run is a background job.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId, TenantScope};
use rdl_db::{ConnectionInput, DataConnection, DataImport, NewDataImport};
use rdl_ingest::connectors::job::{ImportSettings, KIND};
use rdl_ingest::connectors::{Source, SourceTable, list_tables};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/tenants/{tenant_id}/connections", get(list_connections).post(create_connection))
        .route("/v1/tenants/{tenant_id}/connections/{connection_id}", put(update_connection).delete(delete_connection))
        .route("/v1/tenants/{tenant_id}/connections/{connection_id}/test", post(test_connection))
        .route("/v1/tenants/{tenant_id}/connections/{connection_id}/tables", get(connection_tables))
        .route("/v1/tenants/{tenant_id}/projects/{project_id}/imports", get(list_imports).post(create_import))
        .route("/v1/tenants/{tenant_id}/imports/{import_id}", put(schedule_import).delete(delete_import))
        .route("/v1/tenants/{tenant_id}/imports/{import_id}/run", post(run_import))
}

fn enabled(s: &AppState) -> ApiResult<Arc<ImportSettings>> {
    s.connectors.clone().ok_or_else(|| {
        ApiError::Status(
            StatusCode::SERVICE_UNAVAILABLE,
            "connectors_unavailable",
            "Database connections are not enabled on this deployment.".into(),
        )
    })
}

#[derive(Deserialize, ToSchema)]
pub struct ConnectionBody {
    name: String,
    /// `postgres`, `mysql` (also MariaDB), `sqlserver` (also Azure SQL) or `iceberg_rest` (an Iceberg REST catalog).
    kind: String,
    host: String,
    port: i32,
    /// The database; for an Iceberg REST catalog, the warehouse.
    database_name: String,
    /// For an Iceberg REST catalog, the OAuth2 client id, or empty when the password is a bearer token.
    username: String,
    /// Iceberg REST catalog only: URL path, e.g. `/api/catalog` (Polaris) or `/api/2.1/unity-catalog/iceberg-rest` (Unity).
    #[serde(default)]
    path: String,
    /// Iceberg REST catalog only: OAuth2 scope, e.g. `PRINCIPAL_ROLE:ALL` (Polaris, Snowflake Open Catalog).
    #[serde(default)]
    oauth_scope: String,
    /// Required when creating; omit when updating to keep the stored one. Never returned.
    password: Option<String>,
    /// `verify_full` (default), `require` (self-signed certificates) or `disable` (if allowed).
    tls: Option<String>,
}

impl ConnectionBody {
    fn input(&self) -> ConnectionInput<'_> {
        ConnectionInput {
            name: &self.name,
            kind: &self.kind,
            host: self.host.trim(),
            port: self.port,
            database_name: &self.database_name,
            username: &self.username,
            path: self.path.trim(),
            oauth_scope: &self.oauth_scope,
            tls: self.tls.as_deref().unwrap_or("verify_full"),
            password: self.password.as_deref(),
        }
    }
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/connections", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = Vec<DataConnection>), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_connections(State(s): State<AppState>, u: AuthUser, Path(tenant_id): Path<Uuid>) -> ApiResult<Json<Vec<DataConnection>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    Ok(Json(s.db.list_connections(&scope).await?))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/connections", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = ConnectionBody,
    responses((status = 201, description = "Created (audited `connection.create`); test it next", body = DataConnection),
              (status = 403, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody), (status = 503, body = crate::error::ErrorBody)))]
pub async fn create_connection(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<ConnectionBody>,
) -> ApiResult<(StatusCode, Json<DataConnection>)> {
    let cfg = enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    let c = s.db.create_connection(&scope, &cfg.keys, &b.input()).await?;
    Ok((StatusCode::CREATED, Json(c)))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/connections/{connection_id}", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("connection_id" = Uuid, Path, description = "Connection id")),
    request_body = ConnectionBody,
    responses((status = 200, body = DataConnection), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn update_connection(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, id)): Path<(Uuid, Uuid)>,
    Json(b): Json<ConnectionBody>,
) -> ApiResult<Json<DataConnection>> {
    let cfg = enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    Ok(Json(s.db.update_connection(&scope, &cfg.keys, id, &b.input()).await?))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/connections/{connection_id}", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("connection_id" = Uuid, Path, description = "Connection id")),
    responses((status = 204, description = "Deleted with its imports; tables already imported stay"), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn delete_connection(State(s): State<AppState>, u: AuthUser, Path((tenant_id, id)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    s.db.delete_connection(&scope, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn source_for(s: &AppState, scope: &TenantScope, cfg: &ImportSettings, id: Uuid) -> ApiResult<Source> {
    let c = s.db.get_connection(scope, id).await?;
    let password = cfg
        .keys
        .open(scope.tenant_id.as_uuid(), c.id, &c.secret_ciphertext, &c.secret_nonce)
        .map_err(|e| ApiError::Internal(anyhow::anyhow!(e)))?;
    Ok(Source::from_connection(&c, password, cfg.catalogs.clone()))
}

#[derive(Serialize, ToSchema)]
pub struct ConnectionTest {
    ok: bool,
    /// Why it failed, in plain words (no secrets).
    error: Option<String>,
    /// Tables and views this connection's user can read.
    tables: usize,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/connections/{connection_id}/test", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("connection_id" = Uuid, Path, description = "Connection id")),
    responses((status = 200, description = "Result of connecting and listing tables (audited `connection.test`)", body = ConnectionTest),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 503, body = crate::error::ErrorBody)))]
pub async fn test_connection(State(s): State<AppState>, u: AuthUser, Path((tenant_id, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<ConnectionTest>> {
    let cfg = enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    let src = source_for(&s, &scope, &cfg, id).await?;
    let r = list_tables(&src, &cfg.policy, cfg.limits.timeout.min(std::time::Duration::from_secs(30))).await;
    let error = r.as_ref().err().map(|e| e.to_string());
    s.db.record_connection_test(&scope, id, error.as_deref()).await?;
    Ok(Json(ConnectionTest { ok: error.is_none(), tables: r.map(|t| t.len()).unwrap_or(0), error }))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/connections/{connection_id}/tables", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("connection_id" = Uuid, Path, description = "Connection id")),
    responses((status = 200, description = "Tables and views the connection can read, with columns", body = Vec<SourceTable>),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 502, description = "The database could not be reached or refused", body = crate::error::ErrorBody), (status = 503, body = crate::error::ErrorBody)))]
pub async fn connection_tables(State(s): State<AppState>, u: AuthUser, Path((tenant_id, id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<Vec<SourceTable>>> {
    let cfg = enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let src = source_for(&s, &scope, &cfg, id).await?;
    list_tables(&src, &cfg.policy, cfg.limits.timeout.min(std::time::Duration::from_secs(30)))
        .await
        .map(Json)
        .map_err(|e| ApiError::Status(StatusCode::BAD_GATEWAY, "source_error", e.to_string()))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/imports", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, body = Vec<DataImport>), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_imports(State(s): State<AppState>, u: AuthUser, Path((tenant_id, project_id)): Path<(Uuid, Uuid)>) -> ApiResult<Json<Vec<DataImport>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    s.db.get_project(&scope, ProjectId(project_id)).await?;
    Ok(Json(s.db.list_imports(&scope, ProjectId(project_id)).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct CreateImport {
    connection_id: Uuid,
    schema: String,
    table: String,
    /// `full` (default: each run replaces the data) or `incremental` (new rows only).
    mode: Option<String>,
    /// Required for `incremental`: a whole-number, date or timestamp column that only grows.
    cursor_column: Option<String>,
    /// Refresh every N hours (1–8760); omit for on-demand only.
    refresh_hours: Option<i32>,
}

#[derive(Serialize, ToSchema)]
pub struct ImportStarted {
    import: DataImport,
    job_id: Uuid,
}

async fn enqueue(s: &AppState, scope: &TenantScope, imp: &DataImport) -> ApiResult<Uuid> {
    let (job, _) = s
        .db
        .enqueue_job(
            scope,
            rdl_db::NewJob {
                kind: KIND.into(),
                idempotency_key: format!("import:{}:{}", imp.id, Uuid::now_v7()),
                project_id: Some(ProjectId(imp.project_id)),
                payload: serde_json::json!({ "import_id": imp.id }),
                max_attempts: 3,
            },
        )
        .await?;
    Ok(job.id)
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/imports", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = CreateImport,
    responses((status = 201, description = "Import created and its first run queued (audited `import.create`)", body = ImportStarted),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody), (status = 503, body = crate::error::ErrorBody)))]
pub async fn create_import(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<CreateImport>,
) -> ApiResult<(StatusCode, Json<ImportStarted>)> {
    enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    let conn = s.db.get_connection(&scope, b.connection_id).await?;
    let (schema, table) = (b.schema.trim(), b.table.trim());
    if schema.is_empty() || table.is_empty() || schema.len() > 128 || table.len() > 128 {
        return Err(ApiError::Invalid("schema and table are required".into()));
    }
    let mode = b.mode.as_deref().unwrap_or("full");
    if (conn.kind == rdl_db::ICEBERG_REST || rdl_db::connections::FILE_KINDS.contains(&conn.kind.as_str())) && mode != "full" {
        return Err(ApiError::Invalid("Catalog and file tables are imported whole (mode \"full\")".into()));
    }
    let imp = s
        .db
        .create_import(
            &scope,
            &NewDataImport {
                project,
                connection_id: b.connection_id,
                source_schema: schema,
                source_table: table,
                mode,
                cursor_column: b.cursor_column.as_deref().map(str::trim).filter(|c| !c.is_empty()),
                refresh_hours: b.refresh_hours,
            },
        )
        .await?;
    let job_id = enqueue(&s, &scope, &imp).await?;
    Ok((StatusCode::CREATED, Json(ImportStarted { import: imp, job_id })))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/imports/{import_id}/run", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("import_id" = Uuid, Path, description = "Import id")),
    responses((status = 202, description = "Re-import queued", body = ImportStarted), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, description = "Already running", body = crate::error::ErrorBody), (status = 503, body = crate::error::ErrorBody)))]
pub async fn run_import(State(s): State<AppState>, u: AuthUser, Path((tenant_id, id)): Path<(Uuid, Uuid)>) -> ApiResult<(StatusCode, Json<ImportStarted>)> {
    enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let imp = s.db.get_import(&scope, id).await?;
    if imp.last_status == "running" {
        return Err(ApiError::Conflict("This import is already running.".into()));
    }
    let job_id = enqueue(&s, &scope, &imp).await?;
    Ok((StatusCode::ACCEPTED, Json(ImportStarted { import: imp, job_id })))
}

#[derive(Deserialize, ToSchema)]
pub struct ScheduleImport {
    /// Hours between refreshes (1–8760); `null` = on demand only.
    refresh_hours: Option<i32>,
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/imports/{import_id}", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("import_id" = Uuid, Path, description = "Import id")),
    request_body = ScheduleImport,
    responses((status = 200, body = DataImport), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn schedule_import(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, id)): Path<(Uuid, Uuid)>,
    Json(b): Json<ScheduleImport>,
) -> ApiResult<Json<DataImport>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    Ok(Json(s.db.set_import_schedule(&scope, id, b.refresh_hours).await?))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/imports/{import_id}", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("import_id" = Uuid, Path, description = "Import id")),
    responses((status = 204, description = "Import stopped; tables already imported stay"), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn delete_import(State(s): State<AppState>, u: AuthUser, Path((tenant_id, id)): Path<(Uuid, Uuid)>) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    s.db.delete_import(&scope, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
