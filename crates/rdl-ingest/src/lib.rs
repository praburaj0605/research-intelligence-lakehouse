//! `ingest.file` job (US-4.2, 4.3, 4.6, 4.7).
//!
//! quarantine object ──spool + verify SHA-256──▶ local temp file
//!   ──detect format (magic bytes ⨯ extension)──▶ reject? (job succeeds, file `rejected`)
//!   ──Arrow parse ▶ standardized Parquet──▶ bronze/files/{id}/data.parquet
//!   ──promote original──▶ raw/files/{id}/{name} (immutable) + manifest.json
//!   ──▶ dataset_file `ready` with row/column counts and schema
//!
//! Re-running after a partial failure is safe: bronze is overwritten, raw
//! objects that already exist are verified instead of rewritten.

pub mod connectors;
pub mod convert;
pub mod detect;
pub mod maintenance;
pub mod profile;
pub mod scan;
pub mod semantic;

use bytes::Bytes;
use futures::{Stream, StreamExt};
use rdl_core::ProjectId;
use rdl_db::{DatasetFile, IngestResult};
use rdl_jobs::{JobContext, JobError, Worker};
use rdl_storage::{ObjectKey, Storage, StorageError, Zone};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

pub const KIND: &str = "ingest.file";
pub const PROFILE_KIND: &str = "profile.file";
/// Job kind of the silver-table writer (`rdl-lake`); queued only when the
/// lake is enabled.
pub const TABLE_KIND: &str = "lake.table";
const READ_CHUNK: usize = 8 * 1024 * 1024;

/// Ingestion options.
#[derive(Debug, Clone, Copy, Default)]
pub struct IngestOptions {
    /// Queue a `lake.table` job for every ready file (US-6.2).
    pub tables: bool,
}

pub fn register(worker: &mut Worker, storage: Storage, scanner: Arc<dyn scan::Scanner>) {
    register_with(worker, storage, scanner, IngestOptions::default());
}

pub fn register_with(
    worker: &mut Worker,
    storage: Storage,
    scanner: Arc<dyn scan::Scanner>,
    opts: IngestOptions,
) {
    let st = storage.clone();
    worker.register(KIND, move |ctx| {
        let (storage, scanner) = (st.clone(), scanner.clone());
        async move { ingest(ctx, storage, scanner, opts).await }
    });
    worker.register(PROFILE_KIND, move |ctx| {
        let storage = storage.clone();
        async move { profile_file(ctx, storage).await }
    });
}

/// Queue the follow-up jobs of a ready file. Deterministic keys: at most one
/// automatic job of each kind per file, however often ingestion is re-run.
async fn enqueue_followups(
    ctx: &JobContext,
    file: &DatasetFile,
    opts: IngestOptions,
) -> Result<(), JobError> {
    enqueue_profile(ctx, file).await?;
    if opts.tables {
        ctx.db
            .enqueue_job(
                &ctx.scope,
                rdl_db::NewJob {
                    kind: TABLE_KIND.into(),
                    idempotency_key: format!("table:{}", file.id),
                    project_id: Some(ProjectId(file.project_id)),
                    payload: serde_json::json!({ "dataset_file_id": file.id }),
                    max_attempts: 5,
                },
            )
            .await
            .map_err(retry("could not queue the table job"))?;
    }
    Ok(())
}

/// Enqueue profiling for a ready file. Deterministic key: at most one
/// automatic profile job per file, however often ingestion is re-run.
async fn enqueue_profile(ctx: &JobContext, file: &DatasetFile) -> Result<(), JobError> {
    ctx.db
        .enqueue_job(
            &ctx.scope,
            rdl_db::NewJob {
                kind: PROFILE_KIND.into(),
                idempotency_key: format!("profile:{}", file.id),
                project_id: Some(ProjectId(file.project_id)),
                payload: serde_json::json!({ "dataset_file_id": file.id }),
                max_attempts: 3,
            },
        )
        .await
        .map_err(retry("could not queue profiling"))?;
    Ok(())
}

/// `profile.file` job (US-5.1, 5.2): stream the bronze Parquet and store a
/// new profile version.
pub async fn profile_file(
    ctx: JobContext,
    storage: Storage,
) -> Result<serde_json::Value, JobError> {
    let file_id = ctx.job.payload["dataset_file_id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| JobError::permanent("job payload has no dataset_file_id"))?;
    let file = match ctx.db.get_dataset_file(&ctx.scope, file_id).await {
        Ok(f) => f,
        Err(rdl_db::DbError::NotFound) => {
            return Err(JobError::permanent("dataset file not found"));
        }
        Err(e) => return Err(retry("could not load the dataset file")(e)),
    };
    if file.status != "ready" {
        return Err(JobError::permanent(
            "only ingested (ready) files can be profiled",
        ));
    }
    let project = ProjectId(file.project_id);
    let bronze = key(
        &ctx,
        project,
        Zone::Bronze,
        &format!("files/{}/data.parquet", file.id),
    )?;
    let dir = tempfile::tempdir().map_err(retry("could not create a scratch directory"))?;
    let path = dir.path().join("data.parquet");
    let mut stream = storage
        .get_stream(&bronze)
        .await
        .map_err(retry("could not read the Parquet file"))?;
    let mut out = tokio::fs::File::create(&path)
        .await
        .map_err(retry("could not write the scratch file"))?;
    while let Some(chunk) = stream.next().await {
        out.write_all(&chunk.map_err(retry("could not read the Parquet file"))?)
            .await
            .map_err(retry("could not write the scratch file"))?;
    }
    out.flush()
        .await
        .map_err(retry("could not write the scratch file"))?;
    drop(out);
    ctx.set_progress(0.2);
    let p = tokio::task::spawn_blocking(move || -> Result<profile::Profile, String> {
        let f = std::fs::File::open(&path).map_err(|e| e.to_string())?;
        let reader = parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder::try_new(f)
            .and_then(|b| b.with_batch_size(8192).build())
            .map_err(|e| e.to_string())?;
        profile::profile(reader).map_err(|e| e.to_string())
    })
    .await
    .map_err(retry("the profiling task failed"))?
    .map_err(|e| {
        tracing::warn!(error = %e, "profiling failed");
        JobError::permanent("the Parquet file could not be profiled")
    })?;
    let columns = serde_json::to_value(&p.columns)
        .map_err(|_| JobError::permanent("profile serialisation failed"))?;
    let saved = ctx
        .db
        .save_profile(
            &ctx.scope,
            &rdl_db::NewProfile {
                file_id: file.id,
                rows: p.rows as i64,
                cols: p.columns.len() as i32,
                duplicate_rows: p.duplicate_rows as i64,
                columns: &columns,
                job_id: Some(ctx.job.id),
            },
        )
        .await
        .map_err(retry("could not save the profile"))?;
    Ok(
        serde_json::json!({ "dataset_file_id": file.id, "profile_version": saved.version, "rows": p.rows }),
    )
}

fn retry<E: std::fmt::Display>(what: &'static str) -> impl FnOnce(E) -> JobError {
    move |e| {
        tracing::warn!(error = %e, "{what}");
        JobError::retryable(what)
    }
}

fn key(
    ctx: &JobContext,
    project: ProjectId,
    zone: Zone,
    name: &str,
) -> Result<ObjectKey, JobError> {
    ObjectKey::new(&ctx.scope, project, zone, name)
        .map_err(|_| JobError::permanent("invalid storage key"))
}

/// Stream a local file in chunks (for multipart uploads).
fn file_stream(path: PathBuf) -> impl Stream<Item = Result<Bytes, std::io::Error>> + Unpin {
    Box::pin(futures::stream::unfold(
        None::<tokio::fs::File>,
        move |state| {
            let path = path.clone();
            async move {
                let mut f = match state {
                    Some(f) => f,
                    None => match tokio::fs::File::open(&path).await {
                        Ok(f) => f,
                        Err(e) => return Some((Err(e), None)),
                    },
                };
                let mut buf = Vec::with_capacity(READ_CHUNK);
                match (&mut f).take(READ_CHUNK as u64).read_to_end(&mut buf).await {
                    Ok(0) => None,
                    Ok(_) => Some((Ok(Bytes::from(buf)), Some(f))),
                    Err(e) => Some((Err(e), None)),
                }
            }
        },
    ))
}

async fn read_head_tail(path: &Path) -> std::io::Result<(Vec<u8>, Vec<u8>, u64)> {
    let mut f = tokio::fs::File::open(path).await?;
    let len = f.metadata().await?.len();
    let mut head = vec![0u8; 65536.min(len as usize)];
    f.read_exact(&mut head).await?;
    let mut tail = vec![0u8; 4.min(len as usize)];
    if len >= 4 {
        use tokio::io::AsyncSeekExt;
        f.seek(std::io::SeekFrom::End(-4)).await?;
        f.read_exact(&mut tail).await?;
    }
    Ok((head, tail, len))
}

async fn put_immutable_from_file(
    storage: &Storage,
    k: &ObjectKey,
    path: &Path,
    expect_size: u64,
) -> Result<(), JobError> {
    match storage
        .put_stream(k, file_stream(path.to_path_buf()), expect_size)
        .await
    {
        Ok(_) => Ok(()),
        // Written by an earlier attempt: verify instead of rewriting.
        Err(StorageError::AlreadyExists) => {
            let info = storage
                .head(k)
                .await
                .map_err(retry("could not verify the stored original"))?;
            if info.size == expect_size {
                Ok(())
            } else {
                Err(JobError::permanent("stored original does not match"))
            }
        }
        Err(e) => Err(retry("could not store the original file")(e)),
    }
}

async fn reject(
    ctx: &JobContext,
    file: &DatasetFile,
    reason: &str,
) -> Result<serde_json::Value, JobError> {
    ctx.db
        .mark_file_rejected(&ctx.scope, file.id, reason)
        .await
        .map_err(retry("could not record the rejection"))?;
    Ok(serde_json::json!({ "dataset_file_id": file.id, "status": "rejected", "reason": reason }))
}

pub async fn ingest(
    ctx: JobContext,
    storage: Storage,
    scanner: Arc<dyn scan::Scanner>,
    opts: IngestOptions,
) -> Result<serde_json::Value, JobError> {
    let file_id = ctx.job.payload["dataset_file_id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| JobError::permanent("job payload has no dataset_file_id"))?;
    let file = match ctx.db.get_dataset_file(&ctx.scope, file_id).await {
        Ok(f) => f,
        Err(rdl_db::DbError::NotFound) => {
            return Err(JobError::permanent("dataset file not found"));
        }
        Err(e) => return Err(retry("could not load the dataset file")(e)),
    };
    if matches!(file.status.as_str(), "ready" | "rejected") {
        if file.status == "ready" {
            // A re-run after a crash between "ready" and queueing follow-ups.
            enqueue_followups(&ctx, &file, opts).await?;
        }
        return Ok(serde_json::json!({ "dataset_file_id": file.id, "status": file.status }));
    }
    ctx.db
        .mark_file_processing(&ctx.scope, file.id)
        .await
        .map_err(retry("could not update the file status"))?;
    let project = ProjectId(file.project_id);

    // 1. Spool the quarantined upload to local disk, verifying its checksum.
    let dir = tempfile::tempdir().map_err(retry("could not create a scratch directory"))?;
    let input = dir.path().join("input");
    let qkey = key(
        &ctx,
        project,
        Zone::Quarantine,
        &format!("uploads/{}/{}", file.upload_id, file.file_name),
    )?;
    let mut stream = storage
        .get_stream(&qkey)
        .await
        .map_err(retry("could not read the uploaded file"))?;
    let mut out = tokio::fs::File::create(&input)
        .await
        .map_err(retry("could not write the scratch file"))?;
    let mut hasher = Sha256::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(retry("could not read the uploaded file"))?;
        hasher.update(&chunk);
        out.write_all(&chunk)
            .await
            .map_err(retry("could not write the scratch file"))?;
    }
    out.flush()
        .await
        .map_err(retry("could not write the scratch file"))?;
    drop(out);
    if hex::encode(hasher.finalize()) != file.sha256 {
        return Err(JobError::permanent(
            "the stored upload failed its integrity check",
        ));
    }
    ctx.set_progress(0.05);

    // 2. Malware scan, before anything leaves quarantine. Fails closed.
    match scanner.scan(&input).await {
        Ok(scan::Verdict::Clean) => {}
        Ok(scan::Verdict::Infected { signature }) => {
            ctx.db
                .record_malware_detection(&ctx.scope, file.id, &signature)
                .await
                .map_err(retry("could not record the malware detection"))?;
            return reject(&ctx, &file, "malware detected; the file was not stored").await;
        }
        Err(e) => return Err(retry("malware scan did not complete; will retry")(e)),
    }
    ctx.set_progress(0.1);

    // 3. Detect and validate the format.
    let (head, tail, len) = read_head_tail(&input)
        .await
        .map_err(retry("could not read the scratch file"))?;
    let format = match detect::detect(&file.original_name, &head, &tail, len) {
        Ok(f) => f,
        Err(e) => return reject(&ctx, &file, &e.to_string()).await,
    };

    // US-3.3: a document is kept as uploaded (scanned above); no table.
    if format.is_document() {
        let raw = key(
            &ctx,
            project,
            Zone::Raw,
            &format!("files/{}/{}", file.id, file.file_name),
        )?;
        put_immutable_from_file(&storage, &raw, &input, file.size as u64).await?;
        let manifest = serde_json::json!({
            "manifest_version": 1,
            "kind": "document",
            "dataset_file_id": file.id,
            "tenant_id": file.tenant_id,
            "project_id": file.project_id,
            "upload_id": file.upload_id,
            "original_name": file.original_name,
            "size": file.size,
            "sha256": file.sha256,
            "format": format.name(),
            "uploaded_by": file.created_by,
            "uploaded_at": file.created_at,
            "ingested_at": chrono::Utc::now(),
            "ingest_job_id": ctx.job.id,
            "raw_key": raw.as_str(),
            "tool": format!("rdl-ingest {}", env!("CARGO_PKG_VERSION")),
            "malware_scan": scanner.name(),
        });
        let mkey = key(
            &ctx,
            project,
            Zone::Raw,
            &format!("files/{}/manifest.json", file.id),
        )?;
        match storage
            .put(
                &mkey,
                Bytes::from(serde_json::to_vec_pretty(&manifest).unwrap_or_default()),
            )
            .await
        {
            Ok(_) | Err(StorageError::AlreadyExists) => {}
            Err(e) => return Err(retry("could not store the manifest")(e)),
        }
        ctx.db
            .mark_document_ready(&ctx.scope, file.id, format.name(), raw.as_str())
            .await
            .map_err(retry("could not mark the document ready"))?;
        if let Err(e) = storage.delete(&qkey).await {
            tracing::warn!(error = %e, "could not delete the quarantine copy");
        }
        return Ok(serde_json::json!({
            "dataset_file_id": file.id,
            "status": "ready",
            "kind": "document",
            "format": format.name(),
        }));
    }

    // 3. Parse to Arrow and write standardized Parquet (CPU-bound → blocking pool).
    let parquet_path = dir.path().join("data.parquet");
    let (inp, outp, scratch) = (
        input.clone(),
        parquet_path.clone(),
        dir.path().to_path_buf(),
    );
    let converted =
        tokio::task::spawn_blocking(move || convert::convert(format, &inp, &outp, &scratch))
            .await
            .map_err(retry("the conversion task failed"))?;
    let converted = match converted {
        Ok(c) => c,
        Err(convert::ConvertError::Invalid(m)) => return reject(&ctx, &file, &m).await,
        Err(e) => return Err(retry("conversion failed")(e)),
    };
    ctx.set_progress(0.6);

    // 4. Bronze Parquet (mutable zone: a retry simply overwrites).
    let bronze = key(
        &ctx,
        project,
        Zone::Bronze,
        &format!("files/{}/data.parquet", file.id),
    )?;
    storage
        .put_stream(&bronze, file_stream(parquet_path.clone()), u64::MAX)
        .await
        .map_err(retry("could not store the Parquet file"))?;
    ctx.set_progress(0.8);

    // 5. Promote the original into the immutable raw zone, plus its manifest.
    let raw = key(
        &ctx,
        project,
        Zone::Raw,
        &format!("files/{}/{}", file.id, file.file_name),
    )?;
    put_immutable_from_file(&storage, &raw, &input, file.size as u64).await?;
    let schema = convert::schema_json(&converted.schema);
    let manifest = serde_json::json!({
        "manifest_version": 1,
        "dataset_file_id": file.id,
        "tenant_id": file.tenant_id,
        "project_id": file.project_id,
        "upload_id": file.upload_id,
        "original_name": file.original_name,
        "size": file.size,
        "sha256": file.sha256,
        "format": format.name(),
        "uploaded_by": file.created_by,
        "uploaded_at": file.created_at,
        "ingested_at": chrono::Utc::now(),
        "ingest_job_id": ctx.job.id,
        "raw_key": raw.as_str(),
        "bronze_key": bronze.as_str(),
        "rows": converted.rows,
        "columns": converted.schema.fields().len(),
        "schema": schema,
        "tool": format!("rdl-ingest {}", env!("CARGO_PKG_VERSION")),
        "malware_scan": scanner.name(),
    });
    let mkey = key(
        &ctx,
        project,
        Zone::Raw,
        &format!("files/{}/manifest.json", file.id),
    )?;
    match storage
        .put(
            &mkey,
            Bytes::from(serde_json::to_vec_pretty(&manifest).unwrap_or_default()),
        )
        .await
    {
        Ok(_) | Err(StorageError::AlreadyExists) => {}
        Err(e) => return Err(retry("could not store the manifest")(e)),
    }

    // 6. Ready.
    let result = IngestResult {
        format: format.name().into(),
        raw_key: raw.as_str().into(),
        bronze_key: bronze.as_str().into(),
        row_count: converted.rows,
        column_count: converted.schema.fields().len() as i32,
        schema,
    };
    ctx.db
        .mark_file_ready(&ctx.scope, file.id, &result)
        .await
        .map_err(retry("could not mark the file ready"))?;
    enqueue_followups(&ctx, &file, opts).await?;
    // KI-018: the original now lives in raw/, so drop the quarantine copy.
    // Best effort: a leftover copy is harmless and is retried by retention.
    // (Rejected and infected files stay quarantined for review.)
    if let Err(e) = storage.delete(&qkey).await {
        tracing::warn!(error = %e, "could not delete the quarantine copy");
    }
    Ok(serde_json::json!({
        "dataset_file_id": file.id,
        "status": "ready",
        "format": result.format,
        "rows": result.row_count,
        "columns": result.column_count,
    }))
}
