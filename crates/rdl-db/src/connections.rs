//! Database connections and imports (EN-1.1, EN-1.2, TD-051). Connections are
//! managed by organisation admins; passwords are sealed with [`SecretBox`] and
//! never serialised. Imports belong to a project; each run becomes a virtual
//! upload so the normal ingestion pipeline applies.

use crate::audit::{self, AuditEvent};
use crate::secretbox::SecretBox;
use crate::uploads::DatasetFile;
use crate::{Db, DbError, DbResult, Job};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use uuid::Uuid;

pub const CONNECTION_KINDS: [&str; 12] = [
    "postgres",
    "mysql",
    "sqlserver",
    "oracle",
    "redshift",
    "iceberg_rest",
    "s3_files",
    "azure_files",
    "gcs_files",
    "snowflake",
    "databricks",
    "bigquery",
];
/// Read through an HTTPS SQL API with a warehouse (TD-063, TD-065): Snowflake's
/// warehouse, or a Databricks SQL warehouse id.
pub const WAREHOUSE_KINDS: [&str; 2] = ["snowflake", "databricks"];
/// Databases an on-premises agent can read (EN-1.4, TD-064). Oracle only this way.
pub const AGENT_KINDS: [&str; 4] = ["postgres", "mysql", "sqlserver", "oracle"];
/// Parquet / Delta Lake folders in object storage (EN-2.2, TD-057).
pub const FILE_KINDS: [&str; 3] = ["s3_files", "azure_files", "gcs_files"];
/// An Iceberg REST catalog (EN-2.1, TD-052): tables are copied in whole.
pub const ICEBERG_REST: &str = "iceberg_rest";
pub const TLS_MODES: [&str; 3] = ["verify_full", "require", "disable"];
/// Connections per organisation.
pub const MAX_CONNECTIONS: i64 = 50;
/// Imports per project.
pub const MAX_IMPORTS_PER_PROJECT: i64 = 200;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DataConnection {
    pub id: Uuid,
    pub name: String,
    pub kind: String,
    pub host: String,
    pub port: i32,
    pub database_name: String,
    pub username: String,
    /// URL path of an Iceberg REST catalog (e.g. `/api/catalog`); empty otherwise.
    pub path: String,
    /// OAuth2 scope requested from an Iceberg REST catalog; empty = default.
    pub oauth_scope: String,
    /// Snowflake: the warehouse that runs the queries, and the role (empty = the user's
    /// default). Databricks: the SQL warehouse id (no role).
    pub warehouse: String,
    pub role_name: String,
    pub tls: String,
    /// Read through this on-premises agent (EN-1.4); host, database, user and
    /// password then live only in the agent's configuration.
    pub agent_id: Option<Uuid>,
    /// When the agent last reported this source's tables.
    pub agent_tables_at: Option<DateTime<Utc>>,
    pub last_tested_at: Option<DateTime<Utc>>,
    pub last_test_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(skip)]
    pub tenant_id: Uuid,
    #[serde(skip)]
    pub secret_ciphertext: Vec<u8>,
    #[serde(skip)]
    pub secret_nonce: Vec<u8>,
    /// The tables the agent reported (a JSON array of source tables).
    #[serde(skip)]
    pub agent_tables: Option<serde_json::Value>,
}

/// Fields of a connection. `password: None` on update keeps the stored one.
#[derive(Debug, Clone)]
pub struct ConnectionInput<'a> {
    pub name: &'a str,
    pub kind: &'a str,
    pub host: &'a str,
    pub port: i32,
    pub database_name: &'a str,
    pub username: &'a str,
    pub path: &'a str,
    pub oauth_scope: &'a str,
    pub warehouse: &'a str,
    pub role_name: &'a str,
    pub tls: &'a str,
    pub password: Option<&'a str>,
    pub agent_id: Option<Uuid>,
}

impl ConnectionInput<'_> {
    fn validate(&self) -> DbResult<()> {
        let bad = |f: &str| Err(DbError::Invalid(f.into()));
        if self.name.trim().is_empty() || self.name.chars().count() > 120 {
            return bad("name");
        }
        if !CONNECTION_KINDS.contains(&self.kind) {
            return bad("kind");
        }
        if !TLS_MODES.contains(&self.tls) {
            return bad("tls");
        }
        if self.agent_id.is_some() {
            // Everything but the name and kind is in the agent's configuration.
            if !AGENT_KINDS.contains(&self.kind) || !(1..=65535).contains(&self.port) {
                return bad("kind");
            }
            if !self.host.is_empty()
                || !self.database_name.is_empty()
                || !self.username.is_empty()
                || self.password.is_some()
            {
                return bad("host");
            }
            if !(self.path.is_empty()
                && self.oauth_scope.is_empty()
                && self.warehouse.is_empty()
                && self.role_name.is_empty())
            {
                return bad("path");
            }
            return Ok(());
        }
        if self.kind == "oracle" {
            return bad("agent_id");
        }
        let host_ok = !self.host.is_empty()
            && self.host.len() <= 253
            && self
                .host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'));
        if !host_ok {
            return bad("host");
        }
        if !(1..=65535).contains(&self.port) {
            return bad("port");
        }
        if self.database_name.trim().is_empty() || self.database_name.chars().count() > 128 {
            return bad("database_name");
        }
        let iceberg = self.kind == ICEBERG_REST;
        let files = FILE_KINDS.contains(&self.kind);
        // Databricks: a client id only for OAuth with a service principal (else a token).
        let no_user = iceberg || matches!(self.kind, "gcs_files" | "databricks" | "bigquery");
        if self.kind == "bigquery" && self.host != "bigquery.googleapis.com" {
            return bad("host");
        }
        if (!no_user && self.username.trim().is_empty()) || self.username.chars().count() > 128 {
            return bad("username");
        }
        let path_ok = self.path.is_empty()
            || ((iceberg || files)
                && self.path.len() <= 256
                && self.path.starts_with('/')
                && self.path.chars().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '~' | '/' | '%' | '-')
                }));
        if !path_ok {
            return bad("path");
        }
        if (!iceberg && !self.oauth_scope.is_empty())
            || self.oauth_scope.chars().count() > 200
            || self.oauth_scope.chars().any(char::is_control)
        {
            return bad("oauth_scope");
        }
        let snowflake = self.kind == "snowflake";
        let warehouse = WAREHOUSE_KINDS.contains(&self.kind);
        let ident_ok =
            |s: &str| s.chars().count() <= 255 && !s.chars().any(|c| c.is_control() || c == '"');
        if (warehouse && self.warehouse.trim().is_empty())
            || (!warehouse && !self.warehouse.is_empty())
            || !ident_ok(self.warehouse)
        {
            return bad("warehouse");
        }
        if (!snowflake && !self.role_name.is_empty()) || !ident_ok(self.role_name) {
            return bad("role_name");
        }
        // A GCS service account key is a JSON document of about 2.4 kB.
        if self
            .password
            .is_some_and(|p| p.is_empty() || p.len() > 3800)
        {
            return bad("password");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DataImport {
    pub id: Uuid,
    pub project_id: Uuid,
    pub connection_id: Uuid,
    pub source_schema: String,
    pub source_table: String,
    /// `full` (each run replaces the data) or `incremental` (new rows only).
    pub mode: String,
    pub cursor_column: Option<String>,
    pub cursor_value: Option<String>,
    /// Hours between scheduled refreshes; `None` = only on demand.
    pub refresh_hours: Option<i32>,
    pub next_run_at: Option<DateTime<Utc>>,
    /// The project table the data lands in (after the first run is ingested).
    #[sqlx(default)]
    pub table_id: Option<Uuid>,
    pub last_status: String,
    pub last_error: Option<String>,
    pub last_run_at: Option<DateTime<Utc>>,
    pub last_row_count: Option<i64>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    #[serde(skip)]
    pub tenant_id: Uuid,
    #[serde(skip)]
    pub first_file_id: Option<Uuid>,
    #[serde(skip)]
    pub last_file_id: Option<Uuid>,
    #[serde(skip)]
    pub pending_cursor: Option<String>,
}

#[derive(Debug, Clone)]
pub struct NewDataImport<'a> {
    pub project: ProjectId,
    pub connection_id: Uuid,
    pub source_schema: &'a str,
    pub source_table: &'a str,
    pub mode: &'a str,
    pub cursor_column: Option<&'a str>,
    pub refresh_hours: Option<i32>,
}

/// What a run does with the file it produced.
#[derive(Debug, Clone)]
pub struct ImportFile<'a> {
    pub import: &'a DataImport,
    pub original_name: &'a str,
    pub file_name: &'a str,
    pub size: i64,
    pub sha256: &'a str,
    pub session_id: Uuid,
    pub target_table: Option<Uuid>,
    pub mode: &'a str,
    pub source: serde_json::Value,
    pub rows: i64,
    pub next_cursor: Option<String>,
}

/// The target of an import's next run, worked out from earlier runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportTarget {
    /// No table yet: the file becomes a new table.
    New,
    /// Write into this table (append or replace).
    Table(Uuid),
    /// An earlier run's file is still being ingested.
    Busy,
}

macro_rules! select_import {
    () => {
        "SELECT d.*, t.id AS table_id FROM data_imports d
           LEFT JOIN dataset_tables t ON t.tenant_id = d.tenant_id AND t.dataset_file_id = d.first_file_id"
    };
}

impl Db {
    pub async fn list_connections(&self, scope: &TenantScope) -> DbResult<Vec<DataConnection>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, DataConnection>(
            "SELECT * FROM data_connections WHERE tenant_id = $1 ORDER BY name",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    pub async fn get_connection(&self, scope: &TenantScope, id: Uuid) -> DbResult<DataConnection> {
        let mut tx = self.tenant_tx(scope).await?;
        let c = sqlx::query_as::<_, DataConnection>(
            "SELECT * FROM data_connections WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        tx.commit().await?;
        Ok(c)
    }

    pub async fn create_connection(
        &self,
        scope: &TenantScope,
        keys: &SecretBox,
        c: &ConnectionInput<'_>,
    ) -> DbResult<DataConnection> {
        c.validate()?;
        // An agent connection has no password here: it stays with the agent.
        let password = match c.agent_id {
            Some(_) => "",
            None => c
                .password
                .ok_or_else(|| DbError::Invalid("password".into()))?,
        };
        let id = Uuid::now_v7();
        let (ct, nonce) = keys.seal(scope.tenant_id.as_uuid(), id, password);
        let mut tx = self.tenant_tx(scope).await?;
        let n: i64 =
            sqlx::query_scalar("SELECT count(*) FROM data_connections WHERE tenant_id = $1")
                .bind(scope.tenant_id.as_uuid())
                .fetch_one(&mut *tx)
                .await?;
        if n >= MAX_CONNECTIONS {
            return Err(DbError::Conflict(format!(
                "An organisation can have at most {MAX_CONNECTIONS} connections."
            )));
        }
        let row = sqlx::query_as::<_, DataConnection>(
            "INSERT INTO data_connections (id, tenant_id, name, kind, host, port, database_name, username, tls,
                                           secret_ciphertext, secret_nonce, created_by, path, oauth_scope, warehouse, role_name, agent_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17) RETURNING *",
        )
        .bind(id)
        .bind(scope.tenant_id.as_uuid())
        .bind(c.name.trim())
        .bind(c.kind)
        .bind(c.host)
        .bind(c.port)
        .bind(c.database_name.trim())
        .bind(c.username.trim())
        .bind(c.tls)
        .bind(&ct)
        .bind(&nonce)
        .bind(scope.actor.as_uuid())
        .bind(c.path)
        .bind(c.oauth_scope.trim())
        .bind(c.warehouse.trim())
        .bind(c.role_name.trim())
        .bind(c.agent_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("connection.create", "data_connection", id)
            .with_metadata(serde_json::json!({ "kind": c.kind, "host": c.host, "tls": c.tls, "agent_id": c.agent_id }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(row)
    }

    pub async fn update_connection(
        &self,
        scope: &TenantScope,
        keys: &SecretBox,
        id: Uuid,
        c: &ConnectionInput<'_>,
    ) -> DbResult<DataConnection> {
        c.validate()?;
        let sealed = c
            .password
            .map(|p| keys.seal(scope.tenant_id.as_uuid(), id, p));
        let mut tx = self.tenant_tx(scope).await?;
        if c.agent_id.is_none() && c.password.is_none() {
            // Moving a connection off its agent: there is no stored password to keep.
            let was_agent: Option<Option<Uuid>> = sqlx::query_scalar(
                "SELECT agent_id FROM data_connections WHERE tenant_id = $1 AND id = $2",
            )
            .bind(scope.tenant_id.as_uuid())
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
            if matches!(was_agent, Some(Some(_))) {
                return Err(DbError::Invalid("password".into()));
            }
        }
        let row = sqlx::query_as::<_, DataConnection>(
            "UPDATE data_connections SET name = $3, kind = $4, host = $5, port = $6, database_name = $7,
                    username = $8, tls = $9, path = $12, oauth_scope = $13, warehouse = $14, role_name = $15,
                    agent_id = $16, agent_tables = CASE WHEN agent_id IS NOT DISTINCT FROM $16 THEN agent_tables END,
                    agent_tables_at = CASE WHEN agent_id IS NOT DISTINCT FROM $16 THEN agent_tables_at END,
                    secret_ciphertext = coalesce($10, secret_ciphertext), secret_nonce = coalesce($11, secret_nonce),
                    last_tested_at = NULL, last_test_error = NULL, updated_at = now()
              WHERE tenant_id = $1 AND id = $2 RETURNING *",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(c.name.trim())
        .bind(c.kind)
        .bind(c.host)
        .bind(c.port)
        .bind(c.database_name.trim())
        .bind(c.username.trim())
        .bind(c.tls)
        .bind(sealed.as_ref().map(|s| &s.0))
        .bind(sealed.as_ref().map(|s| &s.1))
        .bind(c.path)
        .bind(c.oauth_scope.trim())
        .bind(c.warehouse.trim())
        .bind(c.role_name.trim())
        .bind(c.agent_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?
        .ok_or(DbError::NotFound)?;
        let ev = AuditEvent::success("connection.update", "data_connection", id).with_metadata(
            serde_json::json!({ "kind": c.kind, "host": c.host, "tls": c.tls, "password_changed": c.password.is_some() }),
        );
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(row)
    }

    /// Deletes the connection and its imports; tables already imported stay.
    pub async fn delete_connection(&self, scope: &TenantScope, id: Uuid) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query("DELETE FROM data_connections WHERE tenant_id = $1 AND id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("connection.delete", "data_connection", id);
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn record_connection_test(
        &self,
        scope: &TenantScope,
        id: Uuid,
        error: Option<&str>,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query(
            "UPDATE data_connections SET last_tested_at = now(), last_test_error = $3 WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(error.map(|e| e.chars().take(1000).collect::<String>()))
        .execute(&mut *tx)
        .await?;
        let ev = AuditEvent::success("connection.test", "data_connection", id)
            .with_metadata(serde_json::json!({ "ok": error.is_none() }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    // ── Imports ──────────────────────────────────────────────────────────

    pub async fn create_import(
        &self,
        scope: &TenantScope,
        i: &NewDataImport<'_>,
    ) -> DbResult<DataImport> {
        let bad = |f: &str| Err(DbError::Invalid(f.into()));
        if i.mode != "full" && i.mode != "incremental" {
            return bad("mode");
        }
        if (i.mode == "incremental") != i.cursor_column.is_some() {
            return bad("cursor_column");
        }
        if i.refresh_hours.is_some_and(|h| !(1..=8760).contains(&h)) {
            return bad("refresh_hours");
        }
        let mut tx = self.tenant_tx(scope).await?;
        let n: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM data_imports WHERE tenant_id = $1 AND project_id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(i.project.as_uuid())
        .fetch_one(&mut *tx)
        .await?;
        if n >= MAX_IMPORTS_PER_PROJECT {
            return Err(DbError::Conflict(format!(
                "A project can have at most {MAX_IMPORTS_PER_PROJECT} database imports."
            )));
        }
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO data_imports (id, tenant_id, project_id, connection_id, source_schema, source_table, mode,
                                       cursor_column, refresh_hours, next_run_at, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9,
                     CASE WHEN $9::int IS NULL THEN NULL ELSE now() + make_interval(hours => $9::int) END, $10)",
        )
        .bind(id)
        .bind(scope.tenant_id.as_uuid())
        .bind(i.project.as_uuid())
        .bind(i.connection_id)
        .bind(i.source_schema)
        .bind(i.source_table)
        .bind(i.mode)
        .bind(i.cursor_column)
        .bind(i.refresh_hours)
        .bind(scope.actor.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("import.create", "data_import", id).with_metadata(serde_json::json!({
            "project_id": i.project.as_uuid(), "connection_id": i.connection_id,
            "table": format!("{}.{}", i.source_schema, i.source_table), "mode": i.mode, "refresh_hours": i.refresh_hours,
        }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.get_import(scope, id).await
    }

    pub async fn get_import(&self, scope: &TenantScope, id: Uuid) -> DbResult<DataImport> {
        let mut tx = self.tenant_tx(scope).await?;
        let r = sqlx::query_as::<_, DataImport>(concat!(
            select_import!(),
            " WHERE d.tenant_id = $1 AND d.id = $2"
        ))
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        tx.commit().await?;
        Ok(r)
    }

    pub async fn list_imports(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Vec<DataImport>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, DataImport>(concat!(
            select_import!(),
            " WHERE d.tenant_id = $1 AND d.project_id = $2 ORDER BY d.created_at DESC"
        ))
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    /// Change the schedule (`None` = on demand only).
    pub async fn set_import_schedule(
        &self,
        scope: &TenantScope,
        id: Uuid,
        refresh_hours: Option<i32>,
    ) -> DbResult<DataImport> {
        if refresh_hours.is_some_and(|h| !(1..=8760).contains(&h)) {
            return Err(DbError::Invalid("refresh_hours".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE data_imports SET refresh_hours = $3,
                    next_run_at = CASE WHEN $3::int IS NULL THEN NULL ELSE now() + make_interval(hours => $3::int) END,
                    updated_at = now()
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(refresh_hours)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?
        .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("import.schedule", "data_import", id)
            .with_metadata(serde_json::json!({ "refresh_hours": refresh_hours }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.get_import(scope, id).await
    }

    /// Stop importing; the tables already imported stay in the project.
    pub async fn delete_import(&self, scope: &TenantScope, id: Uuid) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query("DELETE FROM data_imports WHERE tenant_id = $1 AND id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("import.delete", "data_import", id);
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Start a run: settle the previous run's file (commit or discard its cursor)
    /// and work out where this run's data goes. Marks the import `running`.
    pub async fn begin_import_run(
        &self,
        scope: &TenantScope,
        id: Uuid,
    ) -> DbResult<(DataImport, ImportTarget)> {
        let mut tx = self.tenant_tx(scope).await?;
        let imp = sqlx::query_as::<_, DataImport>(concat!(
            select_import!(),
            " WHERE d.tenant_id = $1 AND d.id = $2 FOR UPDATE OF d"
        ))
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        let last = imp.last_file_id;
        let last_status = match last {
            None => None,
            Some(f) => {
                sqlx::query_scalar::<_, String>(
                    "SELECT status FROM dataset_files WHERE tenant_id = $1 AND id = $2",
                )
                .bind(scope.tenant_id.as_uuid())
                .bind(f)
                .fetch_optional(&mut *tx)
                .await?
            }
        };
        if matches!(last_status.as_deref(), Some("quarantined" | "processing")) {
            tx.commit().await?;
            return Ok((imp, ImportTarget::Busy));
        }
        // The previous run's file is settled: keep its cursor only if it was ingested.
        let ingested = last_status.as_deref() == Some("ready");
        let mut first = imp.first_file_id;
        if first.is_some() && first == last && !ingested {
            first = None; // the first file never became a table: start over
        }
        sqlx::query(
            "UPDATE data_imports SET
                cursor_value = CASE WHEN $3 THEN coalesce(pending_cursor, cursor_value) ELSE cursor_value END,
                pending_cursor = NULL, first_file_id = $4,
                last_status = 'running', last_error = NULL, last_run_at = now(), updated_at = now()
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(ingested)
        .bind(first)
        .execute(&mut *tx)
        .await?;
        let table: Option<Uuid> =
            match first {
                None => None,
                Some(f) => sqlx::query_scalar(
                    "SELECT id FROM dataset_tables WHERE tenant_id = $1 AND dataset_file_id = $2",
                )
                .bind(scope.tenant_id.as_uuid())
                .bind(f)
                .fetch_optional(&mut *tx)
                .await?,
            };
        tx.commit().await?;
        let imp = self.get_import(scope, id).await?;
        let target = match (first, table) {
            (None, _) => ImportTarget::New,
            (Some(_), Some(t)) => ImportTarget::Table(t),
            (Some(_), None) => ImportTarget::Busy,
        };
        Ok((imp, target))
    }

    /// A run that found no rows (nothing new for an incremental import).
    pub async fn finish_import_empty(&self, scope: &TenantScope, id: Uuid) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query(
            "UPDATE data_imports SET last_status = 'succeeded', last_row_count = 0, updated_at = now()
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .execute(&mut *tx)
        .await?;
        let ev = AuditEvent::success("import.run", "data_import", id)
            .with_metadata(serde_json::json!({ "rows": 0 }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn fail_import_run(
        &self,
        scope: &TenantScope,
        id: Uuid,
        error: &str,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query(
            "UPDATE data_imports SET last_status = 'failed', last_error = $3, updated_at = now()
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(error.chars().take(1000).collect::<String>())
        .execute(&mut *tx)
        .await?;
        let ev = AuditEvent::failure("import.run", "data_import", id).with_metadata(
            serde_json::json!({ "error": error.chars().take(300).collect::<String>() }),
        );
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Record the run's file as a completed virtual upload (session, file and
    /// ingestion job in one transaction) and mark the run succeeded.
    pub async fn record_import_file(
        &self,
        scope: &TenantScope,
        f: &ImportFile<'_>,
        quarantine_key: &str,
        job_kind: &str,
    ) -> DbResult<(DatasetFile, Job)> {
        let imp = f.import;
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query(
            "INSERT INTO upload_sessions (id, tenant_id, project_id, actor_id, original_name, file_name, declared_size,
                                          status, expires_at, completed_at, target_table_id, target_mode)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 'completed', now() + interval '1 hour', now(), $8, $9)",
        )
        .bind(f.session_id)
        .bind(scope.tenant_id.as_uuid())
        .bind(imp.project_id)
        .bind(scope.actor.as_uuid())
        .bind(f.original_name)
        .bind(f.file_name)
        .bind(f.size)
        .bind(f.target_table)
        .bind(f.mode)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let file_id = Uuid::now_v7();
        let job = sqlx::query_as::<_, Job>(
            "INSERT INTO jobs (id, tenant_id, project_id, actor_id, kind, idempotency_key, payload, max_attempts)
             VALUES ($1, $2, $3, $4, $5, $6, $7, 3) RETURNING *",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(imp.project_id)
        .bind(scope.actor.as_uuid())
        .bind(job_kind)
        .bind(format!("upload:{}", f.session_id))
        .bind(serde_json::json!({ "dataset_file_id": file_id }))
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let file = sqlx::query_as::<_, DatasetFile>(
            "INSERT INTO dataset_files (id, tenant_id, project_id, upload_id, original_name, file_name, size, sha256,
                                        quarantine_key, ingest_job_id, created_by, target_table_id, target_mode, source)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) RETURNING *",
        )
        .bind(file_id)
        .bind(scope.tenant_id.as_uuid())
        .bind(imp.project_id)
        .bind(f.session_id)
        .bind(f.original_name)
        .bind(f.file_name)
        .bind(f.size)
        .bind(f.sha256)
        .bind(quarantine_key)
        .bind(job.id)
        .bind(scope.actor.as_uuid())
        .bind(f.target_table)
        .bind(f.mode)
        .bind(&f.source)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        sqlx::query(
            "UPDATE data_imports SET last_status = 'succeeded', last_row_count = $3, last_file_id = $4,
                    first_file_id = coalesce(first_file_id, $4), pending_cursor = $5, updated_at = now()
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(imp.id)
        .bind(f.rows)
        .bind(file.id)
        .bind(&f.next_cursor)
        .execute(&mut *tx)
        .await?;
        let ev = AuditEvent::success("import.run", "data_import", imp.id).with_metadata(serde_json::json!({
            "dataset_file_id": file.id, "rows": f.rows, "mode": f.mode, "size": f.size, "sha256": f.sha256,
        }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok((file, job))
    }

    /// Imports due for a scheduled refresh, across tenants; each is claimed once.
    pub async fn claim_due_imports(&self, max: i32) -> DbResult<Vec<(Uuid, Uuid, Uuid, Uuid)>> {
        Ok(sqlx::query_as("SELECT * FROM app_claim_due_imports($1)")
            .bind(max)
            .fetch_all(self.pool())
            .await?)
    }
}
