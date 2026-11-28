//! `connector.import` job (EN-1.1, EN-1.2, TD-051): export one source table and
//! hand it to ingestion as a virtual upload. Payload: `{"import_id": …}`.

use super::{Cursor, Limits, Source, export, safety::Policy};
use rdl_core::ProjectId;
use rdl_db::{ImportFile, ImportTarget, SecretBox};
use rdl_jobs::{JobContext, JobError, Worker};
use rdl_storage::{ObjectKey, Storage, Zone, sanitize_file_name};
use std::sync::Arc;
use uuid::Uuid;

pub const KIND: &str = "connector.import";

/// What the worker needs to run imports.
#[derive(Clone)]
pub struct ImportSettings {
    pub keys: SecretBox,
    pub policy: Policy,
    pub limits: Limits,
    /// Iceberg catalog reader (EN-2.1), supplied by `rdl-lake`.
    pub catalogs: Option<Arc<dyn super::CatalogSource>>,
}

pub fn register(worker: &mut Worker, storage: Storage, settings: ImportSettings) {
    let settings = Arc::new(settings);
    worker.register(KIND, move |ctx| {
        let (storage, settings) = (storage.clone(), settings.clone());
        async move { run(ctx, storage, &settings).await }
    });
}

/// EN-1.2: queue scheduled refreshes that are due, in the name of whoever created
/// each import (skipped, with a warning, if they left the organisation).
pub async fn enqueue_due(db: &rdl_db::Db) -> Result<usize, rdl_db::DbError> {
    let mut queued = 0;
    for (tenant, project, import, actor) in db.claim_due_imports(100).await? {
        let Some(scope) = db
            .resolve_scope(rdl_core::UserId(actor), rdl_core::TenantId(tenant))
            .await?
        else {
            tracing::warn!(import = %import, "scheduled import: its creator left the organisation; someone else must re-create it");
            continue;
        };
        let job = rdl_db::NewJob {
            kind: KIND.into(),
            idempotency_key: format!("import:{import}:scheduled:{}", Uuid::now_v7()),
            project_id: Some(ProjectId(project)),
            payload: serde_json::json!({ "import_id": import }),
            max_attempts: 3,
        };
        match db.enqueue_job(&scope, job).await {
            Ok(_) => queued += 1,
            Err(e) => {
                tracing::warn!(error = %e, import = %import, "scheduled import could not be queued")
            }
        }
    }
    Ok(queued)
}

/// Record the failure on the import, then fail the job (retried only if transient).
async fn fail(ctx: &JobContext, id: Uuid, msg: String, retryable: bool) -> JobError {
    let _ = ctx.db.fail_import_run(&ctx.scope, id, &msg).await;
    if retryable {
        JobError::retryable(msg)
    } else {
        JobError::permanent(msg)
    }
}

async fn run(
    ctx: JobContext,
    storage: Storage,
    s: &ImportSettings,
) -> Result<serde_json::Value, JobError> {
    let id = ctx.job.payload["import_id"]
        .as_str()
        .and_then(|v| Uuid::parse_str(v).ok())
        .ok_or_else(|| JobError::permanent("job payload has no import_id"))?;
    let retry = |what: &'static str| {
        move |e: rdl_db::DbError| {
            tracing::warn!(error = %e, "{what}");
            JobError::retryable(what)
        }
    };
    let (imp, target) = match ctx.db.begin_import_run(&ctx.scope, id).await {
        Ok(v) => v,
        Err(rdl_db::DbError::NotFound) => {
            return Err(JobError::permanent("the import no longer exists"));
        }
        Err(e) => return Err(retry("could not start the import")(e)),
    };
    if target == ImportTarget::Busy {
        return Err(fail(
            &ctx,
            id,
            "The previous import of this table is still being processed. Try again shortly.".into(),
            false,
        )
        .await);
    }
    let conn = match ctx.db.get_connection(&ctx.scope, imp.connection_id).await {
        Ok(c) => c,
        Err(e) => {
            return Err(fail(
                &ctx,
                id,
                format!("could not load the connection: {e}"),
                true,
            )
            .await);
        }
    };
    let cursor = imp.cursor_column.as_ref().map(|c| Cursor {
        column: c.clone(),
        after: imp.cursor_value.clone(),
    });
    if let Some(agent_id) = conn.agent_id {
        // EN-1.4: the agent exports inside its network and uploads the file;
        // the run finishes when it does (`finish_export`, called by the API).
        let request = serde_json::json!({
            "schema": imp.source_schema,
            "table": imp.source_table,
            "cursor_column": cursor.as_ref().map(|c| &c.column),
            "after": cursor.as_ref().and_then(|c| c.after.as_ref()),
            "max_rows": s.limits.max_rows,
            "max_bytes": s.limits.max_bytes,
            "timeout_secs": s.limits.timeout.as_secs(),
        });
        let task = rdl_db::NewAgentTask {
            agent_id,
            connection_id: conn.id,
            import_id: id,
            target_table: match target {
                ImportTarget::Table(t) => Some(t),
                _ => None,
            },
            request,
        };
        return match ctx.db.queue_agent_task(&ctx.scope, &task).await {
            Ok(task_id) => Ok(
                serde_json::json!({ "import_id": id, "agent_task_id": task_id, "note": "waiting for the agent" }),
            ),
            Err(rdl_db::DbError::Conflict(m)) => Err(fail(&ctx, id, m, false).await),
            Err(e) => Err(retry("could not queue the export for the agent")(e)),
        };
    }
    let password = match s.keys.open(
        ctx.scope.tenant_id.as_uuid(),
        conn.id,
        &conn.secret_ciphertext,
        &conn.secret_nonce,
    ) {
        Ok(p) => p,
        Err(e) => return Err(fail(&ctx, id, e, false).await),
    };
    let src = Source::from_connection(&conn, password, s.catalogs.clone());
    let dir = tempfile::tempdir()
        .map_err(|_| JobError::retryable("could not create a scratch directory"))?;
    let path = dir.path().join("export.parquet");
    ctx.set_progress(0.1);
    let exported = match export(
        &src,
        &s.policy,
        &imp.source_schema,
        &imp.source_table,
        cursor.as_ref(),
        s.limits,
        &path,
    )
    .await
    {
        Ok(e) => e,
        Err(e) => {
            // Outages are retried; refusals and bad input are not.
            let transient = matches!(
                e,
                super::ConnectorError::Connect(_) | super::ConnectorError::Io(_)
            );
            return Err(fail(&ctx, id, e.to_string(), transient).await);
        }
    };
    ctx.set_progress(0.6);
    match finish_export(
        &ctx.db, &storage, &ctx.scope, &imp, &conn, target, &path, &exported,
    )
    .await
    {
        Ok(v) => Ok(v),
        Err(Finish::Failed(msg, retryable)) => Err(fail(&ctx, id, msg, retryable).await),
        Err(Finish::Db(what)) => Err(JobError::retryable(what)),
    }
}

/// Why recording an export did not finish.
pub enum Finish {
    /// Recorded on the import as failed: message, and whether a retry may help.
    Failed(String, bool),
    /// The database could not record it; nothing was recorded.
    Db(&'static str),
}

/// Store an exported Parquet file and record it as the run's virtual upload
/// (or record an empty run). Used by the worker's own exports.
#[allow(clippy::too_many_arguments)]
pub async fn finish_export(
    db: &rdl_db::Db,
    storage: &Storage,
    scope: &rdl_core::TenantScope,
    imp: &rdl_db::DataImport,
    conn: &rdl_db::DataConnection,
    target: ImportTarget,
    path: &std::path::Path,
    exported: &super::Exported,
) -> Result<serde_json::Value, Finish> {
    if exported.rows == 0 {
        return finish_empty(db, scope, imp.id).await;
    }
    let out = ExportFile::new(scope, imp)?;
    let stored = storage
        .put_file(&out.key, path)
        .await
        .map_err(|e| Finish::Failed(format!("could not store the export: {e}"), true))?;
    record_export(db, scope, imp, conn, target, &out, &stored, exported).await
}

async fn finish_empty(
    db: &rdl_db::Db,
    scope: &rdl_core::TenantScope,
    id: Uuid,
) -> Result<serde_json::Value, Finish> {
    db.finish_import_empty(scope, id).await.map_err(|e| {
        tracing::warn!(error = %e, "could not record the import");
        Finish::Db("could not record the import")
    })?;
    Ok(serde_json::json!({ "import_id": id, "rows": 0, "note": "no new rows" }))
}

/// Where a run's file goes: a new virtual upload session, in quarantine.
pub struct ExportFile {
    session_id: Uuid,
    original_name: String,
    file_name: String,
    key: ObjectKey,
}

impl ExportFile {
    fn new(scope: &rdl_core::TenantScope, imp: &rdl_db::DataImport) -> Result<Self, Finish> {
        let session_id = Uuid::now_v7();
        // The source table, named as a Parquet file (ingestion detects the format by name and content).
        let original_name = format!("{}.{}.parquet", imp.source_schema, imp.source_table);
        let file_name = sanitize_file_name(&original_name);
        let key = ObjectKey::new(
            scope,
            ProjectId(imp.project_id),
            Zone::Quarantine,
            &format!("uploads/{session_id}/{file_name}"),
        )
        .map_err(|_| Finish::Failed("invalid storage key".into(), false))?;
        Ok(Self {
            session_id,
            original_name,
            file_name,
            key,
        })
    }
}

#[allow(clippy::too_many_arguments)]
async fn record_export(
    db: &rdl_db::Db,
    scope: &rdl_core::TenantScope,
    imp: &rdl_db::DataImport,
    conn: &rdl_db::DataConnection,
    target: ImportTarget,
    out: &ExportFile,
    stored: &rdl_storage::StoredObject,
    exported: &super::Exported,
) -> Result<serde_json::Value, Finish> {
    let id = imp.id;
    let (target_table, mode) = match target {
        ImportTarget::Table(t) => (
            Some(t),
            if imp.mode == "full" {
                "replace"
            } else {
                "append"
            },
        ),
        _ => (None, "append"),
    };
    let source = serde_json::json!({
        "type": "database",
        "import_id": id,
        "agent_id": conn.agent_id,
        "connection_id": conn.id,
        "connection": conn.name,
        "kind": conn.kind,
        "database": conn.database_name,
        "table": format!("{}.{}", imp.source_schema, imp.source_table),
        "mode": imp.mode,
        "cursor_column": imp.cursor_column,
        "after": imp.cursor_value,
        "rows": exported.rows,
        "exported_at": chrono::Utc::now(),
    });
    let rows = i64::try_from(exported.rows).unwrap_or(i64::MAX);
    let (file, job) = db
        .record_import_file(
            scope,
            &ImportFile {
                import: imp,
                original_name: &out.original_name,
                file_name: &out.file_name,
                size: stored.size as i64,
                sha256: &stored.sha256,
                session_id: out.session_id,
                target_table,
                mode,
                source,
                rows,
                next_cursor: exported.max_cursor.clone(),
            },
            out.key.as_str(),
            crate::KIND,
        )
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "could not record the import");
            Finish::Db("could not record the import")
        })?;
    Ok(serde_json::json!({
        "import_id": id,
        "rows": rows,
        "dataset_file_id": file.id,
        "ingest_job_id": job.id,
        "mode": mode,
        "next_cursor": exported.max_cursor,
    }))
}

// ── EN-1.4: exports uploaded by an on-premises agent ─────────────────────

/// Assembles an agent's uploaded parts and records the run. Payload:
/// `{"task_id", "parts", "size", "rows", "max_cursor"}`; queued by the API as
/// the import's runner once the agent says it has uploaded every part.
pub const AGENT_FINISH_KIND: &str = "connector.agent_finish";
/// Largest part an agent uploads.
pub const AGENT_PART_BYTES: usize = 16 * 1024 * 1024;

/// Where part `n` (1-based) of an agent task's export is staged.
pub fn agent_part_key(
    scope: &rdl_core::TenantScope,
    project: ProjectId,
    task: Uuid,
    n: u32,
) -> Option<ObjectKey> {
    ObjectKey::new(
        scope,
        project,
        Zone::Staging,
        &format!("agent/{task}/part-{n:05}"),
    )
    .ok()
}

pub fn register_agent_finish(worker: &mut Worker, storage: Storage) {
    worker.register(AGENT_FINISH_KIND, move |ctx| {
        let storage = storage.clone();
        async move { agent_finish(ctx, storage).await }
    });
}

async fn agent_finish(ctx: JobContext, storage: Storage) -> Result<serde_json::Value, JobError> {
    let p = &ctx.job.payload;
    let task_id = p["task_id"].as_str().and_then(|v| Uuid::parse_str(v).ok());
    let (Some(task_id), Some(parts), Some(size), Some(rows)) = (
        task_id,
        p["parts"].as_u64(),
        p["size"].as_u64(),
        p["rows"].as_u64(),
    ) else {
        return Err(JobError::permanent("job payload is incomplete"));
    };
    let max_cursor = p["max_cursor"].as_str().map(String::from);
    let task = match ctx.db.get_agent_task(&ctx.scope, task_id).await {
        Ok(t) if t.status == "running" => t,
        Ok(_) => return Ok(serde_json::json!({ "task_id": task_id, "note": "already closed" })),
        Err(rdl_db::DbError::NotFound) => {
            return Err(JobError::permanent("the task no longer exists"));
        }
        Err(_) => return Err(JobError::retryable("could not load the task")),
    };
    let import_id = task.import_id;
    let failed = |msg: String| {
        let (db, scope) = (ctx.db.clone(), ctx.scope.clone());
        async move {
            let _ = db.close_agent_task(&scope, task_id, Some(&msg)).await;
            let _ = db.fail_import_run(&scope, import_id, &msg).await;
            JobError::permanent(msg)
        }
    };
    let (imp, conn) = match (
        ctx.db.get_import(&ctx.scope, task.import_id).await,
        ctx.db.get_connection(&ctx.scope, task.connection_id).await,
    ) {
        (Ok(i), Ok(c)) => (i, c),
        _ => return Err(JobError::retryable("could not load the import")),
    };
    let target = task
        .target_table
        .map_or(ImportTarget::New, ImportTarget::Table);
    let exported = super::Exported { rows, max_cursor };
    let result = if rows == 0 {
        finish_empty(&ctx.db, &ctx.scope, imp.id).await
    } else {
        let project = ProjectId(imp.project_id);
        let keys: Option<Vec<ObjectKey>> = (1..=parts as u32)
            .map(|n| agent_part_key(&ctx.scope, project, task_id, n))
            .collect();
        let Some(keys) = keys else {
            return Err(failed("invalid storage key".into()).await);
        };
        let out = match ExportFile::new(&ctx.scope, &imp) {
            Ok(o) => o,
            Err(_) => return Err(failed("invalid storage key".into()).await),
        };
        use futures::StreamExt;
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
        let stored = match storage.put_stream(&out.key, Box::pin(chunks), size).await {
            Ok(s) if s.size == size => s,
            Ok(s) => {
                return Err(failed(format!(
                    "the agent uploaded {} bytes but said {size}",
                    s.size
                ))
                .await);
            }
            Err(e) => {
                return Err(failed(format!("could not assemble the agent's upload: {e}")).await);
            }
        };
        for k in &keys {
            let _ = storage.delete(k).await;
        }
        record_export(
            &ctx.db, &ctx.scope, &imp, &conn, target, &out, &stored, &exported,
        )
        .await
    };
    match result {
        Ok(v) => {
            let _ = ctx.db.close_agent_task(&ctx.scope, task_id, None).await;
            Ok(v)
        }
        Err(Finish::Failed(msg, _)) => Err(failed(msg).await),
        Err(Finish::Db(what)) => Err(JobError::retryable(what)),
    }
}
