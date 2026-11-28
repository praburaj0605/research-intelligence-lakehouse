//! Project tables for queries, and the `query.run` background job (US-6.4).

use crate::Lake;
use crate::query::{QueryError, QueryLimits, QueryTable};
use rdl_core::{ProjectId, TenantScope};
use rdl_db::{Db, QueryOutcome};
use rdl_jobs::{JobContext, JobError, Worker};
use rdl_storage::{ObjectKey, Storage, Zone};
use std::collections::HashMap;
use uuid::Uuid;

/// The project's tables for a query, by alias, each at its current version
/// or at the pinned one. A pin must name a table of the project and one of
/// its recorded versions.
/// An Iceberg table, as (namespace, name).
type Ident = (String, String);

pub async fn project_tables(
    db: &Db,
    scope: &TenantScope,
    project: ProjectId,
    pins: &HashMap<String, String>,
) -> Result<Vec<QueryTable>, QueryError> {
    let internal = |e: rdl_db::DbError| QueryError::Internal(e.to_string());
    let registered = db
        .list_dataset_tables(scope, project)
        .await
        .map_err(internal)?;
    // Alias → (snapshot, the Iceberg table holding that version when it is not
    // the table's current one: versions from before a full refresh, TD-051).
    let mut pinned: HashMap<&str, (i64, Option<Ident>)> = HashMap::new();
    if !pins.is_empty() {
        let versions = db
            .list_project_table_versions(scope, project)
            .await
            .map_err(internal)?;
        for (alias, snap) in pins {
            let table = registered
                .iter()
                .find(|t| &t.alias == alias)
                .ok_or_else(|| {
                    QueryError::Rejected(format!("No table named {alias} in this project."))
                })?;
            let id: i64 = snap
                .parse()
                .map_err(|_| QueryError::Rejected(format!("{snap} is not a snapshot id.")))?;
            let Some(v) = versions
                .iter()
                .find(|v| v.table_id == table.id && v.snapshot_id == id)
            else {
                return Err(QueryError::Rejected(format!(
                    "Snapshot {snap} is not a version of {alias}."
                )));
            };
            let own = v.catalog_namespace.clone().zip(v.table_name.clone());
            pinned.insert(alias.as_str(), (id, own));
        }
    }
    Ok(registered
        .iter()
        .map(|t| {
            let (snapshot_id, own) = pinned
                .get(t.alias.as_str())
                .cloned()
                .unwrap_or((t.snapshot_id, None));
            let (ns, name) = own.unwrap_or((t.catalog_namespace.clone(), t.table_name.clone()));
            QueryTable {
                alias: t.alias.clone(),
                ident: crate::TableIdent::new(crate::NamespaceIdent::new(ns), name),
                snapshot_id,
            }
        })
        .collect())
}

/// Alias → snapshot id of every table a query could read.
pub fn snapshots_of(tables: &[QueryTable]) -> HashMap<String, String> {
    tables
        .iter()
        .map(|t| (t.alias.clone(), t.snapshot_id.to_string()))
        .collect()
}

/// Where a background run's result is stored (tenant/project artifacts zone).
pub fn result_key(
    scope: &TenantScope,
    project: ProjectId,
    run: Uuid,
) -> Result<ObjectKey, rdl_storage::StorageError> {
    ObjectKey::new(
        scope,
        project,
        Zone::Artifacts,
        &format!("query-runs/{run}/result.parquet"),
    )
}

/// Stable error codes shared by the API and the job.
pub fn error_code(e: &QueryError) -> &'static str {
    match e {
        QueryError::Rejected(_) => "query_rejected",
        QueryError::Forbidden(_) => "query_forbidden",
        QueryError::MemoryLimit => "query_memory_limit",
        QueryError::Timeout => "query_timeout",
        QueryError::Internal(_) => "internal",
    }
}

pub fn register(worker: &mut Worker, storage: Storage, lake: Lake, limits: QueryLimits) {
    worker.register(rdl_db::QUERY_JOB_KIND, move |ctx| {
        let (storage, lake) = (storage.clone(), lake.clone());
        async move { run(ctx, storage, lake, limits).await }
    });
}

async fn run(
    ctx: JobContext,
    storage: Storage,
    lake: Lake,
    limits: QueryLimits,
) -> Result<serde_json::Value, JobError> {
    let run_id = ctx.job.payload["query_run_id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| JobError::permanent("job payload has no query_run_id"))?;
    let retry = |what: &'static str| {
        move |e: rdl_db::DbError| {
            tracing::warn!(error = %e, "{what}");
            JobError::retryable(what)
        }
    };
    let run = ctx
        .db
        .start_query_run(&ctx.scope, run_id)
        .await
        .map_err(retry("could not load the query run"))?;
    if !matches!(run.status.as_str(), "running") {
        return Ok(serde_json::json!({ "query_run_id": run_id, "status": run.status }));
    }
    let project = ProjectId(run.project_id);
    let pins: HashMap<String, String> =
        serde_json::from_value(run.snapshots.clone()).unwrap_or_default();
    let quotas = ctx
        .db
        .tenant_quotas(&ctx.scope)
        .await
        .map_err(retry("could not load the tenant quotas"))?;
    let limits = apply_quotas(limits, &quotas, false);
    let outcome = async {
        let tables = project_tables(&ctx.db, &ctx.scope, project, &pins).await?;
        let dir = tempfile::tempdir().map_err(|e| QueryError::Internal(e.to_string()))?;
        let path = dir.path().join("result.parquet");
        let r = lake
            .query_to_parquet(&tables, &run.sql_text, limits, &path)
            .await?;
        let key = result_key(&ctx.scope, project, run_id)
            .map_err(|e| QueryError::Internal(e.to_string()))?;
        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|e| QueryError::Internal(e.to_string()))?;
        let size = bytes.len() as i64;
        storage
            .put(&key, bytes.into())
            .await
            .map_err(|e| QueryError::Internal(format!("could not store the result: {e}")))?;
        Ok::<_, QueryError>((r, key, size))
    }
    .await;
    let o = match &outcome {
        Ok((r, key, size)) => QueryOutcome {
            status: "succeeded",
            row_count: Some(r.rows as i64),
            truncated: Some(r.truncated),
            elapsed_ms: Some(r.elapsed_ms as i64),
            columns: serde_json::to_value(&r.columns).ok(),
            result_key: Some(key.as_str().to_string()),
            result_bytes: Some(*size),
            ..Default::default()
        },
        Err(e) => QueryOutcome {
            status: "failed",
            error_code: Some(error_code(e)),
            error_message: Some(match e {
                QueryError::Internal(_) => "The query could not be run.".to_string(),
                other => other.to_string().chars().take(1000).collect(),
            }),
            ..Default::default()
        },
    };
    if let Err(QueryError::Internal(m)) = &outcome {
        tracing::warn!(error = %m, "query run failed");
    }
    ctx.db
        .finish_query_run(&ctx.scope, run_id, &o)
        .await
        .map_err(retry("could not record the query result"))?;
    Ok(serde_json::json!({ "query_run_id": run_id, "status": o.status, "rows": o.row_count }))
}

/// The stricter of the platform limits and the tenant's quotas (US-6.5).
pub fn apply_quotas(base: QueryLimits, q: &rdl_db::TenantQuotas, interactive: bool) -> QueryLimits {
    let rows = if interactive {
        q.max_interactive_rows.map(|r| r.max(1) as usize)
    } else {
        q.max_job_rows.map(|r| r.max(1) as usize)
    };
    QueryLimits {
        max_rows: rows.map_or(base.max_rows, |r| r.min(base.max_rows)),
        max_memory_bytes: q.query_memory_mb.map_or(base.max_memory_bytes, |m| {
            ((m.max(1) as usize) << 20).min(base.max_memory_bytes)
        }),
        timeout: base.timeout,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotas_only_tighten_limits() {
        let base = QueryLimits {
            max_rows: 100,
            max_memory_bytes: 64 << 20,
            timeout: std::time::Duration::from_secs(5),
        };
        let q = rdl_db::TenantQuotas {
            max_interactive_rows: Some(10),
            max_job_rows: Some(1_000),
            query_memory_mb: Some(1024),
            ..Default::default()
        };
        let i = apply_quotas(base, &q, true);
        assert_eq!(
            (i.max_rows, i.max_memory_bytes),
            (10, 64 << 20),
            "rows tightened, memory not loosened"
        );
        let j = apply_quotas(base, &q, false);
        assert_eq!(
            j.max_rows, 100,
            "a quota above the platform cap does not raise it"
        );
        assert_eq!(
            apply_quotas(base, &rdl_db::TenantQuotas::default(), true).max_rows,
            100
        );
    }
}
