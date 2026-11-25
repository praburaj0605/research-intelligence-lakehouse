//! Platform security log (KI-013). Write-only for the application.

use crate::{Db, DbError, DbResult};
use rdl_core::{TenantId, UserId};
use uuid::Uuid;

impl Db {
    /// Record a security event that cannot go into any tenant's audit log,
    /// e.g. a non-member probing another tenant. Carries the request id.
    pub async fn record_security_event(
        &self,
        kind: &str,
        actor: Option<UserId>,
        target_tenant: Option<TenantId>,
        action: &str,
        metadata: serde_json::Value,
    ) -> DbResult<()> {
        let mut tx = self.pool().begin().await?;
        crate::set_context(&mut tx, None, actor.map(|a| a.as_uuid())).await?;
        // No RETURNING: the app role has INSERT but deliberately no SELECT.
        sqlx::query(
            "INSERT INTO security_events (id, kind, actor_id, target_tenant_id, action, metadata)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(Uuid::now_v7())
        .bind(kind)
        .bind(actor.map(|a| a.as_uuid()))
        .bind(target_tenant.map(|t| t.as_uuid()))
        .bind(action)
        .bind(metadata)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        tx.commit().await?;
        Ok(())
    }
}
