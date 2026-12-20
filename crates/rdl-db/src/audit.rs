//! Audit trail. Events are written in the SAME transaction as the change they
//! describe, so a committed change always has its audit record and a rolled
//! back change never does. Metadata must stay minimal: ids, roles, counts —
//! never titles, data values, tokens or uploaded content (doc 04 §5, §9).

use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::TenantScope;
use serde::Serialize;
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

tokio::task_local! {
    static REQUEST_ID: String;
}

/// Run `fut` with a request id that tenant transactions attach to audit rows.
pub async fn with_request_id<F: std::future::Future>(id: String, fut: F) -> F::Output {
    REQUEST_ID.scope(id, fut).await
}

pub(crate) fn current_request_id() -> Option<String> {
    REQUEST_ID.try_with(|r| r.clone()).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Success,
    Denied,
    Failure,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Success => "success",
            Outcome::Denied => "denied",
            Outcome::Failure => "failure",
        }
    }
}

/// An event to record. `action` is `<area>.<verb>`, e.g. `project.create`.
#[derive(Debug, Clone)]
pub struct AuditEvent {
    pub action: &'static str,
    pub resource_type: &'static str,
    pub resource_id: Option<Uuid>,
    pub outcome: Outcome,
    pub metadata: serde_json::Value,
}

impl AuditEvent {
    pub fn success(action: &'static str, resource_type: &'static str, resource_id: Uuid) -> Self {
        Self {
            action,
            resource_type,
            resource_id: Some(resource_id),
            outcome: Outcome::Success,
            metadata: serde_json::json!({}),
        }
    }

    pub fn failure(action: &'static str, resource_type: &'static str, resource_id: Uuid) -> Self {
        Self {
            outcome: Outcome::Failure,
            ..Self::success(action, resource_type, resource_id)
        }
    }

    pub fn with_metadata(mut self, metadata: serde_json::Value) -> Self {
        self.metadata = metadata;
        self
    }
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AuditRecord {
    pub id: Uuid,
    pub tenant_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub actor_id: Option<Uuid>,
    pub action: String,
    pub resource_type: String,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub resource_id: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(value_type = Outcome))]
    pub outcome: String,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub request_id: Option<String>,
    #[cfg_attr(feature = "openapi", schema(value_type = std::collections::HashMap<String, serde_json::Value>))]
    pub metadata: serde_json::Value,
    pub occurred_at: DateTime<Utc>,
}

/// Insert an audit row inside an existing tenant-scoped transaction.
pub(crate) async fn record(
    tx: &mut Transaction<'static, Postgres>,
    tenant_id: Uuid,
    actor_id: Uuid,
    ev: &AuditEvent,
) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO audit_events (id, tenant_id, actor_id, action, resource_type, resource_id, outcome, metadata)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(Uuid::now_v7())
    .bind(tenant_id)
    .bind(actor_id)
    .bind(ev.action)
    .bind(ev.resource_type)
    .bind(ev.resource_id)
    .bind(ev.outcome.as_str())
    .bind(&ev.metadata)
    .execute(&mut **tx)
    .await
    .map_err(DbError::from_sqlx)?;
    Ok(())
}

impl Db {
    /// Record a standalone event (e.g. a denied action) in its own transaction.
    pub async fn record_audit(&self, scope: &TenantScope, ev: AuditEvent) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Newest-first page of the tenant's audit log. `before` is an exclusive
    /// (occurred_at, id) cursor taken from the last row of the previous page.
    pub async fn list_audit(
        &self,
        scope: &TenantScope,
        limit: i64,
        before: Option<(DateTime<Utc>, Uuid)>,
    ) -> DbResult<Vec<AuditRecord>> {
        let limit = limit.clamp(1, 500);
        let mut tx = self.tenant_tx(scope).await?;
        let rows = match before {
            Some((ts, id)) => {
                sqlx::query_as::<_, AuditRecord>(
                    "SELECT * FROM audit_events WHERE tenant_id = $1 AND (occurred_at, id) < ($2, $3)
                     ORDER BY occurred_at DESC, id DESC LIMIT $4",
                )
                .bind(scope.tenant_id.as_uuid())
                .bind(ts)
                .bind(id)
                .bind(limit)
                .fetch_all(&mut *tx)
                .await?
            }
            None => {
                sqlx::query_as::<_, AuditRecord>(
                    "SELECT * FROM audit_events WHERE tenant_id = $1 ORDER BY occurred_at DESC, id DESC LIMIT $2",
                )
                .bind(scope.tenant_id.as_uuid())
                .bind(limit)
                .fetch_all(&mut *tx)
                .await?
            }
        };
        tx.commit().await?;
        Ok(rows)
    }
}

/// An audit event with its place in the tamper-evidence chain (AM-5.5).
#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ChainedAuditRecord {
    pub id: Uuid,
    pub tenant_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub actor_id: Option<Uuid>,
    pub action: String,
    pub resource_type: String,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub resource_id: Option<Uuid>,
    pub outcome: String,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub request_id: Option<String>,
    #[cfg_attr(feature = "openapi", schema(value_type = std::collections::HashMap<String, serde_json::Value>))]
    pub metadata: serde_json::Value,
    pub occurred_at: DateTime<Utc>,
    /// Position in the organisation's chain, starting at 1.
    pub seq: i64,
    /// Lower-case hex of the previous event's hash (`00` for the first).
    pub prev_hash: String,
    /// Lower-case hex of `sha256(prev_hash || canonical event)`.
    pub row_hash: String,
}

impl Db {
    /// Up to `limit` events after position `after_seq`, oldest first, with their hashes.
    pub async fn audit_export(
        &self,
        scope: &TenantScope,
        after_seq: i64,
        limit: i64,
    ) -> DbResult<Vec<ChainedAuditRecord>> {
        let mut tx = self.tenant_tx(scope).await?;
        let rows = sqlx::query_as::<_, ChainedAuditRecord>(
            "SELECT id, tenant_id, actor_id, action, resource_type, resource_id, outcome, request_id,
                    metadata, occurred_at, seq, encode(prev_hash, 'hex') AS prev_hash,
                    encode(row_hash, 'hex') AS row_hash
               FROM audit_events WHERE tenant_id = $1 AND seq > $2 ORDER BY seq LIMIT $3",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(after_seq.max(0))
        .bind(limit.clamp(1, 1000))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    /// Recompute the organisation's chain. `None` when intact, else the first
    /// position that does not match.
    pub async fn audit_verify(&self, scope: &TenantScope) -> DbResult<Option<i64>> {
        let mut tx = self.tenant_tx(scope).await?;
        let broken: Option<i64> = sqlx::query_scalar("SELECT audit_chain_verify()")
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(broken)
    }
}
