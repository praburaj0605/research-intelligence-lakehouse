//! Workspace owners (AM-3.4, TD-087): people an organisation admin names to
//! manage the member lists and team grants of one workspace's projects. The
//! rule itself lives in `app_workspace_owner_of` (migration 0056); this file
//! manages the list. Every change is audited.

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use rdl_core::{ProjectId, TenantScope};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct WorkspaceOwner {
    pub user_id: Uuid,
    pub email: Option<String>,
    pub display_name: Option<String>,
}

impl Db {
    pub async fn list_workspace_owners(
        &self,
        scope: &TenantScope,
        workspace: Uuid,
    ) -> DbResult<Vec<WorkspaceOwner>> {
        let mut tx = self.tenant_tx(scope).await?;
        let ws: Option<(Uuid,)> =
            sqlx::query_as("SELECT id FROM workspaces WHERE tenant_id = $1 AND id = $2")
                .bind(scope.tenant_id.as_uuid())
                .bind(workspace)
                .fetch_optional(&mut *tx)
                .await?;
        if ws.is_none() {
            return Err(DbError::NotFound);
        }
        let rows = sqlx::query_as(
            "SELECT o.user_id, u.email, u.display_name FROM workspace_owners o
             JOIN users u ON u.id = o.user_id
             WHERE o.tenant_id = $1 AND o.workspace_id = $2 ORDER BY lower(u.email)",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(workspace)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows)
    }

    /// Name a member as an owner of the workspace. Guests and read-only or
    /// auditor members are refused: they could not use the power anyway.
    pub async fn add_workspace_owner(
        &self,
        scope: &TenantScope,
        workspace: Uuid,
        user: Uuid,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let ws: Option<(Uuid,)> =
            sqlx::query_as("SELECT id FROM workspaces WHERE tenant_id = $1 AND id = $2")
                .bind(scope.tenant_id.as_uuid())
                .bind(workspace)
                .fetch_optional(&mut *tx)
                .await?;
        if ws.is_none() {
            return Err(DbError::NotFound);
        }
        let m: Option<(String, bool)> = sqlx::query_as(
            "SELECT role, is_guest FROM memberships
             WHERE tenant_id = $1 AND user_id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(user)
        .fetch_optional(&mut *tx)
        .await?;
        match m {
            None => {
                return Err(DbError::Invalid(
                    "that user is not a member of this organisation".into(),
                ));
            }
            Some((role, guest)) if guest || role == "read_only" || role == "auditor" => {
                return Err(DbError::Invalid(
                    "guests and read-only or auditor members cannot own a workspace".into(),
                ));
            }
            _ => {}
        }
        sqlx::query(
            "INSERT INTO workspace_owners (tenant_id, workspace_id, user_id, added_by)
             VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(workspace)
        .bind(user)
        .bind(scope.actor.as_uuid())
        .execute(&mut *tx)
        .await?;
        let ev = AuditEvent::success("workspace.owner_add", "workspace", workspace)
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

    pub async fn remove_workspace_owner(
        &self,
        scope: &TenantScope,
        workspace: Uuid,
        user: Uuid,
    ) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let n = sqlx::query(
            "DELETE FROM workspace_owners WHERE tenant_id = $1 AND workspace_id = $2 AND user_id = $3",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(workspace)
        .bind(user)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if n == 0 {
            return Err(DbError::NotFound);
        }
        let ev = AuditEvent::success("workspace.owner_remove", "workspace", workspace)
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

    /// Does the caller own the workspace this project is in?
    pub async fn is_workspace_owner_of(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<bool> {
        let mut tx = self.tenant_tx(scope).await?;
        let r: bool = sqlx::query_scalar("SELECT app_workspace_owner_of($1)")
            .bind(project.as_uuid())
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(r)
    }
}
