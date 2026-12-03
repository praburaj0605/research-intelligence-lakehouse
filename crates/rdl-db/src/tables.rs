//! Silver table registry (US-6.2).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DatasetTable {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub project_id: Uuid,
    pub dataset_file_id: Uuid,
    /// Iceberg namespace in the catalog.
    pub catalog_namespace: String,
    pub table_name: String,
    /// Name to use in SQL (`SELECT * FROM <alias>`), unique in the project.
    pub alias: String,
    /// Human title (defaults to the file name).
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    #[serde(skip)]
    pub column_names: String,
    /// Storage location; internal (clients reach data through the API).
    #[serde(skip)]
    pub location: String,
    /// Current Iceberg snapshot id, as a decimal string: Iceberg ids use the
    /// full 64-bit range, beyond what JSON numbers keep exactly in browsers.
    #[serde(serialize_with = "as_string")]
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub snapshot_id: i64,
    pub row_count: i64,
    pub column_count: i32,
    /// Iceberg schema (field ids, names, types).
    #[cfg_attr(feature = "openapi", schema(value_type = std::collections::HashMap<String, serde_json::Value>))]
    pub schema: serde_json::Value,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub job_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// `public`, `internal` (default), `confidential`, `sensitive` or `restricted` (doc 04 §6).
    pub sensitivity: String,
    /// Columns excluded from AI context and AI-proposed SQL.
    pub sensitive_columns: Vec<String>,
    /// The steward or admin who last classified the table; null = not reviewed.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub classified_by: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub classified_at: Option<DateTime<Utc>>,
    pub classification_note: String,
}

/// Sensitivity labels, least to most protected.
pub const SENSITIVITY_LABELS: &[&str] = &[
    "public",
    "internal",
    "confidential",
    "sensitive",
    "restricted",
];

/// Downloads of this label are refused (US-10.1).
pub fn export_blocked(label: &str) -> bool {
    matches!(label, "sensitive" | "restricted")
}

/// Column names that usually hold personal data, for a suggested label.
const PERSONAL_HINTS: &[&str] = &[
    "email",
    "e_mail",
    "phone",
    "mobile",
    "ssn",
    "social_security",
    "passport",
    "national_id",
    "nhs",
    "aadhaar",
    "first_name",
    "last_name",
    "surname",
    "full_name",
    "given_name",
    "dob",
    "date_of_birth",
    "birth_date",
    "birthdate",
    "address",
    "street",
    "postcode",
    "zip",
    "ip_address",
    "student_id",
    "patient",
    "mrn",
    "diagnosis",
    "medical",
    "ethnicity",
    "religion",
    "gender",
    "sexual",
    "salary",
    "income",
];

/// Columns whose names suggest personal data, and the label that suggests.
pub fn suggest_sensitivity(column_names: &[String]) -> (String, Vec<String>) {
    let norm = |s: &str| s.to_lowercase().replace([' ', '-', '.'], "_");
    let flagged: Vec<String> = column_names
        .iter()
        .filter(|c| {
            let n = norm(c);
            n == "name"
                || PERSONAL_HINTS.iter().any(|h| {
                    n == *h || n.starts_with(&format!("{h}_")) || n.ends_with(&format!("_{h}"))
                })
        })
        .cloned()
        .collect();
    let label = if flagged.is_empty() {
        "internal"
    } else {
        "sensitive"
    };
    (label.to_string(), flagged)
}

impl DatasetTable {
    /// Column names from the Iceberg schema.
    pub fn columns(&self) -> Vec<String> {
        self.schema["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f["name"].as_str().map(String::from))
            .collect()
    }
}

/// Input for [`Db::save_dataset_table`].
#[derive(Debug, Clone, Copy)]
pub struct NewDatasetTable<'a> {
    pub file_id: Uuid,
    pub namespace: &'a str,
    pub table_name: &'a str,
    pub location: &'a str,
    pub snapshot_id: i64,
    pub rows: i64,
    pub cols: i32,
    pub schema: &'a serde_json::Value,
    pub job_id: Option<Uuid>,
}

impl Db {
    /// Record (or update after a re-run) the table of a dataset file. The
    /// project comes from the file row, never from the caller.
    pub async fn save_dataset_table(
        &self,
        scope: &TenantScope,
        t: &NewDatasetTable<'_>,
    ) -> DbResult<DatasetTable> {
        let mut tx = self.tenant_tx(scope).await?;
        let file: Option<(Uuid, String)> = sqlx::query_as(
            "SELECT project_id, original_name FROM dataset_files WHERE tenant_id = $1 AND id = $2 AND status = 'ready'",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(t.file_id)
        .fetch_optional(&mut *tx)
        .await?;
        let (project, original_name) = file.ok_or(DbError::NotFound)?;
        let column_names = column_names(t.schema);
        // Keep an existing alias; otherwise the first free one from the file name.
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT alias FROM dataset_tables WHERE tenant_id = $1 AND dataset_file_id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(t.file_id)
        .fetch_optional(&mut *tx)
        .await?;
        let alias = match existing {
            Some(a) => a,
            None => {
                let base = alias_base(&original_name);
                let taken: Vec<String> = sqlx::query_scalar(
                    "SELECT alias FROM dataset_tables WHERE tenant_id = $1 AND project_id = $2 AND left(alias, $4) = $3",
                )
                .bind(scope.tenant_id.as_uuid())
                .bind(project)
                .bind(&base)
                .bind(base.len() as i32)
                .fetch_all(&mut *tx)
                .await?;
                free_alias(&base, &taken)
            }
        };
        let (row, created) = sqlx::query_as::<_, (Uuid, bool)>(
            "INSERT INTO dataset_tables (id, tenant_id, project_id, dataset_file_id, catalog_namespace, table_name,
                                         location, snapshot_id, row_count, column_count, schema, job_id, alias,
                                         title, column_names)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
             ON CONFLICT (tenant_id, dataset_file_id) DO UPDATE SET
                 catalog_namespace = EXCLUDED.catalog_namespace, table_name = EXCLUDED.table_name,
                 location = EXCLUDED.location, snapshot_id = EXCLUDED.snapshot_id,
                 row_count = EXCLUDED.row_count, column_count = EXCLUDED.column_count,
                 schema = EXCLUDED.schema, job_id = EXCLUDED.job_id, column_names = EXCLUDED.column_names,
                 updated_at = now()
             RETURNING id, (xmax = 0)",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(project)
        .bind(t.file_id)
        .bind(t.namespace)
        .bind(t.table_name)
        .bind(t.location)
        .bind(t.snapshot_id)
        .bind(t.rows)
        .bind(t.cols)
        .bind(t.schema)
        .bind(t.job_id)
        .bind(&alias)
        .bind(original_name.chars().take(300).collect::<String>())
        .bind(&column_names)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        if created {
            sqlx::query(
                "INSERT INTO dataset_table_versions (id, tenant_id, table_id, dataset_file_id, version, snapshot_id,
                                                     rows_added, total_rows, column_count, job_id)
                 VALUES ($1, $2, $3, $4, 1, $5, $6, $6, $7, $8)",
            )
            .bind(Uuid::now_v7())
            .bind(scope.tenant_id.as_uuid())
            .bind(row)
            .bind(t.file_id)
            .bind(t.snapshot_id)
            .bind(t.rows)
            .bind(t.cols)
            .bind(t.job_id)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from_sqlx)?;
        }
        let action = if created {
            "dataset_table.create"
        } else {
            "dataset_table.update"
        };
        let ev =
            AuditEvent::success(action, "dataset_table", row).with_metadata(serde_json::json!({
                "dataset_file_id": t.file_id,
                "snapshot_id": t.snapshot_id.to_string(),
                "rows": t.rows,
            }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        let saved = sqlx::query_as::<_, DatasetTable>(
            "SELECT * FROM dataset_tables WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(row)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(saved)
    }

    pub async fn list_dataset_tables(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Vec<DatasetTable>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, DatasetTable>(
            "SELECT * FROM dataset_tables WHERE tenant_id = $1 AND project_id = $2 ORDER BY created_at DESC LIMIT 500",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    /// The table of a dataset file, or NotFound.
    pub async fn file_table(&self, scope: &TenantScope, file_id: Uuid) -> DbResult<DatasetTable> {
        let mut tx = self.tenant_tx(scope).await?;
        let t = sqlx::query_as::<_, DatasetTable>(
            "SELECT * FROM dataset_tables WHERE tenant_id = $1 AND dataset_file_id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(file_id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        t.ok_or(DbError::NotFound)
    }
}

fn as_string<S: serde::Serializer>(v: &i64, s: S) -> Result<S::Ok, S::Error> {
    s.collect_str(v)
}

/// One version (Iceberg snapshot) of a table.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DatasetTableVersion {
    pub id: Uuid,
    pub table_id: Uuid,
    pub dataset_file_id: Uuid,
    pub version: i32,
    /// Iceberg snapshot id as a decimal string (see `DatasetTable::snapshot_id`).
    #[serde(serialize_with = "as_string")]
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub snapshot_id: i64,
    pub rows_added: i64,
    pub total_rows: i64,
    pub column_count: i32,
    /// Columns this version added to the table schema.
    #[cfg_attr(feature = "openapi", schema(value_type = Vec<String>))]
    pub added_columns: serde_json::Value,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub job_id: Option<Uuid>,
    pub created_at: DateTime<Utc>,
    #[serde(skip)]
    pub tenant_id: Uuid,
    /// TD-051: set when this version's data lives in its own Iceberg table (a full
    /// refresh, or a version from before one); `None` means the table's current one.
    #[serde(skip)]
    pub catalog_namespace: Option<String>,
    #[serde(skip)]
    pub table_name: Option<String>,
}

/// A full refresh (TD-051): the new Iceberg table holding all of the table's data.
#[derive(Debug, Clone)]
pub struct NewTableReplacement<'a> {
    pub table_id: Uuid,
    pub file_id: Uuid,
    pub namespace: &'a str,
    pub table_name: &'a str,
    pub location: &'a str,
    pub snapshot_id: i64,
    pub rows: i64,
    pub cols: i32,
    pub schema: &'a serde_json::Value,
    pub job_id: Option<Uuid>,
}

/// Input for [`Db::append_table_version`].
#[derive(Debug, Clone, Copy)]
pub struct NewTableVersion<'a> {
    pub table_id: Uuid,
    pub file_id: Uuid,
    pub snapshot_id: i64,
    pub rows_added: i64,
    pub total_rows: i64,
    pub cols: i32,
    pub schema: &'a serde_json::Value,
    pub added_columns: &'a [String],
    pub job_id: Option<Uuid>,
}

impl Db {
    /// A table of the caller's tenant, or NotFound.
    pub async fn get_dataset_table(&self, scope: &TenantScope, id: Uuid) -> DbResult<DatasetTable> {
        let mut tx = self.tenant_tx(scope).await?;
        let t = sqlx::query_as::<_, DatasetTable>(
            "SELECT * FROM dataset_tables WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        t.ok_or(DbError::NotFound)
    }

    /// Record an appended file as the table's next version and move the
    /// table to its snapshot. Idempotent per file.
    pub async fn append_table_version(
        &self,
        scope: &TenantScope,
        v: &NewTableVersion<'_>,
    ) -> DbResult<DatasetTableVersion> {
        let mut tx = self.tenant_tx(scope).await?;
        // Serialise appends to one table so version numbers stay dense.
        let ok: Option<Uuid> = sqlx::query_scalar(
            "SELECT t.id FROM dataset_tables t JOIN dataset_files f ON f.tenant_id = t.tenant_id AND f.target_table_id = t.id
             WHERE t.tenant_id = $1 AND t.id = $2 AND f.id = $3 AND f.status = 'ready' AND f.project_id = t.project_id
             FOR UPDATE OF t",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(v.table_id)
        .bind(v.file_id)
        .fetch_optional(&mut *tx)
        .await?;
        ok.ok_or(DbError::NotFound)?;
        if let Some(existing) = sqlx::query_as::<_, DatasetTableVersion>(
            "SELECT * FROM dataset_table_versions WHERE tenant_id = $1 AND dataset_file_id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(v.file_id)
        .fetch_optional(&mut *tx)
        .await?
        {
            tx.commit().await?;
            return Ok(existing);
        }
        let added = serde_json::to_value(v.added_columns).unwrap_or_default();
        let row = sqlx::query_as::<_, DatasetTableVersion>(
            "INSERT INTO dataset_table_versions (id, tenant_id, table_id, dataset_file_id, version, snapshot_id,
                                                 rows_added, total_rows, column_count, added_columns, job_id)
             VALUES ($1, $2, $3, $4,
                     (SELECT coalesce(max(version), 0) + 1 FROM dataset_table_versions WHERE tenant_id = $2 AND table_id = $3),
                     $5, $6, $7, $8, $9, $10)
             RETURNING *",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(v.table_id)
        .bind(v.file_id)
        .bind(v.snapshot_id)
        .bind(v.rows_added)
        .bind(v.total_rows)
        .bind(v.cols)
        .bind(&added)
        .bind(v.job_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        sqlx::query(
            "UPDATE dataset_tables SET snapshot_id = $3, row_count = $4, column_count = $5, schema = $6,
                    column_names = $7, updated_at = now()
             WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(v.table_id)
        .bind(v.snapshot_id)
        .bind(v.total_rows)
        .bind(v.cols)
        .bind(v.schema)
        .bind(column_names(v.schema))
        .execute(&mut *tx)
        .await?;
        let ev = AuditEvent::success("dataset_table.append", "dataset_table", v.table_id).with_metadata(
            serde_json::json!({
                "dataset_file_id": v.file_id, "version": row.version, "snapshot_id": v.snapshot_id.to_string(),
                "rows_added": v.rows_added, "added_columns": added,
            }),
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

    /// TD-051 full refresh: `v` replaces the table's data. The new data is its
    /// own Iceberg table; earlier versions are pinned to the table they live in
    /// and the dataset's current pointer moves, so its id, alias and pinned
    /// analyses stay valid.
    pub async fn replace_table_version(
        &self,
        scope: &TenantScope,
        v: &NewTableReplacement<'_>,
    ) -> DbResult<DatasetTableVersion> {
        let mut tx = self.tenant_tx(scope).await?;
        let current: Option<(String, String)> = sqlx::query_as(
            "SELECT t.catalog_namespace, t.table_name FROM dataset_tables t
               JOIN dataset_files f ON f.tenant_id = t.tenant_id AND f.target_table_id = t.id
             WHERE t.tenant_id = $1 AND t.id = $2 AND f.id = $3 AND f.status = 'ready' AND f.project_id = t.project_id
               AND f.target_mode = 'replace'
             FOR UPDATE OF t",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(v.table_id)
        .bind(v.file_id)
        .fetch_optional(&mut *tx)
        .await?;
        let (old_ns, old_name) = current.ok_or(DbError::NotFound)?;
        if let Some(existing) = sqlx::query_as::<_, DatasetTableVersion>(
            "SELECT * FROM dataset_table_versions WHERE tenant_id = $1 AND dataset_file_id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(v.file_id)
        .fetch_optional(&mut *tx)
        .await?
        {
            tx.commit().await?;
            return Ok(existing);
        }
        // Earlier versions keep pointing at the Iceberg table that holds them.
        sqlx::query(
            "UPDATE dataset_table_versions SET catalog_namespace = $3, table_name = $4
              WHERE tenant_id = $1 AND table_id = $2 AND table_name IS NULL",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(v.table_id)
        .bind(&old_ns)
        .bind(&old_name)
        .execute(&mut *tx)
        .await?;
        let row = sqlx::query_as::<_, DatasetTableVersion>(
            "INSERT INTO dataset_table_versions (id, tenant_id, table_id, dataset_file_id, version, snapshot_id,
                                                 rows_added, total_rows, column_count, added_columns, job_id,
                                                 catalog_namespace, table_name)
             VALUES ($1, $2, $3, $4,
                     (SELECT coalesce(max(version), 0) + 1 FROM dataset_table_versions WHERE tenant_id = $2 AND table_id = $3),
                     $5, $6, $6, $7, '[]', $8, $9, $10)
             RETURNING *",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(v.table_id)
        .bind(v.file_id)
        .bind(v.snapshot_id)
        .bind(v.rows)
        .bind(v.cols)
        .bind(v.job_id)
        .bind(v.namespace)
        .bind(v.table_name)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        sqlx::query(
            "UPDATE dataset_tables SET catalog_namespace = $3, table_name = $4, location = $5, snapshot_id = $6,
                    row_count = $7, column_count = $8, schema = $9, column_names = $10, updated_at = now()
             WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(v.table_id)
        .bind(v.namespace)
        .bind(v.table_name)
        .bind(v.location)
        .bind(v.snapshot_id)
        .bind(v.rows)
        .bind(v.cols)
        .bind(v.schema)
        .bind(column_names(v.schema))
        .execute(&mut *tx)
        .await?;
        let ev = AuditEvent::success("dataset_table.replace", "dataset_table", v.table_id)
            .with_metadata(serde_json::json!({
                "dataset_file_id": v.file_id, "version": row.version,
                "snapshot_id": v.snapshot_id.to_string(), "rows": v.rows,
            }));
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

    /// Every Iceberg table a project's datasets use or have used (for erasure).
    pub async fn list_project_iceberg_tables(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Vec<String>> {
        let mut tx = self.tenant_tx(scope).await?;
        let names: Vec<String> = sqlx::query_scalar(
            "SELECT table_name FROM dataset_tables WHERE tenant_id = $1 AND project_id = $2
             UNION
             SELECT v.table_name FROM dataset_table_versions v
               JOIN dataset_tables t ON t.tenant_id = v.tenant_id AND t.id = v.table_id
              WHERE v.tenant_id = $1 AND t.project_id = $2 AND v.table_name IS NOT NULL
             ORDER BY 1",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(names)
    }

    /// Versions of a table, newest first.
    pub async fn list_table_versions(
        &self,
        scope: &TenantScope,
        table_id: Uuid,
    ) -> DbResult<Vec<DatasetTableVersion>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, DatasetTableVersion>(
            "SELECT * FROM dataset_table_versions WHERE tenant_id = $1 AND table_id = $2 ORDER BY version DESC LIMIT 1000",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(table_id)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    /// Versions of every table in a project (for snapshot pinning).
    pub async fn list_project_table_versions(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Vec<DatasetTableVersion>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, DatasetTableVersion>(
            "SELECT v.* FROM dataset_table_versions v JOIN dataset_tables t ON t.tenant_id = v.tenant_id AND t.id = v.table_id
             WHERE v.tenant_id = $1 AND t.project_id = $2 ORDER BY v.table_id, v.version",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }
}

/// Column names of an Iceberg schema JSON, space-separated (search text).
fn column_names(schema: &serde_json::Value) -> String {
    schema["fields"]
        .as_array()
        .map(|f| {
            f.iter()
                .filter_map(|c| c["name"].as_str())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

/// Editable metadata of a table (US-5.6). `None` keeps the current value.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TableMetadataUpdate {
    pub title: Option<String>,
    pub description: Option<String>,
    pub tags: Option<Vec<String>>,
    /// New SQL name: lowercase letters, digits and `_`, starting with a letter or `_`.
    pub alias: Option<String>,
}

/// One search hit.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DatasetSearchHit {
    pub table_id: Uuid,
    pub project_id: Uuid,
    pub project_title: String,
    pub dataset_file_id: Uuid,
    pub alias: String,
    pub title: String,
    pub description: String,
    pub tags: Vec<String>,
    pub row_count: i64,
    pub column_count: i32,
    /// Columns whose names match the query.
    pub matched_columns: Vec<String>,
    pub rank: f32,
    /// How close in meaning (cosine, 0–1) when the search used embeddings
    /// (TD-068); null for a match by words only.
    #[sqlx(default)]
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub similarity: Option<f32>,
}

/// `"Student visits 20"` → `student:* & visits:* & 20:*` (letters/digits only).
pub fn search_query(q: &str) -> Option<String> {
    let terms: Vec<String> = q
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .take(8)
        .map(|t| format!("{}:*", t.to_lowercase()))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" & "))
}

impl Db {
    /// Classify a table (US-10.1): label, sensitive columns and a review note.
    /// Audited `dataset.classify` with the previous and new label.
    pub async fn classify_table(
        &self,
        scope: &TenantScope,
        id: Uuid,
        label: &str,
        sensitive_columns: &[String],
        note: &str,
    ) -> DbResult<DatasetTable> {
        if !SENSITIVITY_LABELS.contains(&label) {
            return Err(DbError::Invalid(format!(
                "label must be one of {}",
                SENSITIVITY_LABELS.join(", ")
            )));
        }
        if note.chars().count() > 2000 {
            return Err(DbError::Invalid(
                "the note is longer than 2000 characters".into(),
            ));
        }
        let current = self.get_dataset_table(scope, id).await?;
        let known = current.columns();
        let mut cols: Vec<String> = sensitive_columns.to_vec();
        cols.sort();
        cols.dedup();
        if let Some(c) = cols.iter().find(|c| !known.contains(c)) {
            return Err(DbError::Invalid(format!(
                "{c} is not a column of this table"
            )));
        }
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query(
            "UPDATE dataset_tables SET sensitivity = $3, sensitive_columns = $4, classification_note = $5,
                    classified_by = $6, classified_at = now(), updated_at = now()
             WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(label)
        .bind(&cols)
        .bind(note)
        .bind(scope.actor.as_uuid())
        .execute(&mut *tx)
        .await?;
        let ev = AuditEvent::success("dataset.classify", "dataset_table", id).with_metadata(
            serde_json::json!({
                "from": current.sensitivity, "to": label, "sensitive_columns": cols.len(),
            }),
        );
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.get_dataset_table(scope, id).await
    }

    /// The most protected label among a project's tables with these SQL names.
    pub async fn strictest_label(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        aliases: &[String],
    ) -> DbResult<Option<(String, String)>> {
        let tables = self.list_dataset_tables(scope, project).await?;
        Ok(tables
            .into_iter()
            .filter(|t| aliases.contains(&t.alias))
            .max_by_key(|t| SENSITIVITY_LABELS.iter().position(|l| *l == t.sensitivity))
            .map(|t| (t.alias, t.sensitivity)))
    }

    /// Update a table's metadata (title, description, tags, SQL name).
    pub async fn update_table_metadata(
        &self,
        scope: &TenantScope,
        id: Uuid,
        u: &TableMetadataUpdate,
    ) -> DbResult<DatasetTable> {
        if let Some(t) = &u.title
            && (t.trim().is_empty() || t.chars().count() > 300)
        {
            return Err(DbError::Invalid("title must be 1-300 characters".into()));
        }
        if let Some(d) = &u.description
            && d.chars().count() > 4000
        {
            return Err(DbError::Invalid(
                "description is longer than 4000 characters".into(),
            ));
        }
        let tags = u.tags.as_ref().map(|tags| {
            let mut v: Vec<String> = tags
                .iter()
                .map(|t| t.trim().to_lowercase())
                .filter(|t| !t.is_empty())
                .collect();
            v.sort();
            v.dedup();
            v
        });
        if let Some(t) = &tags
            && (t.len() > 20 || t.iter().any(|x| x.chars().count() > 50))
        {
            return Err(DbError::Invalid(
                "at most 20 tags of up to 50 characters".into(),
            ));
        }
        if let Some(a) = &u.alias {
            let ok = a.len() <= 63
                && a.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
                && a.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
                && !RESERVED.contains(&a.as_str());
            if !ok {
                return Err(DbError::Invalid(
                    "SQL name: lowercase letters, digits and _, starting with a letter, not a SQL keyword".into(),
                ));
            }
        }
        let mut tx = self.tenant_tx(scope).await?;
        let t = sqlx::query_as::<_, DatasetTable>(
            "UPDATE dataset_tables SET title = coalesce($3, title), description = coalesce($4, description),
                    tags = coalesce($5, tags), alias = coalesce($6, alias), updated_at = now()
             WHERE tenant_id = $1 AND id = $2 RETURNING *",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(u.title.as_ref().map(|t| t.trim().to_string()))
        .bind(&u.description)
        .bind(&tags)
        .bind(&u.alias)
        .fetch_optional(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?
        .ok_or(DbError::NotFound)?;
        let ev = AuditEvent::success("dataset_table.update_metadata", "dataset_table", id).with_metadata(
            serde_json::json!({ "title": u.title.is_some(), "description": u.description.is_some(), "tags": tags, "alias": u.alias }),
        );
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(t)
    }

    /// Full-text search over the tenant's tables (US-5.6), best first.
    pub async fn search_datasets(
        &self,
        scope: &TenantScope,
        q: &str,
        project: Option<ProjectId>,
        limit: i64,
    ) -> DbResult<Vec<DatasetSearchHit>> {
        let Some(tsq) = search_query(q) else {
            return Ok(Vec::new());
        };
        let words: Vec<String> = q
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(|t| t.to_lowercase())
            .collect();
        let mut tx = self.tenant_tx(scope).await?;
        let hits = sqlx::query_as::<_, DatasetSearchHit>(
            "SELECT t.id AS table_id, t.project_id, p.title AS project_title, t.dataset_file_id, t.alias, t.title,
                    t.description, t.tags, t.row_count, t.column_count,
                    coalesce((SELECT array_agg(c) FROM unnest(string_to_array(t.column_names, ' ')) c
                              WHERE EXISTS (SELECT 1 FROM unnest($4::text[]) w WHERE lower(c) LIKE '%' || w || '%')), '{}') AS matched_columns,
                    ts_rank(t.search, to_tsquery('simple', $2))::real AS rank
             FROM dataset_tables t JOIN projects p ON p.tenant_id = t.tenant_id AND p.id = t.project_id
             WHERE t.tenant_id = $1 AND t.search @@ to_tsquery('simple', $2) AND ($3::uuid IS NULL OR t.project_id = $3)
             ORDER BY rank DESC, t.updated_at DESC LIMIT $5",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(&tsq)
        .bind(project.map(|p| p.as_uuid()))
        .bind(&words)
        .bind(limit.clamp(1, 100))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(hits)
    }
}

/// SQL words a bare table name must not be (users would need quotes).
const RESERVED: &[&str] = &[
    "all",
    "and",
    "as",
    "by",
    "case",
    "cast",
    "create",
    "cross",
    "delete",
    "desc",
    "distinct",
    "drop",
    "else",
    "end",
    "except",
    "exists",
    "false",
    "from",
    "full",
    "group",
    "having",
    "in",
    "inner",
    "insert",
    "intersect",
    "into",
    "is",
    "join",
    "left",
    "like",
    "limit",
    "not",
    "null",
    "offset",
    "on",
    "or",
    "order",
    "outer",
    "right",
    "select",
    "set",
    "table",
    "then",
    "true",
    "union",
    "update",
    "using",
    "values",
    "when",
    "where",
    "window",
    "with",
];

/// `Student Visits (2024).csv` → `student_visits_2024`.
pub fn alias_base(file_name: &str) -> String {
    let stem = match file_name.rsplit_once('.') {
        Some((s, ext)) if !s.is_empty() && ext.len() <= 8 => s,
        _ => file_name,
    };
    let mut out = String::new();
    for c in stem.chars().flat_map(char::to_lowercase) {
        let c = if c.is_ascii_alphanumeric() { c } else { '_' };
        if c == '_' && (out.is_empty() || out.ends_with('_')) {
            continue;
        }
        out.push(c);
    }
    let mut out = out.trim_end_matches('_').to_string();
    if out.is_empty() {
        out = "data".into();
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert_str(0, "t_");
    }
    out.truncate(48);
    let mut out = out.trim_end_matches('_').to_string();
    if RESERVED.contains(&out.as_str()) {
        out.push_str("_data");
    }
    out
}

fn free_alias(base: &str, taken: &[String]) -> String {
    if !taken.iter().any(|t| t == base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}_{n}"))
        .find(|c| !taken.iter().any(|t| t == c))
        .unwrap_or_else(|| base.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_queries_keep_only_words() {
        assert_eq!(
            search_query("Student visits 20").as_deref(),
            Some("student:* & visits:* & 20:*")
        );
        assert_eq!(
            search_query("'); DROP TABLE x; --"),
            Some("drop:* & table:* & x:*".into())
        );
        assert_eq!(search_query("&|!:*()"), None);
        assert_eq!(
            search_query("a b c d e f g h i j")
                .unwrap()
                .matches(":*")
                .count(),
            8
        );
    }

    #[test]
    fn aliases_are_valid_sql_names() {
        assert_eq!(
            alias_base("Student Visits (2024).csv"),
            "student_visits_2024"
        );
        assert_eq!(alias_base("2024-results.xlsx"), "t_2024_results");
        assert_eq!(alias_base("select.csv"), "select_data");
        assert_eq!(alias_base("données.json"), "donn_es");
        assert_eq!(alias_base("....csv"), "data");
        assert_eq!(alias_base("noext"), "noext");
        assert!(alias_base(&"x".repeat(300)).len() <= 48);
        let re = |a: &str| {
            a.chars()
                .next()
                .is_some_and(|c| c.is_ascii_lowercase() || c == '_')
                && a.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        };
        for n in ["A.csv", "__x__.csv", "数据.csv", "a b c.tsv", "9.csv"] {
            assert!(re(&alias_base(n)), "{n} -> {}", alias_base(n));
        }
        assert_eq!(free_alias("v", &["v".into(), "v_2".into()]), "v_3");
        assert_eq!(free_alias("v", &["v_2".into()]), "v");
    }
}
