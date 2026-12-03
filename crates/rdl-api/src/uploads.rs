//! Resumable uploads (US-4.1, 4.2, 4.5, 4.7).
//!
//! 1. `POST /v1/tenants/{t}/projects/{p}/uploads` opens a session.
//! 2. `PUT  /v1/tenants/{t}/uploads/{u}/parts/{n}` stores part *n* (≤ 16 MiB).
//!    Each part is checksummed; a failed part is simply sent again.
//! 3. `POST /v1/tenants/{t}/uploads/{u}/complete` streams the parts, in
//!    order, into one immutable quarantine object (SHA-256 computed on the
//!    way), records the dataset file and enqueues its ingestion job.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use bytes::Bytes;
use futures::StreamExt;
use rdl_core::{Action, ProjectId, TenantScope};
use rdl_db::{DatasetFile, DatasetProfile, Job, UploadPart, UploadSession};
use rdl_storage::{ObjectKey, StorageError, Zone, sanitize_file_name};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;
use uuid::Uuid;

/// Largest accepted part. Clients should send 8 MiB parts.
pub const MAX_PART_BYTES: usize = 16 * 1024 * 1024;
pub const RECOMMENDED_PART_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_PARTS: i32 = 10_000;
pub const INGEST_JOB_KIND: &str = "ingest.file";

/// Routes with a large body limit (parts) and the rest of the upload API.
pub fn part_router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/uploads/{upload_id}/parts/{part_number}",
            put(put_part),
        )
        // axum's own 2 MB extractor default would silently cap parts; the
        // tower-http RequestBodyLimitLayer in `app()` enforces MAX_PART_BYTES.
        .layer(axum::extract::DefaultBodyLimit::disable())
}

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/uploads",
            post(create_upload),
        )
        .route(
            "/v1/tenants/{tenant_id}/uploads/{upload_id}/complete",
            post(complete_upload),
        )
        .route(
            "/v1/tenants/{tenant_id}/uploads/{upload_id}",
            delete(abort_upload),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/files",
            get(list_files),
        )
        .route("/v1/tenants/{tenant_id}/files/{file_id}", get(get_file))
        .route(
            "/v1/tenants/{tenant_id}/files/{file_id}/profile",
            get(get_profile),
        )
        .route(
            "/v1/tenants/{tenant_id}/files/{file_id}/download",
            get(download_file),
        )
        .route(
            "/v1/tenants/{tenant_id}/files/{file_id}/table",
            get(get_file_table),
        )
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/tables",
            get(list_tables),
        )
        .route(
            "/v1/tenants/{tenant_id}/tables/{table_id}/versions",
            get(list_table_versions),
        )
        .route(
            "/v1/tenants/{tenant_id}/tables/{table_id}",
            axum::routing::patch(update_table),
        )
        .route(
            "/v1/tenants/{tenant_id}/tables/{table_id}/classification",
            get(get_classification).put(set_classification),
        )
        .route(
            "/v1/tenants/{tenant_id}/datasets/search",
            get(search_datasets),
        )
}

fn staging_key(scope: &TenantScope, s: &UploadSession, n: i32) -> ApiResult<ObjectKey> {
    ObjectKey::new(
        scope,
        ProjectId(s.project_id),
        Zone::Staging,
        &format!("uploads/{}/part-{n:05}", s.id),
    )
    .map_err(|e| ApiError::Internal(e.into()))
}

fn quarantine_key(scope: &TenantScope, s: &UploadSession) -> ApiResult<ObjectKey> {
    ObjectKey::new(
        scope,
        ProjectId(s.project_id),
        Zone::Quarantine,
        &format!("uploads/{}/{}", s.id, s.file_name),
    )
    .map_err(|e| ApiError::Internal(e.into()))
}

fn storage_err(e: StorageError) -> ApiError {
    match e {
        StorageError::NotFound => ApiError::NotFound,
        StorageError::AlreadyExists => ApiError::Conflict("already exists".into()),
        StorageError::TooLarge { limit } => {
            ApiError::Invalid(format!("file larger than {limit} bytes"))
        }
        other => ApiError::Internal(other.into()),
    }
}

/// The session must be open, unexpired, in this tenant and owned by the caller.
async fn own_open_session(s: &AppState, scope: &TenantScope, id: Uuid) -> ApiResult<UploadSession> {
    let session = s.db.open_upload_session(scope, id).await?;
    if session.actor_id != scope.actor.as_uuid() {
        return Err(ApiError::NotFound);
    }
    Ok(session)
}

#[derive(Deserialize, ToSchema)]
pub struct CreateUpload {
    /// Original file name as chosen by the user (sanitised for storage).
    pub file_name: String,
    /// Exact size in bytes; the assembled upload must match it.
    pub size: i64,
    /// Append the file to this table of the project as a new version
    /// (US-6.7) instead of creating a table of its own.
    #[serde(default)]
    pub append_to_table_id: Option<Uuid>,
}

#[derive(Serialize, ToSchema)]
pub struct UploadSessionResponse {
    pub session: UploadSession,
    pub recommended_part_size: usize,
    pub max_part_size: usize,
    pub max_parts: i32,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/uploads", tag = "uploads",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = CreateUpload,
    responses((status = 201, body = UploadSessionResponse), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn create_upload(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<CreateUpload>,
) -> ApiResult<(StatusCode, Json<UploadSessionResponse>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let max = s.settings.storage.max_upload_bytes;
    if b.size <= 0 || b.size as u64 > max {
        return Err(ApiError::Invalid(format!(
            "size must be between 1 and {max} bytes"
        )));
    }
    if (b.size as u64).div_ceil(MAX_PART_BYTES as u64) > MAX_PARTS as u64 {
        return Err(ApiError::Invalid("file needs too many parts".into()));
    }
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    let session =
        s.db.create_upload_session_for(
            &scope,
            project,
            &b.file_name,
            &sanitize_file_name(&b.file_name),
            b.size,
            24,
            b.append_to_table_id,
        )
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(UploadSessionResponse {
            session,
            recommended_part_size: RECOMMENDED_PART_BYTES,
            max_part_size: MAX_PART_BYTES,
            max_parts: MAX_PARTS,
        }),
    ))
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/uploads/{upload_id}/parts/{part_number}", tag = "uploads",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("upload_id" = Uuid, Path, description = "Upload session id"), ("part_number" = i32, Path, description = "1-based part number")),
    request_body(content = Vec<u8>, content_type = "application/octet-stream"),
    responses((status = 200, body = UploadPart), (status = 404, body = crate::error::ErrorBody), (status = 413, description = "Part too large"), (status = 422, body = crate::error::ErrorBody)))]
pub async fn put_part(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, upload_id, part_number)): Path<(Uuid, Uuid, i32)>,
    body: Bytes,
) -> ApiResult<Json<UploadPart>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let session = own_open_session(&s, &scope, upload_id).await?;
    if !(1..=MAX_PARTS).contains(&part_number) {
        return Err(ApiError::Invalid("part number".into()));
    }
    if body.is_empty() {
        return Err(ApiError::Invalid("empty part".into()));
    }
    let sha = hex::encode(Sha256::digest(&body));
    let size = body.len() as i64;
    s.storage
        .put(&staging_key(&scope, &session, part_number)?, body)
        .await
        .map_err(storage_err)?;
    Ok(Json(
        s.db.record_upload_part(&scope, upload_id, part_number, size, &sha)
            .await?,
    ))
}

#[derive(Serialize, ToSchema)]
pub struct CompletedUpload {
    pub file: DatasetFile,
    pub job: Job,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/uploads/{upload_id}/complete", tag = "uploads",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("upload_id" = Uuid, Path, description = "Upload session id")),
    responses((status = 202, description = "Stored in quarantine; ingestion queued", body = CompletedUpload), (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn complete_upload(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, upload_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<(StatusCode, Json<CompletedUpload>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let session = own_open_session(&s, &scope, upload_id).await?;
    let parts = s.db.list_upload_parts(&scope, upload_id).await?;
    if parts.is_empty() {
        return Err(ApiError::Invalid("no parts uploaded".into()));
    }
    if let Some((i, _)) = parts
        .iter()
        .enumerate()
        .find(|(i, p)| p.part_number != *i as i32 + 1)
    {
        return Err(ApiError::Invalid(format!("part {} is missing", i + 1)));
    }
    let total: i64 = parts.iter().map(|p| p.size).sum();
    if total != session.declared_size {
        return Err(ApiError::Invalid(format!(
            "uploaded {total} bytes but {} were declared",
            session.declared_size
        )));
    }

    // Stream parts in order into the immutable quarantine object.
    let storage = s.storage.clone();
    let keys: Vec<ObjectKey> = parts
        .iter()
        .map(|p| staging_key(&scope, &session, p.part_number))
        .collect::<ApiResult<_>>()?;
    let st = storage.clone();
    let chunks = futures::stream::iter(keys.clone())
        .then(move |k| {
            let st = st.clone();
            async move { st.get_stream(&k).await }
        })
        .map(|r| match r {
            Ok(inner) => inner.boxed(),
            Err(e) => futures::stream::once(async move { Err(e) }).boxed(),
        })
        .flatten();
    let qkey = quarantine_key(&scope, &session)?;
    let stored = storage
        .put_stream(&qkey, Box::pin(chunks), session.declared_size as u64)
        .await
        .map_err(storage_err)?;

    let (file, job) =
        s.db.complete_upload(
            &scope,
            &session,
            qkey.as_str(),
            stored.size as i64,
            &stored.sha256,
            INGEST_JOB_KIND,
        )
        .await?;
    for k in keys {
        if let Err(e) = storage.delete(&k).await {
            tracing::warn!(error = %e, "failed to delete upload part; it will be cleaned up later");
        }
    }
    Ok((StatusCode::ACCEPTED, Json(CompletedUpload { file, job })))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/uploads/{upload_id}", tag = "uploads",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("upload_id" = Uuid, Path, description = "Upload session id")),
    responses((status = 204, description = "Aborted"), (status = 404, body = crate::error::ErrorBody)))]
pub async fn abort_upload(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, upload_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let session = own_open_session(&s, &scope, upload_id).await?;
    let parts = s.db.list_upload_parts(&scope, upload_id).await?;
    s.db.abort_upload(&scope, upload_id).await?;
    for p in parts {
        let _ = s
            .storage
            .delete(&staging_key(&scope, &session, p.part_number)?)
            .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/files", tag = "uploads",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, body = [DatasetFile]), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_files(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<DatasetFile>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    s.db.get_project(&scope, ProjectId(project_id)).await?;
    Ok(Json(
        s.db.list_dataset_files(&scope, ProjectId(project_id))
            .await?,
    ))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/files/{file_id}", tag = "uploads",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("file_id" = Uuid, Path, description = "Dataset file id")),
    responses((status = 200, body = DatasetFile), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_file(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, file_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<DatasetFile>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    Ok(Json(s.db.get_dataset_file(&scope, file_id).await?))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/files/{file_id}/profile", tag = "uploads",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("file_id" = Uuid, Path, description = "Dataset file id")),
    responses((status = 200, description = "Latest profile version", body = DatasetProfile), (status = 404, description = "No such file, or not profiled yet", body = crate::error::ErrorBody)))]
pub async fn get_profile(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, file_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<DatasetProfile>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    let profile = s.db.latest_profile(&scope, file_id).await?;
    // A profile holds example values from the data: a data access (US-10.2).
    s.db.record_audit(
        &scope,
        rdl_db::AuditEvent::success("dataset_file.profile_read", "dataset_file", file_id),
    )
    .await?;
    Ok(Json(profile))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/files/{file_id}/table", tag = "tables",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("file_id" = Uuid, Path, description = "Dataset file id")),
    responses((status = 200, description = "The file's silver Iceberg table", body = rdl_db::DatasetTable), (status = 404, description = "No such file, or no table yet", body = crate::error::ErrorBody)))]
pub async fn get_file_table(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, file_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<rdl_db::DatasetTable>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    Ok(Json(s.db.file_table(&scope, file_id).await?))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/tables", tag = "tables",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, body = [rdl_db::DatasetTable]), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_tables(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<rdl_db::DatasetTable>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    s.db.get_project(&scope, ProjectId(project_id)).await?;
    Ok(Json(
        s.db.list_dataset_tables(&scope, ProjectId(project_id))
            .await?,
    ))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/tables/{table_id}/versions", tag = "tables",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("table_id" = Uuid, Path, description = "Dataset table id")),
    responses((status = 200, description = "Versions (Iceberg snapshots), newest first", body = [rdl_db::DatasetTableVersion]), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_table_versions(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, table_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<rdl_db::DatasetTableVersion>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    s.db.get_dataset_table(&scope, table_id).await?;
    Ok(Json(s.db.list_table_versions(&scope, table_id).await?))
}

#[utoipa::path(patch, path = "/v1/tenants/{tenant_id}/tables/{table_id}", tag = "tables",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("table_id" = Uuid, Path, description = "Dataset table id")),
    request_body = rdl_db::TableMetadataUpdate,
    responses((status = 200, body = rdl_db::DatasetTable), (status = 403, body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, description = "SQL name already used in the project", body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn update_table(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, table_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<rdl_db::TableMetadataUpdate>,
) -> ApiResult<Json<rdl_db::DatasetTable>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    Ok(Json(
        s.db.update_table_metadata(&scope, table_id, &b).await?,
    ))
}

#[derive(Debug, Deserialize, utoipa::IntoParams)]
pub struct SearchParams {
    /// Words to find in titles, SQL names, descriptions, tags and column names (prefix match);
    /// with an embedding model, also tables close in meaning (TD-068).
    pub q: String,
    /// Only this project.
    pub project_id: Option<Uuid>,
    /// At most this many (default 20, max 100).
    pub limit: Option<i64>,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/datasets/search", tag = "tables",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), SearchParams),
    responses((status = 200, description = "Best matches first", body = [rdl_db::DatasetSearchHit]), (status = 404, body = crate::error::ErrorBody)))]
pub async fn search_datasets(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    axum::extract::Query(p): axum::extract::Query<SearchParams>,
) -> ApiResult<Json<Vec<rdl_db::DatasetSearchHit>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    if p.q.chars().count() > 200 {
        return Err(ApiError::Invalid(
            "the search is longer than 200 characters".into(),
        ));
    }
    Ok(Json(
        crate::meaning::search(
            &s,
            &scope,
            &p.q,
            p.project_id.map(ProjectId),
            p.limit.unwrap_or(20),
        )
        .await?,
    ))
}

#[derive(Debug, serde::Serialize, utoipa::ToSchema)]
pub struct ClassificationView {
    pub table: rdl_db::DatasetTable,
    /// A label suggested from column names; a steward decides.
    pub suggested_sensitivity: String,
    /// Columns whose names suggest personal data.
    pub suggested_sensitive_columns: Vec<String>,
    /// Every column of the table.
    pub columns: Vec<String>,
    /// The caller may change the classification (tenant admins and data stewards).
    pub can_classify: bool,
}

async fn classification_view(
    s: &AppState,
    scope: &rdl_core::TenantScope,
    id: Uuid,
) -> ApiResult<ClassificationView> {
    let table = s.db.get_dataset_table(scope, id).await?;
    let columns = table.columns();
    let (suggested_sensitivity, suggested_sensitive_columns) =
        rdl_db::suggest_sensitivity(&columns);
    Ok(ClassificationView {
        can_classify: rdl_core::authorize(scope.role, Action::DatasetClassify).is_ok(),
        table,
        suggested_sensitivity,
        suggested_sensitive_columns,
        columns,
    })
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/tables/{table_id}/classification", tag = "tables",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("table_id" = Uuid, Path, description = "Table id")),
    responses((status = 200, body = ClassificationView), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_classification(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, table_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<ClassificationView>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    Ok(Json(classification_view(&s, &scope, table_id).await?))
}

#[derive(Debug, Deserialize, utoipa::ToSchema)]
pub struct SetClassification {
    /// `public`, `internal`, `confidential`, `sensitive` or `restricted`.
    pub sensitivity: String,
    /// Columns to keep out of AI context and AI-proposed SQL.
    #[serde(default)]
    pub sensitive_columns: Vec<String>,
    /// Why this label (kept with the review).
    #[serde(default)]
    pub note: String,
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/tables/{table_id}/classification", tag = "tables",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("table_id" = Uuid, Path, description = "Table id")),
    request_body = SetClassification,
    responses((status = 200, description = "Classified (audited as `dataset.classify`)", body = ClassificationView),
              (status = 403, description = "Only data stewards and workspace admins classify data", body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn set_classification(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, table_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<SetClassification>,
) -> ApiResult<Json<ClassificationView>> {
    let scope = scope_for(&s, &u, tenant_id, Action::DatasetClassify).await?;
    s.db.classify_table(
        &scope,
        table_id,
        &b.sensitivity,
        &b.sensitive_columns,
        b.note.trim(),
    )
    .await?;
    Ok(Json(classification_view(&s, &scope, table_id).await?))
}

/// Refuse a download, and audit the refusal.
async fn refuse(
    s: &AppState,
    scope: &TenantScope,
    file_id: Uuid,
    reason: &'static str,
    code: &'static str,
    message: String,
) -> ApiResult<axum::response::Response> {
    s.db.record_audit(
        scope,
        rdl_db::AuditEvent::failure("dataset_file.download", "dataset_file", file_id)
            .with_metadata(serde_json::json!({ "reason": reason })),
    )
    .await?;
    Err(ApiError::Status(StatusCode::FORBIDDEN, code, message))
}

/// The content type a stored original is served with.
fn content_type(format: Option<&str>) -> &'static str {
    match format {
        Some("pdf") => "application/pdf",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("png") => "image/png",
        Some("jpeg") => "image/jpeg",
        Some("markdown") => "text/markdown; charset=utf-8",
        Some("csv") => "text/csv; charset=utf-8",
        Some("json" | "ndjson") => "application/json",
        _ => "application/octet-stream",
    }
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/files/{file_id}/download", tag = "uploads",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("file_id" = Uuid, Path, description = "Dataset file id")),
    responses((status = 200, description = "The file as uploaded (a document or a dataset original)"),
              (status = 403, description = "Downloads are off for this workspace, or the file's table is labelled sensitive or restricted", body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody), (status = 409, description = "Not ready", body = crate::error::ErrorBody)))]
pub async fn download_file(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, file_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<axum::response::Response> {
    use axum::response::IntoResponse;
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    let f = s.db.get_dataset_file(&scope, file_id).await?;
    let raw_key = match (f.status.as_str(), f.raw_key.as_deref()) {
        ("ready", Some(k)) => k.to_string(),
        _ => return Err(ApiError::Conflict("The file is not ready.".into())),
    };
    if !s.db.tenant_quotas(&scope).await?.allow_export {
        return refuse(
            &s,
            &scope,
            file_id,
            "export_disabled",
            "export_disabled",
            "Downloading files is turned off for this workspace.".into(),
        )
        .await;
    }
    // A dataset's original carries its table's data: the table's label applies.
    let project = ProjectId(f.project_id);
    if f.kind == "dataset" {
        let tables = s.db.list_dataset_tables(&scope, project).await?;
        if let Some(t) = tables
            .iter()
            .find(|t| t.dataset_file_id == f.id || f.target_table_id == Some(t.id))
            .filter(|t| rdl_db::export_blocked(&t.sensitivity))
        {
            let message = format!(
                "{} is labelled {}; its original file cannot be downloaded. You can still view and analyse it here.",
                t.alias, t.sensitivity
            );
            return refuse(
                &s,
                &scope,
                file_id,
                "sensitivity",
                "export_blocked",
                message,
            )
            .await;
        }
    }
    let key = ObjectKey::new(
        &scope,
        project,
        Zone::Raw,
        &format!("files/{}/{}", f.id, f.file_name),
    )
    .map_err(|e| ApiError::Internal(e.into()))?;
    if key.as_str() != raw_key {
        return Err(ApiError::Conflict(
            "The file is not where it was recorded.".into(),
        ));
    }
    let stream = s
        .storage
        .get_stream(&key)
        .await
        .map_err(|e| ApiError::Internal(e.into()))?;
    s.db.record_audit(
        &scope,
        rdl_db::AuditEvent::success("dataset_file.download", "dataset_file", file_id)
            .with_metadata(serde_json::json!({ "kind": f.kind, "format": f.format })),
    )
    .await?;
    Ok((
        [
            (
                axum::http::header::CONTENT_TYPE,
                content_type(f.format.as_deref()).to_string(),
            ),
            (
                axum::http::header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{}\"", f.file_name.replace('"', "")),
            ),
            (
                axum::http::header::X_CONTENT_TYPE_OPTIONS,
                "nosniff".to_string(),
            ),
        ],
        axum::body::Body::from_stream(stream),
    )
        .into_response())
}
