//! Support break-glass (AM-5.1, TD-081). Off unless an owner turns it on.
//! Platform support staff request access with a reason; an owner approves each
//! request, which creates a time-boxed read-only membership (source `support`)
//! that shows in the member list and can be revoked at once.

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{TenantScope, UserId};
use serde::Serialize;
use uuid::Uuid;

/// A request as the organisation's owners see it. `status` is `pending`,
/// `approved`, `denied`, `revoked` or `expired` (approved, window over).
#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SupportRequest {
    pub id: Uuid,
    pub requested_by: Uuid,
    pub requester_email: Option<String>,
    pub reason: String,
    pub minutes: i32,
    pub status: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
}

/// A request as the platform staff member who made it sees it.
#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MySupportRequest {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub tenant_name: String,
    pub status: String,
    pub reason: String,
    pub minutes: i32,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
}

/// What an owner can do with a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SupportDecision {
    Approve,
    Deny,
    Revoke,
}

fn plat(e: sqlx::Error) -> DbError {
    if let sqlx::Error::Database(db) = &e {
        match db.code().as_deref() {
            Some("42501") => return DbError::Forbidden,
            Some("22023") => return DbError::Invalid(db.message().to_string()),
            Some("P0002") => return DbError::NotFound,
            Some("55P03") | Some("23505") => {
                return DbError::Conflict(
                    "an open request or a membership already exists for this person".into(),
                );
            }
            _ => {}
        }
    }
    DbError::from_sqlx(e)
}

impl Db {
    pub async fn support_access_enabled(&self, scope: &TenantScope) -> DbResult<bool> {
        let mut tx = self.tenant_tx(scope).await?;
        let on: bool = sqlx::query_scalar("SELECT support_access FROM tenants WHERE id = $1")
            .bind(scope.tenant_id.as_uuid())
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(on)
    }

    /// Switch support access on or off. Switching off also revokes open grants.
    pub async fn set_support_access(&self, scope: &TenantScope, enabled: bool) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query("UPDATE tenants SET support_access = $2 WHERE id = $1")
            .bind(scope.tenant_id.as_uuid())
            .bind(enabled)
            .execute(&mut *tx)
            .await?;
        let mut revoked = 0;
        if !enabled {
            sqlx::query("DELETE FROM memberships WHERE tenant_id = $1 AND source = 'support'")
                .bind(scope.tenant_id.as_uuid())
                .execute(&mut *tx)
                .await?;
            revoked = sqlx::query(
                "UPDATE support_access_requests SET status = 'revoked', decided_by = $2, decided_at = now()
                  WHERE tenant_id = $1 AND status IN ('pending', 'approved')",
            )
            .bind(scope.tenant_id.as_uuid())
            .bind(scope.actor.as_uuid())
            .execute(&mut *tx)
            .await?
            .rows_affected();
        }
        let ev = AuditEvent::success("tenant.support_access", "tenant", scope.tenant_id.as_uuid())
            .with_metadata(serde_json::json!({ "enabled": enabled, "revoked": revoked }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn list_support_requests(
        &self,
        scope: &TenantScope,
    ) -> DbResult<Vec<SupportRequest>> {
        let mut tx = self.tenant_tx(scope).await?;
        let rows = sqlx::query_as(
            "SELECT r.id, r.requested_by, u.email AS requester_email, r.reason, r.minutes,
                    CASE WHEN r.status = 'approved' AND r.expires_at <= now() THEN 'expired' ELSE r.status END AS status,
                    r.created_at, r.expires_at
               FROM support_access_requests r JOIN users u ON u.id = r.requested_by
              WHERE r.tenant_id = $1 ORDER BY r.created_at DESC LIMIT 100",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    /// Approve, deny or revoke a request (the caller must be an owner).
    pub async fn decide_support_request(
        &self,
        scope: &TenantScope,
        id: Uuid,
        decision: SupportDecision,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let row: Option<(Uuid, String, i32)> = sqlx::query_as(
            "SELECT requested_by, status, minutes FROM support_access_requests
              WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let (who, status, minutes) = row.ok_or(DbError::NotFound)?;
        let (action, new_status) = match (decision, status.as_str()) {
            (SupportDecision::Approve, "pending") => ("support.approve", "approved"),
            (SupportDecision::Deny, "pending") => ("support.deny", "denied"),
            (SupportDecision::Revoke, "approved") => ("support.revoke", "revoked"),
            _ => return Err(DbError::Conflict(format!("the request is {status}"))),
        };
        if decision == SupportDecision::Approve {
            let on: bool = sqlx::query_scalar("SELECT support_access FROM tenants WHERE id = $1")
                .bind(scope.tenant_id.as_uuid())
                .fetch_one(&mut *tx)
                .await?;
            if !on {
                return Err(DbError::Conflict("support access is switched off".into()));
            }
            sqlx::query(
                "INSERT INTO memberships (tenant_id, user_id, role, source, valid_until)
                 VALUES ($1, $2, 'read_only', 'support', now() + make_interval(mins => $3))",
            )
            .bind(scope.tenant_id.as_uuid())
            .bind(who)
            .bind(minutes)
            .execute(&mut *tx)
            .await
            .map_err(plat)?;
        } else if decision == SupportDecision::Revoke {
            sqlx::query(
                "DELETE FROM memberships WHERE tenant_id = $1 AND user_id = $2 AND source = 'support'",
            )
            .bind(scope.tenant_id.as_uuid())
            .bind(who)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "UPDATE support_access_requests SET status = $3, decided_by = $4, decided_at = now(),
                    expires_at = CASE WHEN $3 = 'approved' THEN now() + make_interval(mins => minutes) ELSE expires_at END
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(new_status)
        .bind(scope.actor.as_uuid())
        .execute(&mut *tx)
        .await?;
        let ev = AuditEvent::success(action, "support_request", id)
            .with_metadata(serde_json::json!({ "support_user": who, "minutes": minutes }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Platform support staff: ask for access to an organisation.
    pub async fn platform_support_request(
        &self,
        user: UserId,
        tenant: Uuid,
        reason: &str,
        minutes: i32,
    ) -> DbResult<Uuid> {
        let mut tx = self.user_tx(user).await?;
        let id = sqlx::query_scalar("SELECT platform_support_request($1, $2, $3)")
            .bind(tenant)
            .bind(reason.trim())
            .bind(minutes)
            .fetch_one(&mut *tx)
            .await
            .map_err(plat)?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn platform_support_mine(&self, user: UserId) -> DbResult<Vec<MySupportRequest>> {
        let mut tx = self.user_tx(user).await?;
        let rows = sqlx::query_as(
            "SELECT id, tenant_id, tenant_name,
                    CASE WHEN status = 'approved' AND expires_at <= now() THEN 'expired' ELSE status END AS status,
                    reason, minutes, created_at, expires_at FROM platform_support_mine()",
        )
        .fetch_all(&mut *tx)
        .await
        .map_err(plat)?;
        tx.commit().await?;
        Ok(rows)
    }
}
