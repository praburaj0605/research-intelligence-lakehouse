//! SCIM Groups (AM-3.3, TD-085): each group is an `idp` team named after the
//! group. Membership set here has source `scim`.

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use rdl_core::TenantScope;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScimGroup {
    pub id: Uuid,
    pub name: String,
    pub members: Vec<Uuid>,
}

type Tx = sqlx::Transaction<'static, sqlx::Postgres>;

async fn load(tx: &mut Tx, tenant: Uuid, id: Uuid) -> DbResult<ScimGroup> {
    let name: Option<String> = sqlx::query_scalar(
        "SELECT name FROM teams WHERE tenant_id = $1 AND id = $2 AND source = 'idp'",
    )
    .bind(tenant)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?;
    let members = sqlx::query_scalar(
        "SELECT scim_user_id FROM scim_group_members WHERE tenant_id = $1 AND team_id = $2 ORDER BY scim_user_id",
    )
    .bind(tenant)
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(ScimGroup {
        id,
        name: name.ok_or(DbError::NotFound)?,
        members,
    })
}

async fn check_members(tx: &mut Tx, tenant: Uuid, users: &[Uuid]) -> DbResult<()> {
    let n: i64 =
        sqlx::query_scalar("SELECT count(*) FROM scim_users WHERE tenant_id = $1 AND id = ANY($2)")
            .bind(tenant)
            .bind(users)
            .fetch_one(&mut **tx)
            .await?;
    let mut uniq = users.to_vec();
    uniq.sort();
    uniq.dedup();
    if n as usize != uniq.len() {
        return Err(DbError::Invalid(
            "a member is not a user provisioned by SCIM for this organisation; provision the user first".into(),
        ));
    }
    Ok(())
}

async fn add(tx: &mut Tx, tenant: Uuid, team: Uuid, users: &[Uuid]) -> DbResult<()> {
    check_members(tx, tenant, users).await?;
    sqlx::query(
        "INSERT INTO scim_group_members (tenant_id, team_id, scim_user_id)
         SELECT $1, $2, u FROM unnest($3::uuid[]) u ON CONFLICT DO NOTHING",
    )
    .bind(tenant)
    .bind(team)
    .bind(users)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn remove(tx: &mut Tx, tenant: Uuid, team: Uuid, users: &[Uuid]) -> DbResult<()> {
    sqlx::query(
        "DELETE FROM scim_group_members WHERE tenant_id = $1 AND team_id = $2 AND scim_user_id = ANY($3)",
    )
    .bind(tenant)
    .bind(team)
    .bind(users)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Make team membership (source `scim`) match the group's SCIM members, for
/// the people who already have an organisation membership. Run after a group
/// changes and, for one person, when they sign in.
pub(crate) async fn materialize(
    tx: &mut Tx,
    tenant: Uuid,
    team: Option<Uuid>,
    user: Option<Uuid>,
) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO team_members (tenant_id, team_id, user_id, source)
         SELECT g.tenant_id, g.team_id, m.user_id, 'scim'
           FROM scim_group_members g
           JOIN scim_users su ON su.id = g.scim_user_id AND su.active
           JOIN users u ON lower(u.email) = su.user_name
           JOIN memberships m ON m.tenant_id = g.tenant_id AND m.user_id = u.id
          WHERE g.tenant_id = $1 AND ($2::uuid IS NULL OR g.team_id = $2) AND ($3::uuid IS NULL OR m.user_id = $3)
         ON CONFLICT DO NOTHING",
    )
    .bind(tenant)
    .bind(team)
    .bind(user)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "DELETE FROM team_members tm
          WHERE tm.tenant_id = $1 AND tm.source = 'scim'
            AND ($2::uuid IS NULL OR tm.team_id = $2) AND ($3::uuid IS NULL OR tm.user_id = $3)
            AND NOT EXISTS (
                SELECT 1 FROM scim_group_members g
                  JOIN scim_users su ON su.id = g.scim_user_id AND su.active
                  JOIN users u ON lower(u.email) = su.user_name
                 WHERE g.tenant_id = tm.tenant_id AND g.team_id = tm.team_id AND u.id = tm.user_id)",
    )
    .bind(tenant)
    .bind(team)
    .bind(user)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn log(tx: &mut Tx, scope: &TenantScope, action: &'static str, team: Uuid) -> DbResult<()> {
    let ev = AuditEvent::success(action, "team", team);
    audit::record(tx, scope.tenant_id.as_uuid(), scope.actor.as_uuid(), &ev).await?;
    Ok(())
}

impl Db {
    pub async fn scim_list_groups(
        &self,
        scope: &TenantScope,
        name: Option<&str>,
        offset: i64,
        count: i64,
    ) -> DbResult<(i64, Vec<ScimGroup>)> {
        let mut tx = self.tenant_tx(scope).await?;
        let t = scope.tenant_id.as_uuid();
        let total: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM teams WHERE tenant_id = $1 AND source = 'idp' AND ($2::text IS NULL OR lower(name) = lower($2))",
        )
        .bind(t)
        .bind(name)
        .fetch_one(&mut *tx)
        .await?;
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM teams WHERE tenant_id = $1 AND source = 'idp' AND ($2::text IS NULL OR lower(name) = lower($2))
              ORDER BY name OFFSET $3 LIMIT $4",
        )
        .bind(t)
        .bind(name)
        .bind(offset)
        .bind(count)
        .fetch_all(&mut *tx)
        .await?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.push(load(&mut tx, t, id).await?);
        }
        tx.commit().await?;
        Ok((total, out))
    }

    pub async fn scim_get_group(&self, scope: &TenantScope, id: Uuid) -> DbResult<ScimGroup> {
        let mut tx = self.tenant_tx(scope).await?;
        let g = load(&mut tx, scope.tenant_id.as_uuid(), id).await?;
        tx.commit().await?;
        Ok(g)
    }

    pub async fn scim_create_group(
        &self,
        scope: &TenantScope,
        name: &str,
        members: &[Uuid],
    ) -> DbResult<ScimGroup> {
        let team = self
            .create_team(scope, name, "idp", Some(name))
            .await
            .map_err(|e| match e {
                DbError::Conflict(_) => {
                    DbError::Conflict("a group or team with that name already exists".into())
                }
                e => e,
            })?;
        let t = scope.tenant_id.as_uuid();
        let mut tx = self.tenant_tx(scope).await?;
        add(&mut tx, t, team.id, members).await?;
        materialize(&mut tx, t, Some(team.id), None).await?;
        log(&mut tx, scope, "scim.group_create", team.id).await?;
        let g = load(&mut tx, t, team.id).await?;
        tx.commit().await?;
        Ok(g)
    }

    /// Replace a group: rename it and make `members` exactly its SCIM members.
    pub async fn scim_replace_group(
        &self,
        scope: &TenantScope,
        id: Uuid,
        name: &str,
        members: &[Uuid],
    ) -> DbResult<ScimGroup> {
        let t = scope.tenant_id.as_uuid();
        let mut tx = self.tenant_tx(scope).await?;
        load(&mut tx, t, id).await?;
        rename(&mut tx, t, id, name).await?;
        sqlx::query("DELETE FROM scim_group_members WHERE tenant_id = $1 AND team_id = $2 AND NOT (scim_user_id = ANY($3))")
            .bind(t)
            .bind(id)
            .bind(members)
            .execute(&mut *tx)
            .await?;
        add(&mut tx, t, id, members).await?;
        materialize(&mut tx, t, Some(id), None).await?;
        log(&mut tx, scope, "scim.group_replace", id).await?;
        let g = load(&mut tx, t, id).await?;
        tx.commit().await?;
        Ok(g)
    }

    /// Change a group: optionally rename, then add and remove members.
    pub async fn scim_patch_group(
        &self,
        scope: &TenantScope,
        id: Uuid,
        name: Option<&str>,
        add_members: &[Uuid],
        remove_members: &[Uuid],
    ) -> DbResult<ScimGroup> {
        let t = scope.tenant_id.as_uuid();
        let mut tx = self.tenant_tx(scope).await?;
        load(&mut tx, t, id).await?;
        if let Some(n) = name {
            rename(&mut tx, t, id, n).await?;
        }
        add(&mut tx, t, id, add_members).await?;
        remove(&mut tx, t, id, remove_members).await?;
        materialize(&mut tx, t, Some(id), None).await?;
        log(&mut tx, scope, "scim.group_patch", id).await?;
        let g = load(&mut tx, t, id).await?;
        tx.commit().await?;
        Ok(g)
    }

    pub async fn scim_delete_group(&self, scope: &TenantScope, id: Uuid) -> DbResult<()> {
        let t = scope.tenant_id.as_uuid();
        let mut tx = self.tenant_tx(scope).await?;
        load(&mut tx, t, id).await?;
        tx.commit().await?;
        self.delete_team(scope, id).await
    }
}

async fn rename(tx: &mut Tx, tenant: Uuid, id: Uuid, name: &str) -> DbResult<()> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(DbError::Invalid(
            "displayName must be 1-100 characters".into(),
        ));
    }
    sqlx::query("UPDATE teams SET name = $3, external_group = $3 WHERE tenant_id = $1 AND id = $2")
        .bind(tenant)
        .bind(id)
        .bind(name)
        .execute(&mut **tx)
        .await
        .map_err(|e| match DbError::from_sqlx(e) {
            DbError::Conflict(_) | DbError::Invalid(_) => {
                DbError::Conflict("a group or team with that name already exists".into())
            }
            o => o,
        })?;
    Ok(())
}
