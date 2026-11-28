//! `lake.table` job (US-6.2): bronze Parquet of a ready file → silver Iceberg
//! table, recorded in `dataset_tables`.
//!
//! Each attempt reloads the table from the catalog, so vended credentials
//! are fresh per attempt (KI-023). The write is idempotent (snapshot tagged
//! with the file id), so a retry after a crash never appends twice.

use crate::{Lake, LakeError};
use futures::StreamExt;
use rdl_core::ProjectId;
use rdl_jobs::{JobContext, JobError, Worker};
use rdl_storage::{ObjectKey, Storage, Zone};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

pub const KIND: &str = "lake.table";

pub fn register(worker: &mut Worker, storage: Storage, lake: Lake) {
    worker.register(KIND, move |ctx| {
        let (storage, lake) = (storage.clone(), lake.clone());
        async move { run(ctx, storage, lake).await }
    });
}

fn retry<E: std::fmt::Display>(what: &'static str) -> impl FnOnce(E) -> JobError {
    move |e| {
        tracing::warn!(error = %e, "{what}");
        JobError::retryable(what)
    }
}

pub async fn run(
    ctx: JobContext,
    storage: Storage,
    lake: Lake,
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
            "only ingested (ready) files become tables",
        ));
    }
    let project = ProjectId(file.project_id);
    let bronze = ObjectKey::new(
        &ctx.scope,
        project,
        Zone::Bronze,
        &format!("files/{}/data.parquet", file.id),
    )
    .map_err(|_| JobError::permanent("invalid storage key"))?;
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

    if let Some(table_id) = file.target_table_id {
        if file.target_mode == "replace" {
            return replace(&ctx, &lake, project, file.id, table_id, &path).await;
        }
        return append(&ctx, &lake, project, file.id, table_id, &path).await;
    }
    let w = lake
        .write_file_table(&ctx.scope, project, file.id, ctx.job.id, &path)
        .await
        .map_err(lake_error)?;
    ctx.set_progress(0.9);
    let saved = ctx
        .db
        .save_dataset_table(
            &ctx.scope,
            &rdl_db::NewDatasetTable {
                file_id: file.id,
                namespace: &w.namespace,
                table_name: &w.table,
                location: &w.location,
                snapshot_id: w.snapshot_id,
                rows: w.rows,
                cols: w.columns,
                schema: &w.schema,
                job_id: Some(ctx.job.id),
            },
        )
        .await
        .map_err(retry("could not record the table"))?;
    Ok(serde_json::json!({
        "dataset_file_id": file.id,
        "dataset_table_id": saved.id,
        "namespace": w.namespace,
        "table": w.table,
        "snapshot_id": w.snapshot_id.to_string(),
        "rows": w.rows,
        "reused": w.reused,
    }))
}

fn lake_error(e: LakeError) -> JobError {
    match e {
        LakeError::Invalid(m) => {
            tracing::warn!(error = %m, "file cannot become a table");
            JobError::permanent(format!("the file cannot become a table: {m}"))
        }
        LakeError::Read(m) => {
            tracing::warn!(error = %m, "bronze file unreadable");
            JobError::permanent("the Parquet file could not be read")
        }
        LakeError::Config(m) => {
            tracing::error!(error = %m, "lake misconfigured");
            JobError::permanent("the lake is misconfigured")
        }
        LakeError::Iceberg(e) => retry("the table could not be written")(e),
    }
}

/// TD-051 full refresh: the file becomes a new Iceberg table holding all of the
/// target's data, recorded as the target's next version.
async fn replace(
    ctx: &JobContext,
    lake: &Lake,
    project: ProjectId,
    file_id: Uuid,
    table_id: Uuid,
    path: &std::path::Path,
) -> Result<serde_json::Value, JobError> {
    let table = match ctx.db.get_dataset_table(&ctx.scope, table_id).await {
        Ok(t) => t,
        Err(rdl_db::DbError::NotFound) => {
            return Err(JobError::permanent("the target table no longer exists"));
        }
        Err(e) => return Err(retry("could not load the target table")(e)),
    };
    if table.project_id != project.as_uuid() {
        return Err(JobError::permanent(
            "the target table is in another project",
        ));
    }
    let w = lake
        .write_file_table(&ctx.scope, project, file_id, ctx.job.id, path)
        .await
        .map_err(lake_error)?;
    ctx.set_progress(0.9);
    let v = ctx
        .db
        .replace_table_version(
            &ctx.scope,
            &rdl_db::NewTableReplacement {
                table_id,
                file_id,
                namespace: &w.namespace,
                table_name: &w.table,
                location: &w.location,
                snapshot_id: w.snapshot_id,
                rows: w.rows,
                cols: w.columns,
                schema: &w.schema,
                job_id: Some(ctx.job.id),
            },
        )
        .await
        .map_err(retry("could not record the table version"))?;
    Ok(serde_json::json!({
        "dataset_file_id": file_id,
        "dataset_table_id": table_id,
        "version": v.version,
        "snapshot_id": w.snapshot_id.to_string(),
        "rows": w.rows,
        "replaced": true,
    }))
}

/// US-6.7: append the file to its target table as the next version.
async fn append(
    ctx: &JobContext,
    lake: &Lake,
    project: ProjectId,
    file_id: Uuid,
    table_id: Uuid,
    path: &std::path::Path,
) -> Result<serde_json::Value, JobError> {
    let table = match ctx.db.get_dataset_table(&ctx.scope, table_id).await {
        Ok(t) => t,
        Err(rdl_db::DbError::NotFound) => {
            return Err(JobError::permanent("the target table no longer exists"));
        }
        Err(e) => return Err(retry("could not load the target table")(e)),
    };
    if table.project_id != project.as_uuid() {
        return Err(JobError::permanent(
            "the target table is in another project",
        ));
    }
    let w = lake
        .append_file_to_table(
            &ctx.scope,
            project,
            &table.table_name,
            file_id,
            ctx.job.id,
            path,
        )
        .await
        .map_err(lake_error)?;
    let v = ctx
        .db
        .append_table_version(
            &ctx.scope,
            &rdl_db::NewTableVersion {
                table_id,
                file_id,
                snapshot_id: w.snapshot_id,
                rows_added: w.rows_added,
                total_rows: w.total_rows,
                cols: w.columns,
                schema: &w.schema,
                added_columns: &w.added_columns,
                job_id: Some(ctx.job.id),
            },
        )
        .await
        .map_err(retry("could not record the table version"))?;
    Ok(serde_json::json!({
        "dataset_file_id": file_id,
        "dataset_table_id": table_id,
        "version": v.version,
        "snapshot_id": w.snapshot_id.to_string(),
        "rows_added": w.rows_added,
        "added_columns": w.added_columns,
        "reused": w.reused,
    }))
}
