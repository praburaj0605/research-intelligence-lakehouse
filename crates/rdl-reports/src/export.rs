//! Project export archive (US-10.3, TD-036): everything a project holds, in
//! one zip a researcher can keep or move to another system.
//!
//! - `project.json`: the project, its members and its tables;
//! - `tables/<alias>/data.parquet`: the current version of each table;
//! - `originals/<file id>/<name>`: the files as uploaded;
//! - `history/*.json`: query runs, statistics runs, copilot runs, reports;
//! - `reports/<id>/report.md` and `report.html` for final reports, and
//!   `stats/<id>/reproduce.py` for each statistics run;
//! - `manifest.json`: every file with its size and SHA-256, and notes on
//!   what was withheld.
//!
//! Data (tables and originals) follows the same rules as every other
//! download: nothing when the workspace turns downloads off, and nothing
//! from tables labelled sensitive or restricted. Metadata and history are
//! always included. The archive is built in a temporary directory and stored
//! in the project's artifacts zone, so erasing the project erases it too.

use crate::{Document, to_html, to_markdown};
use futures::StreamExt;
use rdl_core::{ProjectId, TenantScope};
use rdl_db::{AuditEvent, PROJECT_EXPORT_JOB};
use rdl_jobs::{JobContext, JobError, Worker};
use rdl_lake::Lake;
use rdl_lake::query::QueryLimits;
use rdl_storage::{ObjectKey, Storage, Zone};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use uuid::Uuid;

/// Rows exported per table; a larger table is cut off with a note.
pub const MAX_TABLE_ROWS: usize = 50_000_000;

/// Where a project's export archive is stored.
pub fn export_key(
    scope: &TenantScope,
    project: ProjectId,
    export: Uuid,
) -> Result<ObjectKey, rdl_storage::StorageError> {
    ObjectKey::new(
        scope,
        project,
        Zone::Artifacts,
        &format!("exports/{export}.zip"),
    )
}

pub fn register(worker: &mut Worker, storage: Storage, lake: Lake, limits: QueryLimits) {
    worker.register(PROJECT_EXPORT_JOB, move |ctx| {
        let (storage, lake) = (storage.clone(), lake.clone());
        async move { run(ctx, storage, lake, limits).await }
    });
}

enum Entry {
    Bytes(Vec<u8>),
    File(PathBuf),
}

fn retry<E: std::fmt::Display>(what: &'static str) -> impl FnOnce(E) -> JobError {
    move |e| {
        tracing::warn!(error = %e, "{what}");
        JobError::retryable(what)
    }
}

fn json(v: &serde_json::Value) -> Entry {
    Entry::Bytes(serde_json::to_vec_pretty(v).unwrap_or_default())
}

async fn run(
    ctx: JobContext,
    storage: Storage,
    lake: Lake,
    limits: QueryLimits,
) -> Result<serde_json::Value, JobError> {
    let (db, scope) = (&ctx.db, &ctx.scope);
    let project = ctx
        .job
        .project_id
        .map(ProjectId)
        .ok_or_else(|| JobError::permanent("job has no project"))?;
    let p = db
        .get_project(scope, project)
        .await
        .map_err(retry("could not load the project"))?;
    let allow = db
        .tenant_quotas(scope)
        .await
        .map_err(retry("could not load the download policy"))?
        .allow_export;
    let dir = tempfile::tempdir().map_err(retry("could not create a work directory"))?;
    let mut entries: Vec<(String, Entry)> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    if !allow {
        notes.push("Table data and original files are not included: downloading data is turned off for this workspace.".into());
    }

    // Tables: metadata always; data when allowed.
    let tables = db
        .list_dataset_tables(scope, project)
        .await
        .map_err(retry("could not list the tables"))?;
    let current = rdl_lake::runs::project_tables(db, scope, project, &HashMap::new())
        .await
        .map_err(retry("could not open the tables"))?;
    let mut blocked_files = Vec::new();
    let mut table_meta = Vec::new();
    for t in &tables {
        let blocked = rdl_db::export_blocked(&t.sensitivity);
        if blocked {
            blocked_files.push(t.dataset_file_id);
        }
        let mut included = false;
        if allow && blocked {
            notes.push(format!(
                "Table {}: the data is withheld: its sensitivity label ({}) does not allow downloads.",
                t.alias, t.sensitivity
            ));
        } else if allow && let Some(qt) = current.iter().find(|q| q.alias == t.alias) {
            let path = dir.path().join(format!("table-{}.parquet", t.id));
            let lim = QueryLimits {
                max_rows: MAX_TABLE_ROWS,
                ..limits
            };
            let sql = format!("SELECT * FROM \"{}\"", t.alias.replace('"', "\"\""));
            let stored = lake
                .query_to_parquet(std::slice::from_ref(qt), &sql, lim, &path)
                .await
                .map_err(retry("could not read a table"))?;
            if stored.truncated {
                notes.push(format!(
                    "Table {}: only the first {MAX_TABLE_ROWS} rows are included.",
                    t.alias
                ));
            }
            entries.push((
                format!("tables/{}/data.parquet", t.alias),
                Entry::File(path),
            ));
            included = true;
        }
        let versions = db
            .list_table_versions(scope, t.id)
            .await
            .map_err(retry("could not list table versions"))?;
        table_meta.push(serde_json::json!({
            "alias": t.alias, "title": t.title, "description": t.description, "tags": t.tags,
            "sensitivity": t.sensitivity, "sensitive_columns": t.sensitive_columns,
            "dataset_file_id": t.dataset_file_id, "snapshot_id": t.snapshot_id.to_string(),
            "row_count": t.row_count, "schema": t.schema, "versions": versions, "data_included": included,
        }));
    }

    // Originals, as uploaded.
    let files = db
        .list_dataset_files(scope, project)
        .await
        .map_err(retry("could not list the files"))?;
    let mut file_meta = Vec::new();
    for f in &files {
        let mut included = false;
        if allow && f.raw_key.is_some() {
            if blocked_files.contains(&f.id) {
                notes.push(format!(
                    "File {}: withheld with its table.",
                    f.original_name
                ));
            } else {
                let key = ObjectKey::new(
                    scope,
                    project,
                    Zone::Raw,
                    &format!("files/{}/{}", f.id, f.file_name),
                )
                .map_err(retry("invalid original key"))?;
                if f.raw_key.as_deref() == Some(key.as_str()) {
                    let path = dir.path().join(format!("original-{}", f.id));
                    let mut out = tokio::fs::File::create(&path)
                        .await
                        .map_err(retry("could not write a file"))?;
                    let mut s = storage
                        .get_stream(&key)
                        .await
                        .map_err(retry("could not read an original file"))?;
                    while let Some(chunk) = s.next().await {
                        let chunk = chunk.map_err(retry("could not read an original file"))?;
                        tokio::io::AsyncWriteExt::write_all(&mut out, &chunk)
                            .await
                            .map_err(retry("could not write a file"))?;
                    }
                    tokio::io::AsyncWriteExt::flush(&mut out)
                        .await
                        .map_err(retry("could not write a file"))?;
                    entries.push((
                        format!("originals/{}/{}", f.id, f.file_name),
                        Entry::File(path),
                    ));
                    included = true;
                } else {
                    notes.push(format!(
                        "File {}: the original is not where it was recorded; not included.",
                        f.original_name
                    ));
                }
            }
        }
        file_meta.push(serde_json::json!({
            "id": f.id, "original_name": f.original_name, "format": f.format, "size": f.size,
            "sha256": f.sha256, "status": f.status, "row_count": f.row_count, "included": included,
        }));
    }

    // History, and readable copies of final reports and reproduction scripts.
    let records = db
        .project_export_records(scope, project)
        .await
        .map_err(retry("could not read the project history"))?;
    for (name, key) in [
        ("queries", "queries"),
        ("stats_runs", "stats_runs"),
        ("copilot_runs", "copilot_runs"),
        ("reports", "reports"),
        ("research_design", "design"),
    ] {
        entries.push((format!("history/{name}.json"), json(&records[key])));
    }
    for r in records["reports"].as_array().into_iter().flatten() {
        let (Some(frozen), Some(sha)) = (
            r.get("frozen").filter(|f| !f.is_null()),
            r["document_sha256"].as_str(),
        ) else {
            continue;
        };
        if let Ok(doc) = serde_json::from_value::<Document>(frozen.clone()) {
            let id = &doc.report_id;
            entries.push((
                format!("reports/{id}/report.md"),
                Entry::Bytes(to_markdown(&doc, Some(sha)).into_bytes()),
            ));
            entries.push((
                format!("reports/{id}/report.html"),
                Entry::Bytes(to_html(&doc, Some(sha)).into_bytes()),
            ));
        }
    }
    for s in db
        .list_stats_runs(scope, project, 200)
        .await
        .map_err(retry("could not list statistics runs"))?
    {
        entries.push((
            format!("stats/{}/reproduce.py", s.id),
            Entry::Bytes(rdl_stats::reproduction_script(&s).into_bytes()),
        ));
    }
    let members = db
        .list_project_members(scope, project)
        .await
        .unwrap_or_default();
    entries.insert(
        0,
        (
            "project.json".into(),
            json(&serde_json::json!({
                "project": p, "members": members, "tables": table_meta, "files": file_meta,
            })),
        ),
    );

    // Write the zip (blocking I/O), then store it.
    let zip_path = dir.path().join("export.zip");
    let header = serde_json::json!({
        "format": "rdl-project-export", "version": 1,
        "project_id": project.as_uuid(), "project_title": p.title,
        "exported_at": chrono::Utc::now(), "exported_by": scope.actor.as_uuid(), "export_id": ctx.job.id,
        "data_included": allow, "notes": notes,
    });
    let zp = zip_path.clone();
    let (file_count, sha, bytes) =
        tokio::task::spawn_blocking(move || write_zip(&zp, entries, header))
            .await
            .map_err(retry("the archive writer stopped"))?
            .map_err(retry("could not write the archive"))?;
    let key = export_key(scope, project, ctx.job.id).map_err(retry("invalid export key"))?;
    storage
        .put_file(&key, &zip_path)
        .await
        .map_err(retry("could not store the archive"))?;
    let ev = AuditEvent::success("project.export", "project", project.as_uuid()).with_metadata(serde_json::json!({
        "export_id": ctx.job.id, "files": file_count, "bytes": bytes, "sha256": sha, "data_included": allow,
        "withheld": notes.len(),
    }));
    let _ = db.record_audit(scope, ev).await;
    Ok(
        serde_json::json!({ "files": file_count, "bytes": bytes, "sha256": sha, "notes": notes, "data_included": allow }),
    )
}

/// Write every entry plus `manifest.json`; returns (files, archive SHA-256, archive bytes).
fn write_zip(
    path: &std::path::Path,
    entries: Vec<(String, Entry)>,
    mut manifest: serde_json::Value,
) -> std::io::Result<(usize, String, u64)> {
    let io = |e: zip::result::ZipError| std::io::Error::other(e.to_string());
    let mut w = zip::ZipWriter::new(std::fs::File::create(path)?);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .large_file(true);
    let mut listed = Vec::new();
    for (name, entry) in &entries {
        w.start_file(name.as_str(), opts).map_err(io)?;
        let mut h = Sha256::new();
        let mut n: u64 = 0;
        match entry {
            Entry::Bytes(b) => {
                w.write_all(b)?;
                h.update(b);
                n = b.len() as u64;
            }
            Entry::File(p) => {
                let mut f = std::fs::File::open(p)?;
                let mut buf = vec![0u8; 1 << 20];
                loop {
                    let k = f.read(&mut buf)?;
                    if k == 0 {
                        break;
                    }
                    w.write_all(&buf[..k])?;
                    h.update(&buf[..k]);
                    n += k as u64;
                }
            }
        }
        listed.push(
            serde_json::json!({ "path": name, "bytes": n, "sha256": hex::encode(h.finalize()) }),
        );
    }
    manifest["files"] = serde_json::Value::Array(listed);
    w.start_file("manifest.json", opts).map_err(io)?;
    w.write_all(&serde_json::to_vec_pretty(&manifest).unwrap_or_default())?;
    w.finish().map_err(io)?;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut bytes: u64 = 0;
    loop {
        let k = f.read(&mut buf)?;
        if k == 0 {
            break;
        }
        h.update(&buf[..k]);
        bytes += k as u64;
    }
    Ok((entries.len() + 1, hex::encode(h.finalize()), bytes))
}
