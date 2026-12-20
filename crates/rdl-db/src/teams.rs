//! Teams (AM-3, TD-074): named sets of organisation members granted access to
//! projects together. A team is `local` (managed here) or `idp` (membership
//! mirrors a group claim at sign-in and is read-only here); the organisation's
//! `team_source` says which kinds may exist. Every change is audited.

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use uuid::Uuid;

/// Roles a team grant can carry. Ownership of a project stays personal.
pub const TEAM_GRANT_ROLES: [&str; 3] = ["researcher", "collaborator", "read_only"];

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Team {
    pub id: Uuid,
    pub name: String,
    /// `local` or `idp`.
    pub source: String,
    /// The identity-provider group an `idp` team mirrors.
    pub external_group: Option<String>,
    pub member_count: i64,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TeamMemberRow {
    pub user_id: Uuid,
    pub email: Option<String>,
    pub display_name: Option<String>,
    /// `manual` or `idp`.
    pub source: String,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TeamGrant {
    pub team_id: Uuid,
    pub team_name: String,
    pub project_id: Uuid,
    pub role: String,
}

impl Db {
    pub async fn team_source(&self, scope: &TenantScope) -> DbResult<String> {
        let mut tx = self.tenant_tx(scope).await?;
        let s: String = sqlx::query_scalar("SELECT team_source FROM tenants WHERE id = $1")
            .bind(scope.tenant_id.as_uuid())
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(s)
    }

    pub async fn set_team_source(&self, scope: &TenantScope, source: &str) -> DbResult<()> {
        if !matches!(source, "idp" | "local" | "both") {
            return Err(DbError::Invalid(
                "team_source must be idp, local or both".into(),
            ));
        }
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query("UPDATE tenants SET team_source = $2 WHERE id = $1")
            .bind(scope.tenant_id.as_uuid())
            .bind(source)
            .execute(&mut *tx)
            .await?;
        let ev = AuditEvent::success("tenant.team_source", "tenant", scope.tenant_id.as_uuid())
            .with_metadata(serde_json::json!({ "team_source": source }));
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

    pub async fn list_teams(&self, scope: &TenantScope) -> DbResult<Vec<Team>> {
        let mut tx = self.tenant_tx(scope).await?;
        let rows = sqlx::query_as(
            "SELECT t.id, t.name, t.source, t.external_group,
                    (SELECT count(*) FROM team_members m WHERE m.tenant_id = t.tenant_id AND m.team_id = t.id) AS member_count
             FROM teams t WHERE t.tenant_id = $1 ORDER BY lower(t.name)",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    /// Create a team. `external_group` is required for (and only for) `idp` teams.
    pub async fn create_team(
        &self,
        scope: &TenantScope,
        name: &str,
        source: &str,
        external_group: Option<&str>,
    ) -> DbResult<Team> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(DbError::Invalid("name must be 1-100 characters".into()));
        }
        let group = external_group.map(str::trim).filter(|g| !g.is_empty());
        match (source, group) {
            ("local", None) => {}
            ("idp", Some(g)) if g.chars().count() <= 200 => {}
            ("local", Some(_)) => {
                return Err(DbError::Invalid(
                    "a local team has no identity-provider group".into(),
                ));
            }
            ("idp", _) => {
                return Err(DbError::Invalid(
                    "an identity-provider team needs a group name of up to 200 characters".into(),
                ));
            }
            _ => return Err(DbError::Invalid("source must be local or idp".into())),
        }
        let allowed = self.team_source(scope).await?;
        if allowed != "both" && allowed != source {
            return Err(DbError::Invalid(format!(
                "this organisation uses {allowed} teams only"
            )));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO teams (tenant_id, name, source, external_group, created_by)
             VALUES ($1, $2, $3, $4, $5) RETURNING id",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(name)
        .bind(source)
        .bind(group)
        .bind(scope.actor.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(|e| match DbError::from_sqlx(e) {
            DbError::Conflict(_) => {
                DbError::Conflict("a team with that name or group exists".into())
            }
            other => other,
        })?;
        let ev = AuditEvent::success("team.create", "team", id)
            .with_metadata(serde_json::json!({ "name": name, "source": source }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(Team {
            id,
            name: name.into(),
            source: source.into(),
            external_group: group.map(String::from),
            member_count: 0,
        })
    }

    pub async fn delete_team(&self, scope: &TenantScope, team: Uuid) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query("DELETE FROM teams WHERE tenant_id = $1 AND id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(team)
            .execute(&mut *tx)
            .await?
            .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("team.delete", "team", team);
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

    pub async fn list_team_members(
        &self,
        scope: &TenantScope,
        team: Uuid,
    ) -> DbResult<Vec<TeamMemberRow>> {
        let mut tx = self.tenant_tx(scope).await?;
        let exists: Option<(Uuid,)> =
            sqlx::query_as("SELECT id FROM teams WHERE tenant_id = $1 AND id = $2")
                .bind(scope.tenant_id.as_uuid())
                .bind(team)
                .fetch_optional(&mut *tx)
                .await?;
        if exists.is_none() {
            return Err(DbError::NotFound);
        }
        let rows = sqlx::query_as(
            "SELECT m.user_id, u.email, u.display_name, m.source FROM team_members m
             JOIN users u ON u.id = m.user_id
             WHERE m.tenant_id = $1 AND m.team_id = $2 ORDER BY lower(u.email)",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(team)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    /// Add a member to a local team. Identity-provider teams are read-only here.
    pub async fn add_team_member(
        &self,
        scope: &TenantScope,
        team: Uuid,
        user: Uuid,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let source: Option<String> =
            sqlx::query_scalar("SELECT source FROM teams WHERE tenant_id = $1 AND id = $2")
                .bind(scope.tenant_id.as_uuid())
                .bind(team)
                .fetch_optional(&mut *tx)
                .await?;
        match source.as_deref() {
            None => return Err(DbError::NotFound),
            Some("idp") => {
                return Err(DbError::Conflict(
                    "membership of an identity-provider team comes from the provider".into(),
                ));
            }
            _ => {}
        }
        sqlx::query(
            "INSERT INTO team_members (tenant_id, team_id, user_id, source, added_by)
             VALUES ($1, $2, $3, 'manual', $4) ON CONFLICT DO NOTHING",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(team)
        .bind(user)
        .bind(scope.actor.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(|e| match DbError::from_sqlx(e) {
            DbError::Invalid(_) | DbError::Conflict(_) => {
                DbError::Invalid("that user is not a member of this organisation".into())
            }
            other => other,
        })?;
        let ev = AuditEvent::success("team.member_add", "team", team)
            .with_metadata(serde_json::json!({ "user_id": user }));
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

    pub async fn remove_team_member(
        &self,
        scope: &TenantScope,
        team: Uuid,
        user: Uuid,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let source: Option<String> =
            sqlx::query_scalar("SELECT source FROM teams WHERE tenant_id = $1 AND id = $2")
                .bind(scope.tenant_id.as_uuid())
                .bind(team)
                .fetch_optional(&mut *tx)
                .await?;
        match source.as_deref() {
            None => return Err(DbError::NotFound),
            Some("idp") => {
                return Err(DbError::Conflict(
                    "membership of an identity-provider team comes from the provider".into(),
                ));
            }
            _ => {}
        }
        let n = sqlx::query(
            "DELETE FROM team_members WHERE tenant_id = $1 AND team_id = $2 AND user_id = $3",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(team)
        .bind(user)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("team.member_remove", "team", team)
            .with_metadata(serde_json::json!({ "user_id": user }));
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

    pub async fn list_project_team_grants(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Vec<TeamGrant>> {
        let mut tx = self.tenant_tx(scope).await?;
        let rows = sqlx::query_as(
            "SELECT g.team_id, t.name AS team_name, g.project_id, g.role FROM team_grants g
             JOIN teams t ON t.tenant_id = g.tenant_id AND t.id = g.team_id
             WHERE g.tenant_id = $1 AND g.project_id = $2 ORDER BY lower(t.name)",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    /// Grant (or change) a team's role on a project. Audited `team.grant`.
    pub async fn set_team_grant(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        team: Uuid,
        role: &str,
    ) -> DbResult<()> {
        if !TEAM_GRANT_ROLES.contains(&role) {
            return Err(DbError::Invalid(format!(
                "role must be one of {}",
                TEAM_GRANT_ROLES.join(", ")
            )));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let found: Option<(Uuid,)> =
            sqlx::query_as("SELECT id FROM teams WHERE tenant_id = $1 AND id = $2")
                .bind(scope.tenant_id.as_uuid())
                .bind(team)
                .fetch_optional(&mut *tx)
                .await?;
        if found.is_none() {
            return Err(DbError::NotFound);
        }
        sqlx::query(
            "INSERT INTO team_grants (tenant_id, team_id, project_id, role, granted_by) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (tenant_id, team_id, project_id) DO UPDATE SET role = EXCLUDED.role",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(team)
        .bind(project.as_uuid())
        .bind(role)
        .bind(scope.actor.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(|e| match DbError::from_sqlx(e) {
            DbError::Invalid(_) | DbError::Conflict(_) => DbError::NotFound,
            other => other,
        })?;
        let ev = AuditEvent::success("team.grant", "project", project.as_uuid())
            .with_metadata(serde_json::json!({ "team_id": team, "role": role }));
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

    pub async fn remove_team_grant(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        team: Uuid,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "DELETE FROM team_grants WHERE tenant_id = $1 AND project_id = $2 AND team_id = $3",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(team)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("team.revoke", "project", project.as_uuid())
            .with_metadata(serde_json::json!({ "team_id": team }));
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

/// Mirror the signed-in user's identity-provider groups into `idp` teams of one
/// organisation (tenant and user context already set on `tx`). Only `idp`
/// memberships change; returns (added, removed).
pub(crate) async fn sync_idp_teams(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    tenant: Uuid,
    user: Uuid,
    groups: &[String],
) -> DbResult<(usize, usize)> {
    let allowed: Option<String> =
        sqlx::query_scalar("SELECT team_source FROM tenants WHERE id = $1")
            .bind(tenant)
            .fetch_optional(&mut **tx)
            .await?;
    if !matches!(allowed.as_deref(), Some("idp") | Some("both")) {
        return Ok((0, 0));
    }
    let is_member: Option<(Uuid,)> =
        sqlx::query_as("SELECT user_id FROM memberships WHERE tenant_id = $1 AND user_id = $2")
            .bind(tenant)
            .bind(user)
            .fetch_optional(&mut **tx)
            .await?;
    if is_member.is_none() {
        return Ok((0, 0));
    }
    let added = sqlx::query(
        "INSERT INTO team_members (tenant_id, team_id, user_id, source)
         SELECT t.tenant_id, t.id, $2, 'idp' FROM teams t
         WHERE t.tenant_id = $1 AND t.source = 'idp' AND t.external_group = ANY($3)
         ON CONFLICT DO NOTHING",
    )
    .bind(tenant)
    .bind(user)
    .bind(groups)
    .execute(&mut **tx)
    .await?
    .rows_affected() as usize;
    let removed = sqlx::query(
        "DELETE FROM team_members m USING teams t
         WHERE m.tenant_id = $1 AND m.user_id = $2 AND m.source = 'idp'
           AND t.tenant_id = m.tenant_id AND t.id = m.team_id AND NOT (t.external_group = ANY($3))",
    )
    .bind(tenant)
    .bind(user)
    .bind(groups)
    .execute(&mut **tx)
    .await?
    .rows_affected() as usize;
    if added + removed > 0 {
        let ev = AuditEvent::success("team.idp_sync", "user", user)
            .with_metadata(serde_json::json!({ "added": added, "removed": removed }));
        audit::record(tx, tenant, user, &ev).await?;
    }
    Ok((added, removed))
}
