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
        .route(
            "/v1/tenants/{tenant_id}/connections",
            get(list_connections).post(create_connection),
        )
        .route(
            "/v1/tenants/{tenant_id}/connections/{connection_id}",
            put(update_connection).delete(delete_connection),
        )
        .route(
            "/v1/tenants/{tenant_id}/connections/{connection_id}/test",
            post(test_connection),
        )
        .route(
            "/v1/tenants/{tenant_id}/connections/{connection_id}/tables",
            get(connection_tables),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/imports",
            get(list_imports).post(create_import),
        )
        .route(
            "/v1/tenants/{tenant_id}/imports/{import_id}",
            put(schedule_import).delete(delete_import),
        )
        .route(
            "/v1/tenants/{tenant_id}/imports/{import_id}/run",
            post(run_import),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/imports/plan",
            post(plan_imports),
        )
        .route(
            "/v1/tenants/{tenant_id}/imports/{import_id}/reconcile",
            get(reconcile_import),
        )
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
    /// `postgres`, `mysql` (also MariaDB), `sqlserver` (also Azure SQL), `oracle` (through an agent only), `iceberg_rest`, `s3_files`, `azure_files`, `gcs_files` or `snowflake`.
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
    /// Snowflake only: the warehouse that runs the queries (required) and the role (optional).
    #[serde(default)]
    warehouse: String,
    #[serde(default)]
    role_name: String,
    /// Required when creating; omit when updating to keep the stored one. Never returned.
    password: Option<String>,
    /// Snowflake only: the passphrase of an encrypted key (`BEGIN ENCRYPTED PRIVATE KEY`).
    /// The key is decrypted here and sealed like any secret; the passphrase is not kept (KI-044).
    #[serde(default)]
    key_passphrase: Option<String>,
    /// `verify_full` (default), `require` (self-signed certificates) or `disable` (if allowed).
    tls: Option<String>,
    /// Read through this on-premises agent (EN-1.4): leave host, database, user and
    /// password empty; they are in the agent's configuration, under this connection's name.
    #[serde(default)]
    agent_id: Option<Uuid>,
}

impl ConnectionBody {
    /// Replace an encrypted Snowflake key by the decrypted one (KI-044).
    fn decrypt_key(&mut self) -> ApiResult<()> {
        let Some(passphrase) = self.key_passphrase.take() else {
            return Ok(());
        };
        if self.kind != "snowflake" {
            return Err(ApiError::Invalid(
                "key_passphrase is only for Snowflake key pairs".into(),
            ));
        }
        let pem = self.password.as_deref().ok_or_else(|| {
            ApiError::Invalid("give the encrypted private key as the password".into())
        })?;
        let key = rdl_ingest::connectors::decrypt_private_key(pem, &passphrase)
            .map_err(|e| ApiError::Invalid(e.to_string()))?;
        self.password = Some(key);
        Ok(())
    }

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
            warehouse: &self.warehouse,
            role_name: &self.role_name,
            tls: self.tls.as_deref().unwrap_or("verify_full"),
            password: self.password.as_deref(),
            agent_id: self.agent_id,
        }
    }
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/connections", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = Vec<DataConnection>), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_connections(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<Vec<DataConnection>>> {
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
    Json(mut b): Json<ConnectionBody>,
) -> ApiResult<(StatusCode, Json<DataConnection>)> {
    let cfg = enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    b.decrypt_key()?;
    let c =
        s.db.create_connection(&scope, &cfg.keys, &b.input())
            .await?;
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
    Json(mut b): Json<ConnectionBody>,
) -> ApiResult<Json<DataConnection>> {
    let cfg = enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    b.decrypt_key()?;
    Ok(Json(
        s.db.update_connection(&scope, &cfg.keys, id, &b.input())
            .await?,
    ))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/connections/{connection_id}", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("connection_id" = Uuid, Path, description = "Connection id")),
    responses((status = 204, description = "Deleted with its imports; tables already imported stay"), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn delete_connection(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    s.db.delete_connection(&scope, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn source_for(
    s: &AppState,
    scope: &TenantScope,
    cfg: &ImportSettings,
    id: Uuid,
) -> ApiResult<Source> {
    let c = s.db.get_connection(scope, id).await?;
    let password = cfg
        .keys
        .open(
            scope.tenant_id.as_uuid(),
            c.id,
            &c.secret_ciphertext,
            &c.secret_nonce,
        )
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
pub async fn test_connection(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<ConnectionTest>> {
    let cfg = enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    let src = source_for(&s, &scope, &cfg, id).await?;
    let mut r = list_tables(
        &src,
        &cfg.policy,
        cfg.limits.timeout.min(std::time::Duration::from_secs(30)),
    )
    .await;
    if let Some(a) = &src.agent {
        // EN-1.4: the agent must also be calling in (it does every few seconds while it runs).
        let agent = s.db.get_agent(&scope, a.agent_id).await?;
        let recent = agent
            .last_seen_at
            .is_some_and(|t| chrono::Utc::now() - t < chrono::Duration::minutes(5));
        if r.is_ok() && !recent {
            r = Err(rdl_ingest::connectors::ConnectorError::Connect(
                match agent.last_seen_at {
                    None => format!(
                        "The agent \"{}\" has never called in. Start it with its token.",
                        agent.name
                    ),
                    Some(t) => format!(
                        "The agent \"{}\" has not called in since {}. Check that it is running.",
                        agent.name,
                        t.format("%Y-%m-%d %H:%M UTC")
                    ),
                },
            ));
        }
    }
    let error = r.as_ref().err().map(|e| e.to_string());
    s.db.record_connection_test(&scope, id, error.as_deref())
        .await?;
    Ok(Json(ConnectionTest {
        ok: error.is_none(),
        tables: r.map(|t| t.len()).unwrap_or(0),
        error,
    }))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/connections/{connection_id}/tables", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("connection_id" = Uuid, Path, description = "Connection id")),
    responses((status = 200, description = "Tables and views the connection can read, with columns", body = Vec<SourceTable>),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 502, description = "The database could not be reached or refused", body = crate::error::ErrorBody), (status = 503, body = crate::error::ErrorBody)))]
pub async fn connection_tables(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<SourceTable>>> {
    let cfg = enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let src = source_for(&s, &scope, &cfg, id).await?;
    list_tables(
        &src,
        &cfg.policy,
        cfg.limits.timeout.min(std::time::Duration::from_secs(30)),
    )
    .await
    .map(Json)
    .map_err(|e| ApiError::Status(StatusCode::BAD_GATEWAY, "source_error", e.to_string()))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/imports", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, body = Vec<DataImport>), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_imports(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<DataImport>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    s.db.get_project(&scope, ProjectId(project_id)).await?;
    Ok(Json(
        s.db.list_imports(&scope, ProjectId(project_id)).await?,
    ))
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
    let (job, _) =
        s.db.enqueue_job(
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
    if (conn.kind == rdl_db::ICEBERG_REST
        || rdl_db::connections::FILE_KINDS.contains(&conn.kind.as_str()))
        && mode != "full"
    {
        return Err(ApiError::Invalid(
            "Catalog and file tables are imported whole (mode \"full\")".into(),
        ));
    }
    let imp =
        s.db.create_import(
            &scope,
            &NewDataImport {
                project,
                connection_id: b.connection_id,
                source_schema: schema,
                source_table: table,
                mode,
                cursor_column: b
                    .cursor_column
                    .as_deref()
                    .map(str::trim)
                    .filter(|c| !c.is_empty()),
                refresh_hours: b.refresh_hours,
            },
        )
        .await?;
    let job_id = enqueue(&s, &scope, &imp).await?;
    Ok((
        StatusCode::CREATED,
        Json(ImportStarted {
            import: imp,
            job_id,
        }),
    ))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/imports/{import_id}/run", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("import_id" = Uuid, Path, description = "Import id")),
    responses((status = 202, description = "Re-import queued", body = ImportStarted), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, description = "Already running", body = crate::error::ErrorBody), (status = 503, body = crate::error::ErrorBody)))]
pub async fn run_import(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<(StatusCode, Json<ImportStarted>)> {
    enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let imp = s.db.get_import(&scope, id).await?;
    if imp.last_status == "running" {
        return Err(ApiError::Conflict("This import is already running.".into()));
    }
    let job_id = enqueue(&s, &scope, &imp).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(ImportStarted {
            import: imp,
            job_id,
        }),
    ))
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
    Ok(Json(
        s.db.set_import_schedule(&scope, id, b.refresh_hours)
            .await?,
    ))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/imports/{import_id}", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("import_id" = Uuid, Path, description = "Import id")),
    responses((status = 204, description = "Import stopped; tables already imported stay"), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn delete_import(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    s.db.delete_import(&scope, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Most tables in one plan (EN-2.5).
const MAX_PLAN_TABLES: usize = 50;

#[derive(Deserialize, ToSchema)]
pub struct PlannedTable {
    schema: String,
    table: String,
}

#[derive(Deserialize, ToSchema)]
pub struct ImportPlan {
    connection_id: Uuid,
    /// 1-50 tables (as listed by the connection), each imported whole.
    tables: Vec<PlannedTable>,
    /// Only check that each table can be read (its first rows); create nothing.
    #[serde(default)]
    dry_run: bool,
    /// Refresh schedule for the created imports, in hours; omit for on demand.
    refresh_hours: Option<i32>,
}

#[derive(Serialize, ToSchema)]
pub struct PlanResult {
    schema: String,
    table: String,
    ok: bool,
    /// Why this table cannot be read or imported, in plain words.
    error: Option<String>,
    /// The created import (not on a dry run).
    import_id: Option<Uuid>,
}

/// EN-2.5 migration assistant: check many tables at once, then import them.
#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/imports/plan", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = ImportPlan,
    responses((status = 200, description = "One result per table, in order; created imports start at once", body = Vec<PlanResult>),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody), (status = 503, body = crate::error::ErrorBody)))]
pub async fn plan_imports(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<ImportPlan>,
) -> ApiResult<Json<Vec<PlanResult>>> {
    let cfg = enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    if b.tables.is_empty() || b.tables.len() > MAX_PLAN_TABLES {
        return Err(ApiError::Invalid(format!(
            "a plan has 1 to {MAX_PLAN_TABLES} tables"
        )));
    }
    let src = source_for(&s, &scope, &cfg, b.connection_id).await?;
    let probe_timeout = cfg.limits.timeout.min(std::time::Duration::from_secs(60));
    let mut out = Vec::with_capacity(b.tables.len());
    for t in &b.tables {
        let (schema, table) = (t.schema.trim(), t.table.trim());
        let result = if b.dry_run {
            rdl_ingest::connectors::probe(&src, &cfg.policy, schema, table, probe_timeout)
                .await
                .map(|_| None)
                .map_err(|e| e.to_string())
        } else {
            let created =
                s.db.create_import(
                    &scope,
                    &NewDataImport {
                        project,
                        connection_id: b.connection_id,
                        source_schema: schema,
                        source_table: table,
                        mode: "full",
                        cursor_column: None,
                        refresh_hours: b.refresh_hours,
                    },
                )
                .await;
            match created {
                Ok(imp) => enqueue(&s, &scope, &imp)
                    .await
                    .map(|_| Some(imp.id))
                    .map_err(|e| e.to_string()),
                Err(e) => Err(ApiError::from(e).to_string()),
            }
        };
        out.push(match result {
            Ok(import_id) => PlanResult {
                schema: schema.into(),
                table: table.into(),
                ok: true,
                error: None,
                import_id,
            },
            Err(error) => PlanResult {
                schema: schema.into(),
                table: table.into(),
                ok: false,
                error: Some(error),
                import_id: None,
            },
        });
    }
    Ok(Json(out))
}

#[derive(Serialize, ToSchema)]
pub struct ColumnCheck {
    name: String,
    /// Values that are not null, in the source (`None` when not counted there).
    source_non_null: Option<i64>,
    imported_non_null: i64,
    matches: Option<bool>,
}

#[derive(Serialize, ToSchema)]
pub struct Reconciliation {
    /// Rows in the source now; `None` for catalogs and files (counted at copy time).
    source_rows: Option<i64>,
    /// Rows in the project's table (its current version).
    imported_rows: i64,
    /// Rows the last run copied.
    last_run_rows: Option<i64>,
    columns: Vec<ColumnCheck>,
    /// True when every count that could be compared is equal.
    matches: bool,
}

/// EN-2.5 reconciliation report: row counts and non-null counts per column,
/// source against the imported table.
#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/imports/{import_id}/reconcile", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("import_id" = Uuid, Path, description = "Import id")),
    responses((status = 200, description = "Counts compared (audited `import.reconcile`)", body = Reconciliation),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Nothing has been imported yet", body = crate::error::ErrorBody),
              (status = 502, description = "The source could not be read", body = crate::error::ErrorBody),
              (status = 503, body = crate::error::ErrorBody)))]
pub async fn reconcile_import(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Reconciliation>> {
    let cfg = enabled(&s)?;
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let imp = s.db.get_import(&scope, id).await?;
    let project = ProjectId(imp.project_id);
    let table_id = imp
        .table_id
        .ok_or_else(|| ApiError::Conflict("Nothing has been imported yet.".into()))?;
    let lake = s
        .lake
        .as_ref()
        .ok_or_else(|| ApiError::Conflict("This deployment has no lakehouse tables.".into()))?;
    let table =
        s.db.list_dataset_tables(&scope, project)
            .await?
            .into_iter()
            .find(|t| t.id == table_id)
            .ok_or(ApiError::NotFound)?;
    let cols: Vec<String> = table.schema["fields"]
        .as_array()
        .map(|f| {
            f.iter()
                .filter_map(|c| c["name"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    // The imported side: one aggregate query over the current version.
    let quote = |c: &str| format!("\"{}\"", c.replace('"', "\"\""));
    let list = std::iter::once("COUNT(*)".to_string())
        .chain(cols.iter().map(|c| format!("COUNT({})", quote(c))))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!("SELECT {list} FROM {}", quote(&table.alias));
    let tables = rdl_lake::runs::project_tables(&s.db, &scope, project, &Default::default())
        .await
        .map_err(|e| ApiError::Internal(anyhow::anyhow!(e.to_string())))?;
    let mut limits = rdl_lake::query::QueryLimits {
        max_rows: 1,
        ..s.settings.query.limits()
    };
    limits.timeout = limits.timeout.max(std::time::Duration::from_secs(30));
    let r = lake
        .query(&tables, &sql, limits)
        .await
        .map_err(|e| ApiError::Internal(anyhow::anyhow!(e.to_string())))?;
    let as_i64 = |v: &serde_json::Value| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|x| x.parse().ok()))
            .unwrap_or(0)
    };
    let imported: Vec<i64> = r
        .rows
        .first()
        .map(|row| row.iter().map(as_i64).collect())
        .unwrap_or_default();

    // The source side.
    let src = source_for(&s, &scope, &cfg, imp.connection_id).await?;
    let source = rdl_ingest::connectors::source_counts(
        &src,
        &cfg.policy,
        &imp.source_schema,
        &imp.source_table,
        &cols,
        cfg.limits.timeout,
    )
    .await
    .map_err(|e| ApiError::Status(StatusCode::BAD_GATEWAY, "source_error", e.to_string()))?;

    let columns: Vec<ColumnCheck> = cols
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let src_n = source.as_ref().and_then(|v| v.get(i + 1).copied());
            let imp_n = imported.get(i + 1).copied().unwrap_or(0);
            ColumnCheck {
                name: name.clone(),
                source_non_null: src_n,
                imported_non_null: imp_n,
                matches: src_n.map(|n| n == imp_n),
            }
        })
        .collect();
    let source_rows = source.as_ref().and_then(|v| v.first().copied());
    let imported_rows = imported.first().copied().unwrap_or(0);
    let matches = source_rows.is_none_or(|n| n == imported_rows)
        && columns.iter().all(|c| c.matches != Some(false));
    s.db.record_audit(
        &scope,
        rdl_db::AuditEvent::success("import.reconcile", "data_import", id)
            .with_metadata(serde_json::json!({ "matches": matches, "source_rows": source_rows, "imported_rows": imported_rows })),
    )
    .await?;
    Ok(Json(Reconciliation {
        source_rows,
        imported_rows,
        last_run_rows: imp.last_row_count,
        columns,
        matches,
    }))
}
