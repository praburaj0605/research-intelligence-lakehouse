//! Project erasure (US-10.3; TD-032): lake tables, stored objects, then rows.
//!
//! Each step is idempotent, so a retried job finishes the work: tables
//! already purged and objects already deleted are skipped, and the rows go
//! last, after everything they point to is gone.

use crate::{Lake, namespace_for};
use iceberg::{NamespaceIdent, TableIdent};
use rdl_core::ProjectId;
use rdl_jobs::{JobContext, JobError, Worker};
use rdl_storage::Storage;
use uuid::Uuid;

impl Lake {
    /// Purge (drop and delete the data of) the given tables, then drop the
    /// project namespace. Missing tables and namespaces are fine.
    pub async fn purge_project(
        &self,
        ns: &NamespaceIdent,
        tables: &[String],
    ) -> Result<usize, String> {
        let mut purged = 0;
        for name in tables {
            let ident = TableIdent::new(ns.clone(), name.clone());
            match self.catalog.table_exists(&ident).await {
                Ok(false) => continue,
                Ok(true) => {}
                Err(e) => return Err(format!("could not check table {name}: {e}")),
            }
            self.catalog
                .purge_table(&ident)
                .await
                .map_err(|e| format!("could not purge table {name}: {e}"))?;
            purged += 1;
        }
        if self.catalog.namespace_exists(ns).await.unwrap_or(false) {
            // Tables created outside the registry would block this; report it.
            self.catalog
                .drop_namespace(ns)
                .await
                .map_err(|e| format!("could not drop namespace: {e}"))?;
        }
        Ok(purged)
    }
}

pub fn register(worker: &mut Worker, storage: Storage, lake: Option<Lake>) {
    worker.register(rdl_db::PROJECT_DELETE_JOB, move |ctx| {
        let (storage, lake) = (storage.clone(), lake.clone());
        async move { run(ctx, storage, lake).await }
    });
}

async fn run(
    ctx: JobContext,
    storage: Storage,
    lake: Option<Lake>,
) -> Result<serde_json::Value, JobError> {
    let project = ctx.job.payload["project_id"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .map(ProjectId)
        .ok_or_else(|| JobError::permanent("job payload has no project_id"))?;
    erase_project(&ctx.db, &ctx.scope, project, &storage, &lake).await
}

/// Erase one project marked for deletion: lake tables, stored objects, rows.
pub(crate) async fn erase_project(
    db: &rdl_db::Db,
    scope: &rdl_core::TenantScope,
    project: ProjectId,
    storage: &Storage,
    lake: &Option<Lake>,
) -> Result<serde_json::Value, JobError> {
    let retry = |what: &'static str| {
        move |e: rdl_db::DbError| {
            tracing::warn!(error = %e, "{what}");
            JobError::retryable(what)
        }
    };
    if !db
        .project_marked_for_deletion(scope, project)
        .await
        .map_err(retry("could not load the project"))?
    {
        // Already gone (an earlier attempt finished) or never marked.
        return Ok(
            serde_json::json!({ "project_id": project.as_uuid(), "status": "nothing to delete" }),
        );
    }
    // Current tables and the ones earlier versions live in (full refresh, TD-051).
    let tables: Vec<String> = db
        .list_project_iceberg_tables(scope, project)
        .await
        .map_err(retry("could not list the project's tables"))?;
    let purged = match lake {
        Some(lake) => lake
            .purge_project(&namespace_for(scope.tenant_id, project), &tables)
            .await
            .map_err(|e| {
                tracing::warn!(error = %e, "lake purge failed");
                JobError::retryable("could not purge the lake tables")
            })?,
        None if tables.is_empty() => 0,
        None => {
            return Err(JobError::retryable(
                "the project has lake tables but no lake is configured on this worker",
            ));
        }
    };
    let objects = storage.delete_project(scope, project).await.map_err(|e| {
        tracing::warn!(error = %e, "object deletion failed");
        JobError::retryable("could not delete the project's files")
    })?;
    let detail = serde_json::json!({ "tables_purged": purged, "objects_deleted": objects });
    db.delete_project_rows(scope, project, detail.clone())
        .await
        .map_err(retry("could not delete the project's rows"))?;
    tracing::info!(project = %project.as_uuid(), tables = purged, objects, "project erased");
    Ok(detail)
}

/// Queue deletion of archived projects past their tenant's retention period,
/// in the name of whoever archived them. Returns how many were queued.
pub async fn sweep(db: &rdl_db::Db) -> Result<usize, rdl_db::DbError> {
    let mut queued = 0;
    for d in db.projects_due_for_deletion(100).await? {
        let Some(actor) = d.archived_by else { continue };
        let Some(scope) = db.resolve_scope(actor, d.tenant_id).await? else {
            tracing::warn!(project = %d.project_id.as_uuid(), "retention: the archiving user left the tenant; a tenant admin must delete this project");
            continue;
        };
        match db
            .request_project_deletion(&scope, d.project_id, "retention period elapsed")
            .await
        {
            Ok(_) => queued += 1,
            Err(e) => {
                tracing::warn!(error = %e, project = %d.project_id.as_uuid(), "retention: could not queue deletion")
            }
        }
    }
    Ok(queued)
}

/// Erase organisations whose deletion grace period is over (AM-1.8): every
/// project first, then the organisation's remaining rows. Returns how many
/// organisations were erased. A failure leaves the organisation due, so the
/// next sweep retries.
pub async fn erase_due_tenants(
    db: &rdl_db::Db,
    storage: &Storage,
    lake: &Option<Lake>,
) -> Result<usize, rdl_db::DbError> {
    let mut done = 0;
    for d in db.tenants_due_for_erasure(10).await? {
        let Some(admin) = d.admin_id else {
            tracing::warn!(tenant = %d.tenant_id.as_uuid(), "erasure: no admin to act as");
            continue;
        };
        let scope = rdl_core::TenantScope {
            tenant_id: d.tenant_id,
            actor: admin,
            role: rdl_core::Role::TenantAdmin,
        };
        let mut ok = true;
        for p in db.erasure_project_ids(&scope).await? {
            if let Err(e) = erase_project(db, &scope, p, storage, lake).await {
                tracing::warn!(error = ?e, project = %p.as_uuid(), "erasure: project not erased");
                ok = false;
                break;
            }
        }
        if ok {
            let n = db.erase_tenant_rows(d.tenant_id).await?;
            tracing::info!(tenant = %d.tenant_id.as_uuid(), rows = n, "organisation erased");
            done += 1;
        }
    }
    Ok(done)
}
