//! On-premises connector agents (EN-1.4, TD-064). An agent runs inside an
//! institution's network with the database credentials, and only calls out:
//! it reports the tables each of its sources can read, and pulls export tasks
//! that imports through it queue. Tokens are stored as SHA-256 only.

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::TenantScope;
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// Agents per organisation.
pub const MAX_AGENTS: i64 = 20;
/// A claimed export that has not finished after this long is failed.
pub const RUNNING_HOURS: i32 = 6;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ConnectionAgent {
    pub id: Uuid,
    pub name: String,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    /// Last time the agent called in; `None` = never.
    pub last_seen_at: Option<DateTime<Utc>>,
    /// The version the agent reported.
    pub version: Option<String>,
}

/// Who an agent token belongs to.
#[derive(Debug, Clone, Copy)]
pub struct AgentOwner {
    pub tenant_id: Uuid,
    pub agent_id: Uuid,
    pub created_by: Uuid,
}

/// An export queued for an agent.
#[derive(Debug, Clone)]
pub struct NewAgentTask {
    pub agent_id: Uuid,
    pub connection_id: Uuid,
    pub import_id: Uuid,
    pub target_table: Option<Uuid>,
    pub request: serde_json::Value,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct AgentTask {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub agent_id: Uuid,
    pub connection_id: Uuid,
    pub import_id: Uuid,
    pub actor: Uuid,
    pub target_table: Option<Uuid>,
    pub request: serde_json::Value,
    pub status: String,
}

pub fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

impl Db {
    pub async fn list_agents(&self, scope: &TenantScope) -> DbResult<Vec<ConnectionAgent>> {
        let mut tx = self.tenant_tx(scope).await?;
        let rows = sqlx::query_as::<_, ConnectionAgent>(
            "SELECT id, name, created_by, created_at, last_seen_at, version FROM connection_agents
              WHERE tenant_id = $1 ORDER BY name",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    pub async fn get_agent(&self, scope: &TenantScope, id: Uuid) -> DbResult<ConnectionAgent> {
        let mut tx = self.tenant_tx(scope).await?;
        let a = sqlx::query_as::<_, ConnectionAgent>(
            "SELECT id, name, created_by, created_at, last_seen_at, version FROM connection_agents
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        tx.commit().await?;
        Ok(a)
    }

    /// Store a new agent with its token's hash (the caller shows the token once). Audited.
    pub async fn create_agent(
        &self,
        scope: &TenantScope,
        name: &str,
        token: &str,
    ) -> DbResult<ConnectionAgent> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(DbError::Invalid("name".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let n: i64 =
            sqlx::query_scalar("SELECT count(*) FROM connection_agents WHERE tenant_id = $1")
                .bind(scope.tenant_id.as_uuid())
                .fetch_one(&mut *tx)
                .await?;
        if n >= MAX_AGENTS {
            return Err(DbError::Conflict(format!(
                "An organisation can have at most {MAX_AGENTS} agents."
            )));
        }
        let row = sqlx::query_as::<_, ConnectionAgent>(
            "INSERT INTO connection_agents (id, tenant_id, name, token_sha256, created_by) VALUES ($1, $2, $3, $4, $5)
             RETURNING id, name, created_by, created_at, last_seen_at, version",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(name)
        .bind(token_hash(token))
        .bind(scope.actor.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match DbError::from_sqlx(e) {
            DbError::Conflict(_) => DbError::Conflict("An agent with this name already exists.".into()),
            other => other,
        })?;
        let ev = AuditEvent::success("agent.create", "connection_agent", row.id)
            .with_metadata(serde_json::json!({ "name": name }));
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

    /// Delete an agent; refused while connections still go through it. Audited.
    pub async fn delete_agent(&self, scope: &TenantScope, id: Uuid) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let used: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM data_connections WHERE tenant_id = $1 AND agent_id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if used > 0 {
            return Err(DbError::Conflict(format!(
                "{used} connection(s) go through this agent. Delete them or move them to another agent first."
            )));
        }
        let n = sqlx::query("DELETE FROM connection_agents WHERE tenant_id = $1 AND id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &AuditEvent::success("agent.delete", "connection_agent", id),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// The agent a token belongs to (recording the contact), or `None`.
    pub async fn agent_token_owner(
        &self,
        token: &str,
        version: &str,
    ) -> DbResult<Option<AgentOwner>> {
        let row: Option<(Uuid, Uuid, Uuid)> =
            sqlx::query_as("SELECT tenant_id, agent_id, created_by FROM app_agent_token($1, $2)")
                .bind(token_hash(token))
                .bind(version)
                .fetch_optional(self.pool())
                .await?;
        Ok(row.map(|(tenant_id, agent_id, created_by)| AgentOwner {
            tenant_id,
            agent_id,
            created_by,
        }))
    }

    /// Store the tables an agent reported for its sources, matched to this
    /// agent's connections by name. Returns the names that matched.
    pub async fn publish_agent_tables(
        &self,
        scope: &TenantScope,
        agent: Uuid,
        sources: &[(String, serde_json::Value)],
    ) -> DbResult<Vec<String>> {
        let mut tx = self.tenant_tx(scope).await?;
        let mut matched = Vec::new();
        for (name, tables) in sources {
            let n = sqlx::query(
                "UPDATE data_connections SET agent_tables = $4, agent_tables_at = now()
                  WHERE tenant_id = $1 AND agent_id = $2 AND name = $3",
            )
            .bind(scope.tenant_id.as_uuid())
            .bind(agent)
            .bind(name)
            .bind(tables)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from_sqlx)?
            .rows_affected();
            if n > 0 {
                matched.push(name.clone());
            }
        }
        tx.commit().await?;
        Ok(matched)
    }

    /// Queue an export for an agent, as the import's runner (`scope.actor`).
    pub async fn queue_agent_task(&self, scope: &TenantScope, t: &NewAgentTask) -> DbResult<Uuid> {
        let mut tx = self.tenant_tx(scope).await?;
        let id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO agent_tasks (id, tenant_id, agent_id, connection_id, import_id, actor, target_table, request)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(id)
        .bind(scope.tenant_id.as_uuid())
        .bind(t.agent_id)
        .bind(t.connection_id)
        .bind(t.import_id)
        .bind(scope.actor.as_uuid())
        .bind(t.target_table)
        .bind(&t.request)
        .execute(&mut *tx)
        .await
        .map_err(|e| match DbError::from_sqlx(e) {
            DbError::Conflict(_) => DbError::Conflict("The agent is still working on the previous run of this import.".into()),
            other => other,
        })?;
        tx.commit().await?;
        Ok(id)
    }

    /// The oldest queued task for this agent, now marked running, with the
    /// name of the source (connection) it reads.
    pub async fn claim_agent_task(
        &self,
        scope: &TenantScope,
        agent: Uuid,
    ) -> DbResult<Option<(AgentTask, String, String)>> {
        let mut tx = self.tenant_tx(scope).await?;
        let task = sqlx::query_as::<_, AgentTask>(
            "UPDATE agent_tasks SET status = 'running', claimed_at = now()
              WHERE id = (SELECT id FROM agent_tasks WHERE tenant_id = $1 AND agent_id = $2 AND status = 'queued'
                           ORDER BY created_at FOR UPDATE SKIP LOCKED LIMIT 1)
             RETURNING id, tenant_id, agent_id, connection_id, import_id, actor, target_table, request, status",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(agent)
        .fetch_optional(&mut *tx)
        .await?;
        let out = match task {
            None => None,
            Some(t) => {
                let (name, kind): (String, String) = sqlx::query_as(
                    "SELECT name, kind FROM data_connections WHERE tenant_id = $1 AND id = $2",
                )
                .bind(scope.tenant_id.as_uuid())
                .bind(t.connection_id)
                .fetch_one(&mut *tx)
                .await?;
                Some((t, name, kind))
            }
        };
        tx.commit().await?;
        Ok(out)
    }

    /// A task this agent is running, or NotFound.
    pub async fn running_agent_task(
        &self,
        scope: &TenantScope,
        agent: Uuid,
        id: Uuid,
    ) -> DbResult<AgentTask> {
        let mut tx = self.tenant_tx(scope).await?;
        let t = sqlx::query_as::<_, AgentTask>(
            "SELECT id, tenant_id, agent_id, connection_id, import_id, actor, target_table, request, status
               FROM agent_tasks WHERE tenant_id = $1 AND agent_id = $2 AND id = $3 AND status = 'running'",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(agent)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        tx.commit().await?;
        Ok(t)
    }

    /// A task of this organisation, by id (for the worker that finishes it).
    pub async fn get_agent_task(&self, scope: &TenantScope, id: Uuid) -> DbResult<AgentTask> {
        let mut tx = self.tenant_tx(scope).await?;
        let t = sqlx::query_as::<_, AgentTask>(
            "SELECT id, tenant_id, agent_id, connection_id, import_id, actor, target_table, request, status
               FROM agent_tasks WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        tx.commit().await?;
        Ok(t)
    }

    /// Close a running task: done, or failed with a reason. `false` if it was
    /// no longer running (expired, or closed already).
    pub async fn close_agent_task(
        &self,
        scope: &TenantScope,
        id: Uuid,
        error: Option<&str>,
    ) -> DbResult<bool> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "UPDATE agent_tasks SET status = CASE WHEN $3::text IS NULL THEN 'done' ELSE 'failed' END,
                    error = $3, finished_at = now()
              WHERE tenant_id = $1 AND id = $2 AND status = 'running'",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(error.map(|e| e.chars().take(1000).collect::<String>()))
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(n == 1)
    }

    /// Fail tasks no agent finished (see the migration), across tenants.
    pub async fn expire_agent_tasks(&self) -> DbResult<i32> {
        Ok(sqlx::query_scalar("SELECT app_expire_agent_tasks($1)")
            .bind(RUNNING_HOURS)
            .fetch_one(self.pool())
            .await?)
    }
}
