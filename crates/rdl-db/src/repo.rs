//! Repository functions. Every tenant-data function takes a `TenantScope`.

use crate::audit::{self, AuditEvent};
use crate::{
    Db, DbError, DbResult, NewProject, Project, Tenant, TenantWithRole, User, Workspace,
    set_context,
};
use rdl_core::{ProjectId, Role, TenantId, TenantScope, UserId, WorkspaceId};
use uuid::Uuid;

const PERSONAL_WORKSPACE: &str = "Personal";

impl Db {
    /// Create or update the user for an OIDC subject.
    pub async fn upsert_user(
        &self,
        subject: &str,
        email: Option<&str>,
        display_name: Option<&str>,
    ) -> DbResult<User> {
        if subject.is_empty() || subject.len() > 255 {
            return Err(DbError::Invalid("subject".into()));
        }
        sqlx::query_as::<_, User>(
            "INSERT INTO users (id, subject, email, display_name) VALUES ($1, $2, $3, $4)
             ON CONFLICT (subject) DO UPDATE
                SET email = COALESCE(EXCLUDED.email, users.email),
                    display_name = COALESCE(EXCLUDED.display_name, users.display_name)
             RETURNING *",
        )
        .bind(Uuid::now_v7())
        .bind(subject)
        .bind(email)
        .bind(display_name)
        .fetch_one(self.pool())
        .await
        .map_err(DbError::from_sqlx)
    }

    /// Idempotently provision the user's personal tenant and default workspace (US-2.1).
    pub async fn ensure_personal_tenant(&self, user: UserId) -> DbResult<Tenant> {
        if let Some(t) = self.find_personal_tenant(user).await? {
            return Ok(t);
        }
        let tenant_id = TenantId::new();
        let mut tx = self.pool().begin().await?;
        set_context(&mut tx, Some(tenant_id.as_uuid()), Some(user.as_uuid())).await?;
        let inserted = sqlx::query_as::<_, Tenant>(
            "INSERT INTO tenants (id, kind, name, created_by) VALUES ($1, 'personal', 'Personal', $2)
             ON CONFLICT DO NOTHING RETURNING *",
        )
        .bind(tenant_id.as_uuid())
        .bind(user.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let Some(tenant) = inserted else {
            // Lost a concurrent first-login race; the other request created it.
            tx.rollback().await?;
            return self
                .find_personal_tenant(user)
                .await?
                .ok_or(DbError::NotFound);
        };
        insert_membership(&mut tx, tenant_id, user, Role::TenantAdmin).await?;
        sqlx::query(
            "INSERT INTO workspaces (id, tenant_id, name, created_by) VALUES ($1, $2, $3, $4)",
        )
        .bind(Uuid::now_v7())
        .bind(tenant_id.as_uuid())
        .bind(PERSONAL_WORKSPACE)
        .bind(user.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        audit::record(
            &mut tx,
            tenant.id,
            user.as_uuid(),
            &AuditEvent::success("tenant.provision", "tenant", tenant.id),
        )
        .await?;
        tx.commit().await?;
        Ok(tenant)
    }

    async fn find_personal_tenant(&self, user: UserId) -> DbResult<Option<Tenant>> {
        let mut tx = self.user_tx(user).await?;
        let t = sqlx::query_as::<_, Tenant>(
            "SELECT t.* FROM tenants t WHERE t.kind = 'personal' AND t.created_by = $1",
        )
        .bind(user.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(t)
    }

    /// Create an organization tenant; the creator becomes tenant admin (US-2.2).
    pub async fn create_org_tenant(&self, user: UserId, name: &str) -> DbResult<Tenant> {
        let name = validate_name(name, 200)?;
        let tenant_id = TenantId::new();
        let mut tx = self.pool().begin().await?;
        set_context(&mut tx, Some(tenant_id.as_uuid()), Some(user.as_uuid())).await?;
        let tenant = sqlx::query_as::<_, Tenant>(
            "INSERT INTO tenants (id, kind, name, created_by) VALUES ($1, 'organization', $2, $3) RETURNING *",
        )
        .bind(tenant_id.as_uuid())
        .bind(name)
        .bind(user.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        insert_membership(&mut tx, tenant_id, user, Role::TenantAdmin).await?;
        audit::record(
            &mut tx,
            tenant.id,
            user.as_uuid(),
            &AuditEvent::success("tenant.create", "tenant", tenant.id),
        )
        .await?;
        tx.commit().await?;
        Ok(tenant)
    }

    pub async fn list_my_tenants(&self, user: UserId) -> DbResult<Vec<TenantWithRole>> {
        let mut tx = self.user_tx(user).await?;
        let rows = sqlx::query_as::<
            _,
            (
                Uuid,
                String,
                String,
                Uuid,
                chrono::DateTime<chrono::Utc>,
                String,
            ),
        >(
            "SELECT t.id, t.kind, t.name, t.created_by, t.created_at, m.role
               FROM memberships m JOIN tenants t ON t.id = m.tenant_id
              WHERE m.user_id = $1 ORDER BY t.created_at",
        )
        .bind(user.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(rows
            .into_iter()
            .map(
                |(id, kind, name, created_by, created_at, role)| TenantWithRole {
                    tenant: Tenant {
                        id,
                        kind,
                        name,
                        created_by,
                        created_at,
                    },
                    role,
                },
            )
            .collect())
    }

    /// Server-side tenant resolution: the only way to obtain a `TenantScope`.
    /// Returns `None` when the user is not a member — callers answer 404, so
    /// the existence of other tenants is not revealed.
    pub async fn resolve_scope(
        &self,
        user: UserId,
        tenant: TenantId,
    ) -> DbResult<Option<TenantScope>> {
        let mut tx = self.user_tx(user).await?;
        let role: Option<String> = sqlx::query_scalar(
            "SELECT role FROM memberships WHERE tenant_id = $1 AND user_id = $2",
        )
        .bind(tenant.as_uuid())
        .bind(user.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(role.and_then(|r| Role::parse(&r)).map(|role| TenantScope {
            tenant_id: tenant,
            actor: user,
            role,
        }))
    }

    /// Add an existing user (by email) to the tenant in scope.
    pub async fn add_member_by_email(
        &self,
        scope: &TenantScope,
        email: &str,
        role: Role,
    ) -> DbResult<UserId> {
        if role == Role::PlatformAdmin {
            return Err(DbError::Invalid("role".into()));
        }
        let user_id: Option<Uuid> =
            sqlx::query_scalar("SELECT id FROM users WHERE lower(email) = lower($1)")
                .bind(email)
                .fetch_optional(self.pool())
                .await?;
        let user_id = UserId(user_id.ok_or(DbError::NotFound)?);
        let mut tx = self.tenant_tx(scope).await?;
        insert_membership(&mut tx, scope.tenant_id, user_id, role).await?;
        let ev = AuditEvent::success("membership.add", "user", user_id.as_uuid())
            .with_metadata(serde_json::json!({ "role": role.as_str() }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(user_id)
    }

    pub async fn create_workspace(&self, scope: &TenantScope, name: &str) -> DbResult<Workspace> {
        let name = validate_name(name, 200)?;
        let mut tx = self.tenant_tx(scope).await?;
        let ws = sqlx::query_as::<_, Workspace>(
            "INSERT INTO workspaces (id, tenant_id, name, created_by) VALUES ($1, $2, $3, $4) RETURNING *",
        )
        .bind(WorkspaceId::new().as_uuid())
        .bind(scope.tenant_id.as_uuid())
        .bind(name)
        .bind(scope.actor.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        audit::record(
            &mut tx,
            ws.tenant_id,
            scope.actor.as_uuid(),
            &AuditEvent::success("workspace.create", "workspace", ws.id),
        )
        .await?;
        tx.commit().await?;
        Ok(ws)
    }

    pub async fn list_workspaces(&self, scope: &TenantScope) -> DbResult<Vec<Workspace>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, Workspace>(
            "SELECT * FROM workspaces WHERE tenant_id = $1 ORDER BY created_at",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    pub async fn get_workspace(&self, scope: &TenantScope, id: WorkspaceId) -> DbResult<Workspace> {
        let mut tx = self.tenant_tx(scope).await?;
        let w = sqlx::query_as::<_, Workspace>(
            "SELECT * FROM workspaces WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        w.ok_or(DbError::NotFound)
    }

    pub async fn create_project(
        &self,
        scope: &TenantScope,
        workspace: WorkspaceId,
        p: NewProject,
    ) -> DbResult<Project> {
        let title = validate_name(&p.title, 300)?;
        if p.description.len() > 20_000
            || p.domain.len() > 200
            || p.questions.len() > 50
            || p.tags.len() > 50
        {
            return Err(DbError::Invalid("field too large".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let proj = sqlx::query_as::<_, Project>(
            "INSERT INTO projects (id, tenant_id, workspace_id, title, description, domain, questions, tags, created_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9) RETURNING *",
        )
        .bind(ProjectId::new().as_uuid())
        .bind(scope.tenant_id.as_uuid())
        .bind(workspace.as_uuid())
        .bind(title)
        .bind(&p.description)
        .bind(&p.domain)
        .bind(&p.questions)
        .bind(&p.tags)
        .bind(scope.actor.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("project.create", "project", proj.id)
            .with_metadata(serde_json::json!({ "workspace_id": proj.workspace_id }));
        audit::record(&mut tx, proj.tenant_id, scope.actor.as_uuid(), &ev).await?;
        tx.commit().await?;
        Ok(proj)
    }

    pub async fn list_projects(
        &self,
        scope: &TenantScope,
        workspace: WorkspaceId,
    ) -> DbResult<Vec<Project>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, Project>(
            "SELECT * FROM projects WHERE tenant_id = $1 AND workspace_id = $2 ORDER BY created_at",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(workspace.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    pub async fn get_project(&self, scope: &TenantScope, id: ProjectId) -> DbResult<Project> {
        let mut tx = self.tenant_tx(scope).await?;
        let p =
            sqlx::query_as::<_, Project>("SELECT * FROM projects WHERE tenant_id = $1 AND id = $2")
                .bind(scope.tenant_id.as_uuid())
                .bind(id.as_uuid())
                .fetch_optional(&mut *tx)
                .await?;
        tx.commit().await?;
        p.ok_or(DbError::NotFound)
    }
}

async fn insert_membership(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    tenant: TenantId,
    user: UserId,
    role: Role,
) -> DbResult<()> {
    sqlx::query("INSERT INTO memberships (tenant_id, user_id, role) VALUES ($1, $2, $3)")
        .bind(tenant.as_uuid())
        .bind(user.as_uuid())
        .bind(role.as_str())
        .execute(&mut **tx)
        .await
        .map_err(DbError::from_sqlx)?;
    Ok(())
}

fn validate_name(s: &str, max: usize) -> DbResult<&str> {
    let t = s.trim();
    if t.is_empty() || t.chars().count() > max {
        return Err(DbError::Invalid("name length".into()));
    }
    Ok(t)
}
