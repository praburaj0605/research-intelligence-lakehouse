//! Project-level membership and visibility (ID-005, US-3.5; TD-030).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, Role, TenantScope, UserId};
use serde::Serialize;
use uuid::Uuid;

/// Roles a project member can hold.
pub const PROJECT_ROLES: &[&str] = &["project_owner", "researcher", "collaborator", "read_only"];

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct ProjectMember {
    pub user_id: Uuid,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub email: Option<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub display_name: Option<String>,
    /// `project_owner`, `researcher`, `collaborator` or `read_only`.
    pub role: String,
    pub added_by: Uuid,
    pub created_at: DateTime<Utc>,
}

/// How the caller relates to one project.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectAccess {
    pub visibility: String,
    pub created_by: Uuid,
    pub member_role: Option<Role>,
}

impl Db {
    /// Visibility and the caller's project role; `NotFound` when the project is invisible.
    pub async fn project_access(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<ProjectAccess> {
        let mut tx = self.tenant_tx(scope).await?;
        let row: Option<(String, Uuid, Option<String>)> = sqlx::query_as(
            "SELECT p.visibility, p.created_by, m.role FROM projects p
             LEFT JOIN project_members m ON m.tenant_id = p.tenant_id AND m.project_id = p.id AND m.user_id = $3
             WHERE p.tenant_id = $1 AND p.id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(scope.actor.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        let (visibility, created_by, role) = row.ok_or(DbError::NotFound)?;
        Ok(ProjectAccess {
            visibility,
            created_by,
            member_role: role.as_deref().and_then(Role::parse),
        })
    }

    /// A tenant member's user id by email (case-insensitive).
    pub async fn tenant_user_by_email(
        &self,
        scope: &TenantScope,
        email: &str,
    ) -> DbResult<Option<Uuid>> {
        let mut tx = self.tenant_tx(scope).await?;
        let r: Option<(Uuid,)> = sqlx::query_as(
            "SELECT u.id FROM memberships m JOIN users u ON u.id = m.user_id
             WHERE m.tenant_id = $1 AND lower(u.email) = lower($2)",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(email)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(r.map(|r| r.0))
    }

    pub async fn list_project_members(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Vec<ProjectMember>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, ProjectMember>(
            "SELECT m.user_id, u.email, u.display_name, m.role, m.added_by, m.created_at
             FROM project_members m JOIN projects p ON p.tenant_id = m.tenant_id AND p.id = m.project_id
             JOIN users u ON u.id = m.user_id
             WHERE m.tenant_id = $1 AND m.project_id = $2 ORDER BY m.created_at",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    /// Add or change a member (must be a tenant member). Audited `project_member.set`.
    pub async fn set_project_member(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        user: UserId,
        role: &str,
    ) -> DbResult<()> {
        if !PROJECT_ROLES.contains(&role) {
            return Err(DbError::Invalid(format!(
                "role must be one of {}",
                PROJECT_ROLES.join(", ")
            )));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let visible: Option<(Uuid,)> =
            sqlx::query_as("SELECT id FROM projects WHERE tenant_id = $1 AND id = $2")
                .bind(scope.tenant_id.as_uuid())
                .bind(project.as_uuid())
                .fetch_optional(&mut *tx)
                .await?;
        if visible.is_none() {
            return Err(DbError::NotFound);
        }
        sqlx::query(
            "INSERT INTO project_members (tenant_id, project_id, user_id, role, added_by) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (tenant_id, project_id, user_id) DO UPDATE SET role = EXCLUDED.role",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(user.as_uuid())
        .bind(role)
        .bind(scope.actor.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(|e| match DbError::from_sqlx(e) {
            DbError::Invalid(_) | DbError::Conflict(_) => DbError::Invalid("that user is not a member of this workspace".into()),
            other => other,
        })?;
        let ev = AuditEvent::success("project_member.set", "project", project.as_uuid())
            .with_metadata(serde_json::json!({ "user_id": user.as_uuid(), "role": role }));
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

    /// Remove a member. Audited `project_member.remove`.
    pub async fn remove_project_member(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        user: UserId,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "DELETE FROM project_members WHERE tenant_id = $1 AND project_id = $2 AND user_id = $3",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await?;
        if n.rows_affected() == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("project_member.remove", "project", project.as_uuid())
            .with_metadata(serde_json::json!({ "user_id": user.as_uuid() }));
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

    /// Change visibility. Restricting a project makes the caller a project owner
    /// first, so nobody loses access to a project by restricting it.
    pub async fn set_project_visibility(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        visibility: &str,
    ) -> DbResult<()> {
        if !matches!(visibility, "tenant" | "members") {
            return Err(DbError::Invalid(
                "visibility must be tenant or members".into(),
            ));
        }
        let mut tx = self.tenant_tx(scope).await?;
        if visibility == "members" {
            sqlx::query(
                "INSERT INTO project_members (tenant_id, project_id, user_id, role, added_by)
                 SELECT $1, $2, $3, 'project_owner', $3 WHERE EXISTS (SELECT 1 FROM projects WHERE tenant_id = $1 AND id = $2)
                 ON CONFLICT (tenant_id, project_id, user_id) DO UPDATE SET role = 'project_owner'",
            )
            .bind(scope.tenant_id.as_uuid())
            .bind(project.as_uuid())
            .bind(scope.actor.as_uuid())
            .execute(&mut *tx)
            .await?;
        }
        let n = sqlx::query("UPDATE projects SET visibility = $3, updated_at = now() WHERE tenant_id = $1 AND id = $2")
            .bind(scope.tenant_id.as_uuid())
            .bind(project.as_uuid())
            .bind(visibility)
            .execute(&mut *tx)
            .await?;
        if n.rows_affected() == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("project.visibility", "project", project.as_uuid())
            .with_metadata(serde_json::json!({ "visibility": visibility }));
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
