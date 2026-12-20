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

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct OwnerRequest {
    pub user_id: Uuid,
    pub email: Option<String>,
    pub proposed_by_email: Option<String>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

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
    /// An owner can change single sign-on, SCIM and ownership, and request deletion (AM-2).
    pub is_owner: bool,
    /// When this access ends, if it is time-boxed (AM-2.4).
    pub valid_until: Option<DateTime<Utc>>,
    /// An external collaborator whose access always ends (AM-5.3).
    pub is_guest: bool,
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
        "SELECT m.user_id, u.email, u.display_name, m.role, m.source, m.created_at AS joined_at, m.is_owner, m.valid_until, m.is_guest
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
        if current.2 && role != Role::TenantAdmin {
            return Err(DbError::Conflict(
                "An owner must give up ownership before changing role.".into(),
            ));
        }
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
        if current.2 {
            return Err(DbError::Conflict(
                "An owner must give up ownership before being removed.".into(),
            ));
        }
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

    /// Remove a member and hand their projects to `transfer_to` (AM-5.4).
    /// Every project the member owns gets the new owner first; with none
    /// named, a member who still owns projects cannot be offboarded. Returns
    /// the number of projects handed over.
    pub async fn offboard_member(
        &self,
        scope: &TenantScope,
        user_id: Uuid,
        transfer_to: Option<Uuid>,
    ) -> DbResult<usize> {
        let mut tx = self.tenant_tx(scope).await?;
        let current = lock_member_and_admins(&mut tx, scope, user_id).await?;
        if current.2 {
            return Err(DbError::Conflict(
                "An owner must give up ownership before being offboarded.".into(),
            ));
        }
        if current.0 == Role::TenantAdmin.as_str() && current.1 <= 1 {
            return Err(DbError::Conflict(
                "An organisation needs at least one admin. Make someone else an admin first."
                    .into(),
            ));
        }
        let owned: Vec<Uuid> = sqlx::query_scalar(
            "SELECT project_id FROM project_members
              WHERE tenant_id = $1 AND user_id = $2 AND role = 'project_owner'",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(user_id)
        .fetch_all(&mut *tx)
        .await?;
        if !owned.is_empty() {
            let to = transfer_to.ok_or_else(|| {
                DbError::Conflict(format!(
                    "This member owns {} project(s); choose who takes them over.",
                    owned.len()
                ))
            })?;
            if to == user_id {
                return Err(DbError::Invalid("transfer_to must be someone else".into()));
            }
            let ok: Option<(Uuid,)> = sqlx::query_as(
                "SELECT user_id FROM memberships WHERE tenant_id = $1 AND user_id = $2
                   AND (valid_until IS NULL OR valid_until > now()) AND NOT is_guest",
            )
            .bind(scope.tenant_id.as_uuid())
            .bind(to)
            .fetch_optional(&mut *tx)
            .await?;
            if ok.is_none() {
                return Err(DbError::Invalid(
                    "transfer_to must be a current, non-guest member".into(),
                ));
            }
            for p in &owned {
                sqlx::query(
                    "INSERT INTO project_members (tenant_id, project_id, user_id, role, added_by)
                     VALUES ($1, $2, $3, 'project_owner', $4)
                     ON CONFLICT (tenant_id, project_id, user_id) DO UPDATE SET role = 'project_owner'",
                )
                .bind(scope.tenant_id.as_uuid())
                .bind(p)
                .bind(to)
                .bind(scope.actor.as_uuid())
                .execute(&mut *tx)
                .await?;
            }
        }
        sqlx::query("DELETE FROM memberships WHERE tenant_id = $1 AND user_id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        let ev = AuditEvent::success("membership.offboard", "user", user_id).with_metadata(
            serde_json::json!({ "role": current.0, "projects_transferred": owned.len(), "transfer_to": transfer_to }),
        );
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(owned.len())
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

impl Db {
    /// Whether the actor is an owner of the organisation in scope (and not expired).
    pub async fn is_tenant_owner(&self, scope: &TenantScope) -> DbResult<bool> {
        let mut tx = self.tenant_tx(scope).await?;
        let o: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM memberships WHERE tenant_id = $1 AND user_id = $2
                              AND is_owner AND (valid_until IS NULL OR valid_until > now()))",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(scope.actor.as_uuid())
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(o)
    }

    /// Give or take ownership (AM-2.1, AM-2.2). The caller must be an owner (checked by the API).
    /// Only admins can be owners, an owner never has an end date, and the last
    /// owner can not give up ownership: hand it to someone else first.
    async fn apply_owner(
        &self,
        scope: &TenantScope,
        user_id: Uuid,
        owner: bool,
    ) -> DbResult<TenantMember> {
        let mut tx = self.tenant_tx(scope).await?;
        let owners: Vec<Uuid> = sqlx::query_scalar(
            "SELECT user_id FROM memberships WHERE tenant_id = $1 AND is_owner FOR UPDATE",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        let cur: Option<(String, bool)> = sqlx::query_as(
            "SELECT role, is_owner FROM memberships WHERE tenant_id = $1 AND user_id = $2 FOR UPDATE",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
        let (role, is_owner) = cur.ok_or(DbError::NotFound)?;
        if owner && role != Role::TenantAdmin.as_str() {
            return Err(DbError::Conflict(
                "Only admins can be owners. Make them an admin first.".into(),
            ));
        }
        if !owner && is_owner && owners.len() <= 1 {
            return Err(DbError::Conflict(
                "An organisation needs at least one owner. Make someone else an owner first."
                    .into(),
            ));
        }
        sqlx::query(
            "UPDATE memberships SET is_owner = $3, valid_until = CASE WHEN $3 THEN NULL ELSE valid_until END,
                    source = CASE WHEN $3 THEN 'manual' ELSE source END
              WHERE tenant_id = $1 AND user_id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(user_id)
        .bind(owner)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("membership.owner", "user", user_id)
            .with_metadata(serde_json::json!({ "owner": owner }));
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

    /// Make someone an owner, or stop them being one. With two or more owners,
    /// making an owner is only a request until another owner confirms it (S2).
    /// Returns the member and whether the change is still pending.
    pub async fn set_member_owner(
        &self,
        scope: &TenantScope,
        user_id: Uuid,
        owner: bool,
    ) -> DbResult<(TenantMember, bool)> {
        if !owner {
            return Ok((self.apply_owner(scope, user_id, false).await?, false));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let owners: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM memberships WHERE tenant_id = $1 AND is_owner",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_one(&mut *tx)
        .await?;
        if owners < 2 {
            tx.commit().await?;
            return Ok((self.apply_owner(scope, user_id, true).await?, false));
        }
        let role: Option<(String, bool)> = sqlx::query_as(
            "SELECT role, is_owner FROM memberships WHERE tenant_id = $1 AND user_id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
        let (role, already) = role.ok_or(DbError::NotFound)?;
        if role != Role::TenantAdmin.as_str() {
            return Err(DbError::Conflict(
                "Only admins can be owners. Make them an admin first.".into(),
            ));
        }
        if !already {
            sqlx::query(
                "INSERT INTO owner_requests (tenant_id, user_id, proposed_by) VALUES ($1, $2, $3)
                 ON CONFLICT (tenant_id, user_id) DO UPDATE SET proposed_by = $3, created_at = now()",
            )
            .bind(scope.tenant_id.as_uuid())
            .bind(user_id)
            .bind(scope.actor.as_uuid())
            .execute(&mut *tx)
            .await?;
            let ev = AuditEvent::success("membership.owner_requested", "user", user_id);
            audit::record(
                &mut tx,
                scope.tenant_id.as_uuid(),
                scope.actor.as_uuid(),
                &ev,
            )
            .await?;
        }
        let m: TenantMember = sqlx::query_as(concat!(select_member!(), " AND m.user_id = $2"))
            .bind(scope.tenant_id.as_uuid())
            .bind(user_id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok((m, !already))
    }

    /// Open owner requests that have not lapsed.
    pub async fn list_owner_requests(&self, scope: &TenantScope) -> DbResult<Vec<OwnerRequest>> {
        let mut tx = self.tenant_tx(scope).await?;
        let r = sqlx::query_as(
            "SELECT r.user_id, u.email, p.email AS proposed_by_email, r.created_at,
                    r.created_at + interval '7 days' AS expires_at
               FROM owner_requests r JOIN users u ON u.id = r.user_id JOIN users p ON p.id = r.proposed_by
              WHERE r.tenant_id = $1 AND r.created_at > now() - interval '7 days' ORDER BY r.created_at",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(r)
    }

    /// A second owner confirms. The proposer cannot confirm their own request.
    pub async fn confirm_owner_request(
        &self,
        scope: &TenantScope,
        user_id: Uuid,
    ) -> DbResult<TenantMember> {
        let mut tx = self.tenant_tx(scope).await?;
        let req: Option<(Uuid,)> = sqlx::query_as(
            "SELECT proposed_by FROM owner_requests WHERE tenant_id = $1 AND user_id = $2
               AND created_at > now() - interval '7 days' FOR UPDATE",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(user_id)
        .fetch_optional(&mut *tx)
        .await?;
        let (proposer,) = req.ok_or(DbError::NotFound)?;
        if proposer == scope.actor.as_uuid() {
            return Err(DbError::Conflict(
                "Another owner has to confirm this request.".into(),
            ));
        }
        sqlx::query("DELETE FROM owner_requests WHERE tenant_id = $1 AND user_id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(user_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.apply_owner(scope, user_id, true).await
    }

    pub async fn cancel_owner_request(&self, scope: &TenantScope, user_id: Uuid) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query("DELETE FROM owner_requests WHERE tenant_id = $1 AND user_id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(user_id)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("membership.owner_request_cancelled", "user", user_id);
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

    /// Set or clear (`None`) when a member's access ends (AM-2.4). Owners never expire.
    pub async fn set_member_expiry(
        &self,
        scope: &TenantScope,
        user_id: Uuid,
        valid_until: Option<DateTime<Utc>>,
    ) -> DbResult<TenantMember> {
        if valid_until.is_some_and(|v| v <= Utc::now()) {
            return Err(DbError::Invalid("valid_until".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let current = lock_member_and_admins(&mut tx, scope, user_id).await?;
        if current.2 && valid_until.is_some() {
            return Err(DbError::Conflict(
                "An owner's access does not expire. Give up ownership first.".into(),
            ));
        }
        if valid_until.is_some() && current.0 == Role::TenantAdmin.as_str() && current.1 <= 1 {
            return Err(DbError::Conflict(
                "An organisation needs at least one admin whose access does not expire.".into(),
            ));
        }
        sqlx::query(
            "UPDATE memberships SET valid_until = $3 WHERE tenant_id = $1 AND user_id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(user_id)
        .bind(valid_until)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("membership.expiry", "user", user_id)
            .with_metadata(serde_json::json!({ "set": valid_until.is_some() }));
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

    /// An owner asks the platform to delete the organisation (AM-2.1). The
    /// operator decides; the request shows in both audit logs.
    pub async fn request_tenant_deletion(&self, scope: &TenantScope) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query("SELECT tenant_request_deletion($1)")
            .bind(scope.tenant_id.as_uuid())
            .execute(&mut *tx)
            .await
            .map_err(|e| match &e {
                sqlx::Error::Database(d) if d.code().as_deref() == Some("55P03") => {
                    DbError::Conflict("is not active".into())
                }
                _ => DbError::from_sqlx(e),
            })?;
        tx.commit().await?;
        Ok(())
    }

    /// Remove memberships whose end date has passed (worker, AM-2.4).
    pub async fn expire_memberships(&self) -> DbResult<i32> {
        Ok(sqlx::query_scalar("SELECT expire_memberships()")
            .fetch_one(self.pool())
            .await?)
    }
}

/// Lock the tenant's admin rows (so two admins cannot demote each other at once)
/// and return the target's current role and the number of admins.
async fn lock_member_and_admins(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    scope: &TenantScope,
    user_id: Uuid,
) -> DbResult<(String, usize, bool)> {
    let admins: Vec<Uuid> = sqlx::query_scalar(
        "SELECT user_id FROM memberships WHERE tenant_id = $1 AND role = 'tenant_admin' FOR UPDATE",
    )
    .bind(scope.tenant_id.as_uuid())
    .fetch_all(&mut **tx)
    .await?;
    let row: Option<(String, bool)> = sqlx::query_as(
        "SELECT role, is_owner FROM memberships WHERE tenant_id = $1 AND user_id = $2 FOR UPDATE",
    )
    .bind(scope.tenant_id.as_uuid())
    .bind(user_id)
    .fetch_optional(&mut **tx)
    .await?;
    let (role, owner) = row.ok_or(DbError::NotFound)?;
    Ok((role, admins.len(), owner))
}
