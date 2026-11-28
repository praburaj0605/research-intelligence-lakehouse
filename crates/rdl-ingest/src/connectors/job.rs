//! `connector.import` job (EN-1.1, EN-1.2, TD-051): export one source table and
//! hand it to ingestion as a virtual upload. Payload: `{"import_id": …}`.

use super::{Cursor, Limits, Source, Tls, export, safety::Policy};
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
        let Some(scope) = db.resolve_scope(rdl_core::UserId(actor), rdl_core::TenantId(tenant)).await? else {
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
            Err(e) => tracing::warn!(error = %e, import = %import, "scheduled import could not be queued"),
        }
    }
    Ok(queued)
}

/// Record the failure on the import, then fail the job (retried only if transient).
async fn fail(ctx: &JobContext, id: Uuid, msg: String, retryable: bool) -> JobError {
    let _ = ctx.db.fail_import_run(&ctx.scope, id, &msg).await;
    if retryable { JobError::retryable(msg) } else { JobError::permanent(msg) }
}

async fn run(ctx: JobContext, storage: Storage, s: &ImportSettings) -> Result<serde_json::Value, JobError> {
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
        Err(rdl_db::DbError::NotFound) => return Err(JobError::permanent("the import no longer exists")),
        Err(e) => return Err(retry("could not start the import")(e)),
    };
    if target == ImportTarget::Busy {
        return Err(fail(&ctx, id, "The previous import of this table is still being processed. Try again shortly.".into(), false).await);
    }
    let conn = match ctx.db.get_connection(&ctx.scope, imp.connection_id).await {
        Ok(c) => c,
        Err(e) => return Err(fail(&ctx, id, format!("could not load the connection: {e}"), true).await),
    };
    let password = match s.keys.open(ctx.scope.tenant_id.as_uuid(), conn.id, &conn.secret_ciphertext, &conn.secret_nonce) {
        Ok(p) => p,
        Err(e) => return Err(fail(&ctx, id, e, false).await),
    };
    let src = Source {
        kind: conn.kind.clone(),
        host: conn.host.clone(),
        port: conn.port as u16,
        database: conn.database_name.clone(),
        username: conn.username.clone(),
        password,
        tls: Tls::parse(&conn.tls).unwrap_or(Tls::VerifyFull),
    };
    let cursor = imp
        .cursor_column
        .as_ref()
        .map(|c| Cursor { column: c.clone(), after: imp.cursor_value.clone() });
    let dir = tempfile::tempdir().map_err(|_| JobError::retryable("could not create a scratch directory"))?;
    let path = dir.path().join("export.parquet");
    ctx.set_progress(0.1);
    let exported = match export(&src, &s.policy, &imp.source_schema, &imp.source_table, cursor.as_ref(), s.limits, &path).await {
        Ok(e) => e,
        Err(e) => {
            // Outages are retried; refusals and bad input are not.
            let transient = matches!(e, super::ConnectorError::Connect(_) | super::ConnectorError::Io(_));
            return Err(fail(&ctx, id, e.to_string(), transient).await);
        }
    };
    ctx.set_progress(0.6);
    if exported.rows == 0 {
        ctx.db
            .finish_import_empty(&ctx.scope, id)
            .await
            .map_err(retry("could not record the import"))?;
        return Ok(serde_json::json!({ "import_id": id, "rows": 0, "note": "no new rows" }));
    }
    let project = ProjectId(imp.project_id);
    let session_id = Uuid::now_v7();
    // The source table, named as a Parquet file (ingestion detects the format by name and content).
    let table_name = format!("{}.{}", imp.source_schema, imp.source_table);
    let original_name = format!("{table_name}.parquet");
    let file_name = sanitize_file_name(&original_name);
    let key = ObjectKey::new(&ctx.scope, project, Zone::Quarantine, &format!("uploads/{session_id}/{file_name}"))
        .map_err(|_| JobError::permanent("invalid storage key"))?;
    let stored = match storage.put_file(&key, &path).await {
        Ok(o) => o,
        Err(e) => return Err(fail(&ctx, id, format!("could not store the export: {e}"), true).await),
    };
    let (target_table, mode) = match target {
        ImportTarget::Table(t) => (Some(t), if imp.mode == "full" { "replace" } else { "append" }),
        _ => (None, "append"),
    };
    let source = serde_json::json!({
        "type": "database",
        "import_id": id,
        "connection_id": conn.id,
        "connection": conn.name,
        "kind": conn.kind,
        "database": conn.database_name,
        "table": table_name,
        "mode": imp.mode,
        "cursor_column": imp.cursor_column,
        "after": imp.cursor_value,
        "rows": exported.rows,
        "exported_at": chrono::Utc::now(),
    });
    let rows = i64::try_from(exported.rows).unwrap_or(i64::MAX);
    let (file, job) = ctx
        .db
        .record_import_file(
            &ctx.scope,
            &ImportFile {
                import: &imp,
                original_name: &original_name,
                file_name: &file_name,
                size: stored.size as i64,
                sha256: &stored.sha256,
                session_id,
                target_table,
                mode,
                source,
                rows,
                next_cursor: exported.max_cursor.clone(),
            },
            key.as_str(),
            crate::KIND,
        )
        .await
        .map_err(retry("could not record the import"))?;
    Ok(serde_json::json!({
        "import_id": id,
        "rows": rows,
        "dataset_file_id": file.id,
        "ingest_job_id": job.id,
        "mode": mode,
        "next_cursor": exported.max_cursor,
    }))
}
