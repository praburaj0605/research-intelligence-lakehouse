//! Organisation members (TD-050): list, change role, remove, revoke invitations.
//! Admin-only (`membership.manage`). An organisation always keeps at least one
//! admin. Emails are personal data: they are shown to admins but never written
//! to the audit log.

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{Role, TenantScope};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TenantMember {
    pub user_id: Uuid,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub role: String,
    /// `manual` (created the organisation), `invitation` or `sso` (role mapping; may be changed back at sign-in).
    pub source: String,
    pub joined_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PendingInvitation {
    pub email: String,
    pub role: String,
    pub invited_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TenantMembers {
    pub members: Vec<TenantMember>,
    pub invitations: Vec<PendingInvitation>,
}

macro_rules! select_member {
    () => {
        "SELECT m.user_id, u.email, u.display_name, m.role, m.source, m.created_at AS joined_at
           FROM memberships m JOIN users u ON u.id = m.user_id
          WHERE m.tenant_id = $1"
    };
}

impl Db {
    pub async fn list_tenant_members(&self, scope: &TenantScope) -> DbResult<TenantMembers> {
        let mut tx = self.tenant_tx(scope).await?;
        let members: Vec<TenantMember> =
            sqlx::query_as(concat!(select_member!(), " ORDER BY m.created_at, u.email"))
                .bind(scope.tenant_id.as_uuid())
                .fetch_all(&mut *tx)
                .await?;
        let invitations: Vec<PendingInvitation> = sqlx::query_as(
            "SELECT email, role, created_at AS invited_at, expires_at FROM invitations
              WHERE tenant_id = $1 AND accepted_at IS NULL AND expires_at > now()
              ORDER BY created_at",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(TenantMembers {
            members,
            invitations,
        })
    }

    /// Change a member's role. Refuses to leave the organisation without an admin.
    pub async fn set_tenant_member_role(
        &self,
        scope: &TenantScope,
        user_id: Uuid,
        role: Role,
    ) -> DbResult<TenantMember> {
        if role == Role::PlatformAdmin {
            return Err(DbError::Invalid("role".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let current = lock_member_and_admins(&mut tx, scope, user_id).await?;
        if current.0 == Role::TenantAdmin.as_str() && role != Role::TenantAdmin && current.1 <= 1 {
            return Err(DbError::Conflict(
                "An organisation needs at least one admin. Make someone else an admin first."
                    .into(),
            ));
        }
        sqlx::query("UPDATE memberships SET role = $3 WHERE tenant_id = $1 AND user_id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(user_id)
            .bind(role.as_str())
            .execute(&mut *tx)
            .await
            .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("membership.update", "user", user_id)
            .with_metadata(serde_json::json!({ "from": current.0, "role": role.as_str() }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        let m: TenantMember = sqlx::query_as(concat!(select_member!(), " AND m.user_id = $2"))
            .bind(scope.tenant_id.as_uuid())
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(m)
    }

    /// Remove a member. Refuses to remove the last admin.
    pub async fn remove_tenant_member(&self, scope: &TenantScope, user_id: Uuid) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let current = lock_member_and_admins(&mut tx, scope, user_id).await?;
        if current.0 == Role::TenantAdmin.as_str() && current.1 <= 1 {
            return Err(DbError::Conflict(
                "An organisation needs at least one admin. Make someone else an admin first."
                    .into(),
            ));
        }
        sqlx::query("DELETE FROM memberships WHERE tenant_id = $1 AND user_id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        let ev = AuditEvent::success("membership.remove", "user", user_id)
            .with_metadata(serde_json::json!({ "role": current.0 }));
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

    /// Withdraw a pending invitation (kept as history, marked expired).
    pub async fn revoke_invitation(&self, scope: &TenantScope, email: &str) -> DbResult<()> {
        let email = email.trim().to_lowercase();
        let mut tx = self.tenant_tx(scope).await?;
        let id: Option<Uuid> = sqlx::query_scalar(
            "UPDATE invitations SET expires_at = now()
              WHERE tenant_id = $1 AND email = $2 AND accepted_at IS NULL AND expires_at > now()
              RETURNING id",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(&email)
        .fetch_optional(&mut *tx)
        .await?;
        let id = id.ok_or(DbError::NotFound)?;
        let ev = AuditEvent::success("invitation.revoke", "invitation", id);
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
}

/// Lock the tenant's admin rows (so two admins cannot demote each other at once)
/// and return the target's current role and the number of admins.
async fn lock_member_and_admins(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: &TenantScope,
    user_id: Uuid,
) -> DbResult<(String, usize)> {
    let admins: Vec<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM memberships WHERE tenant_id = $1 AND role = 'tenant_admin' FOR UPDATE",
    )
    .bind(scope.tenant_id.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    let role: Option<String> = sqlx::query_scalar(
        "SELECT role FROM memberships WHERE tenant_id = $1 AND user_id = $2 FOR UPDATE",
    )
    .bind(scope.tenant_id.as_uuid())
    .bind(user_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok((role.ok_or(DbError::NotFound)?, admins.len()))
}
