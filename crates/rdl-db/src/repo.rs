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
        insert_membership(&mut tx, tenant_id, user, Role::TenantAdmin, true).await?;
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
        insert_membership(&mut tx, tenant_id, user, Role::TenantAdmin, true).await?;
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
              WHERE m.user_id = $1 AND (m.valid_until IS NULL OR m.valid_until > now())
              ORDER BY t.created_at",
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
            "SELECT role FROM memberships WHERE tenant_id = $1 AND user_id = $2
                AND (valid_until IS NULL OR valid_until > now())",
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

    /// Invite someone by email (US-2.2, KI-009). The result is the same
    /// whether or not the email has an account, so callers cannot probe for
    /// registered users. Re-inviting replaces the pending role. Invitations
    /// expire after 14 days.
    pub async fn invite_member(
        &self,
        scope: &TenantScope,
        email: &str,
        role: Role,
    ) -> DbResult<Uuid> {
        self.invite_member_with(scope, email, role, InviteOptions::default())
            .await
    }

    /// As `invite_member`, with the invitation's lifetime (1 to 90 days, default 14)
    /// and an optional end date for the access it grants (AM-2.3, AM-2.4).
    pub async fn invite_member_with(
        &self,
        scope: &TenantScope,
        email: &str,
        role: Role,
        opts: InviteOptions,
    ) -> DbResult<Uuid> {
        let days = opts.expires_in_days.unwrap_or(14);
        if !(1..=90).contains(&days) {
            return Err(DbError::Invalid("expires_in_days".into()));
        }
        if let Some(v) = opts.valid_until
            && (v <= chrono::Utc::now())
        {
            return Err(DbError::Invalid("valid_until".into()));
        }
        if role == Role::PlatformAdmin {
            return Err(DbError::Invalid("role".into()));
        }
        if opts.guest {
            let ends = opts.valid_until.ok_or_else(|| {
                DbError::Invalid("a guest needs valid_until (access always ends)".into())
            })?;
            if ends > chrono::Utc::now() + chrono::Duration::days(90) {
                return Err(DbError::Invalid(
                    "guest access lasts at most 90 days".into(),
                ));
            }
            if !matches!(role, Role::Collaborator | Role::ReadOnly) {
                return Err(DbError::Invalid(
                    "a guest is a collaborator or read-only".into(),
                ));
            }
        }
        let email = email.trim().to_lowercase();
        let valid = email.len() <= 320
            && email.split_once('@').is_some_and(|(l, d)| {
                !l.is_empty() && d.contains('.') && !d.starts_with('.') && !d.ends_with('.')
            })
            && !email.contains(char::is_whitespace);
        if !valid {
            return Err(DbError::Invalid("email".into()));
        }
        let mut tx = self.tenant_tx(scope).await?;
        let id: Uuid = sqlx::query_scalar(
            "INSERT INTO invitations (id, tenant_id, email, role, invited_by, expires_at, grant_valid_until, as_guest)
             VALUES ($1, $2, $3, $4, $5, now() + make_interval(days => $6), $7, $8)
             ON CONFLICT (tenant_id, email) WHERE accepted_at IS NULL
             DO UPDATE SET role = EXCLUDED.role, invited_by = EXCLUDED.invited_by, expires_at = EXCLUDED.expires_at,
                           grant_valid_until = EXCLUDED.grant_valid_until, as_owner = false, as_guest = EXCLUDED.as_guest
             RETURNING id",
        )
        .bind(Uuid::now_v7())
        .bind(scope.tenant_id.as_uuid())
        .bind(&email)
        .bind(role.as_str())
        .bind(scope.actor.as_uuid())
        .bind(days as i32)
        .bind(opts.valid_until)
        .bind(opts.guest)
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        // The email is personal data: the audit records the invitation id and role only.
        let ev = AuditEvent::success("invitation.create", "invitation", id)
            .with_metadata(serde_json::json!({ "role": role.as_str() }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// What an invitation email says (US-2.2), or `None` once the invitation
    /// was accepted or has expired.
    pub async fn invitation_mail(
        &self,
        scope: &TenantScope,
        id: Uuid,
    ) -> DbResult<Option<crate::models::InvitationMail>> {
        let mut tx = self.tenant_tx(scope).await?;
        let row = sqlx::query_as::<_, crate::models::InvitationMail>(
            "SELECT email, role, tenant_name, inviter, expires_at FROM app_invitation_mail($1, $2)",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(row)
    }

    /// Accept pending invitations addressed to `verified_email` (optionally
    /// only for one tenant). Callers must pass an email the identity provider
    /// has verified. Returns the number of tenants joined.
    pub async fn accept_invitations(
        &self,
        user: UserId,
        verified_email: &str,
        only: Option<TenantId>,
    ) -> DbResult<usize> {
        let email = verified_email.trim().to_lowercase();
        let mut tx = self.user_tx(user).await?;
        sqlx::query("SELECT set_config('app.user_email', $1, true)")
            .bind(&email)
            .execute(&mut *tx)
            .await?;
        let pending: Vec<PendingInvite> = sqlx::query_as(
            "SELECT id, tenant_id, role, as_owner, as_guest, grant_valid_until FROM invitations
              WHERE email = $1 AND accepted_at IS NULL AND expires_at > now() AND ($2::uuid IS NULL OR tenant_id = $2)
              ORDER BY created_at",
        )
        .bind(&email)
        .bind(only.map(|t| t.as_uuid()))
        .fetch_all(&mut *tx)
        .await?;
        let mut joined = 0;
        for (inv, tenant, role, as_owner, as_guest, until) in pending {
            set_context(&mut tx, Some(tenant), Some(user.as_uuid())).await?;
            sqlx::query("SELECT set_config('app.user_email', $1, true)")
                .bind(&email)
                .execute(&mut *tx)
                .await?;
            let added = sqlx::query(
                "INSERT INTO memberships (tenant_id, user_id, role, source, is_owner, valid_until, is_guest)
                 VALUES ($1, $2, $3, 'invitation', $4, $5, $6) ON CONFLICT DO NOTHING",
            )
            .bind(tenant)
            .bind(user.as_uuid())
            .bind(&role)
            .bind(as_owner)
            .bind(if as_owner { None } else { until })
            .bind(as_guest)
            .execute(&mut *tx)
            .await
            .map_err(DbError::from_sqlx)?
            .rows_affected();
            sqlx::query(
                "UPDATE invitations SET accepted_at = now(), accepted_by = $2 WHERE id = $1",
            )
            .bind(inv)
            .bind(user.as_uuid())
            .execute(&mut *tx)
            .await?;
            if added > 0 {
                let ev = AuditEvent::success("membership.accept", "invitation", inv)
                    .with_metadata(serde_json::json!({ "role": role }));
                audit::record(&mut tx, tenant, user.as_uuid(), &ev).await?;
                crate::scim_groups::materialize(&mut tx, tenant, None, Some(user.as_uuid()))
                    .await?;
                joined += 1;
            }
        }
        tx.commit().await?;
        Ok(joined)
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
        let title = validate_project(&p)?;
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

    /// US-3.1: change a project's details. Checked by the database: a writing
    /// role is needed, and an archived project is read-only. Audited with the
    /// names of the fields that changed.
    pub async fn update_project(
        &self,
        scope: &TenantScope,
        id: ProjectId,
        p: NewProject,
    ) -> DbResult<Project> {
        let title = validate_project(&p)?;
        let mut tx = self.tenant_tx(scope).await?;
        let before = sqlx::query_as::<_, Project>(
            "SELECT * FROM projects WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id.as_uuid())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        let proj = sqlx::query_as::<_, Project>(
            "UPDATE projects SET title = $3, description = $4, domain = $5, questions = $6, tags = $7, updated_at = now()
              WHERE tenant_id = $1 AND id = $2 RETURNING *",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id.as_uuid())
        .bind(title)
        .bind(&p.description)
        .bind(&p.domain)
        .bind(&p.questions)
        .bind(&p.tags)
        .fetch_optional(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?
        .ok_or(DbError::NotFound)?;
        let changed: Vec<&str> = [
            ("title", before.title != proj.title),
            ("description", before.description != proj.description),
            ("domain", before.domain != proj.domain),
            ("questions", before.questions != proj.questions),
            ("tags", before.tags != proj.tags),
        ]
        .into_iter()
        .filter_map(|(f, c)| c.then_some(f))
        .collect();
        let ev = AuditEvent::success("project.update", "project", proj.id)
            .with_metadata(serde_json::json!({ "changed": changed }));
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

fn validate_project(p: &NewProject) -> DbResult<&str> {
    let title = validate_name(&p.title, 300)?;
    if p.description.len() > 20_000
        || p.domain.len() > 200
        || p.questions.len() > 50
        || p.tags.len() > 50
        || p.questions.iter().any(|q| q.len() > 2_000)
        || p.tags.iter().any(|t| t.len() > 100)
    {
        return Err(DbError::Invalid("field too large".into()));
    }
    Ok(title)
}

async fn insert_membership(
    tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
    tenant: TenantId,
    user: UserId,
    role: Role,
    owner: bool,
) -> DbResult<()> {
    sqlx::query(
        "INSERT INTO memberships (tenant_id, user_id, role, is_owner) VALUES ($1, $2, $3, $4)",
    )
    .bind(tenant.as_uuid())
    .bind(user.as_uuid())
    .bind(role.as_str())
    .bind(owner)
    .execute(&mut **tx)
    .await
    .map_err(DbError::from_sqlx)?;
    Ok(())
}

/// An invitation being accepted: id, tenant, role, as owner, access end date.
type PendingInvite = (
    Uuid,
    Uuid,
    String,
    bool,
    bool,
    Option<chrono::DateTime<chrono::Utc>>,
);

/// Optional settings for an invitation (AM-2.3, AM-2.4).
#[derive(Debug, Clone, Copy, Default)]
pub struct InviteOptions {
    /// How long the invitation can be accepted: 1 to 90 days (default 14).
    pub expires_in_days: Option<i64>,
    /// When the access it grants ends. Never set for admins that become owners.
    pub valid_until: Option<chrono::DateTime<chrono::Utc>>,
    /// An external collaborator (AM-5.3): needs `valid_until` within 90 days; role collaborator or read-only.
    pub guest: bool,
}

fn validate_name(s: &str, max: usize) -> DbResult<&str> {
    let t = s.trim();
    if t.is_empty() || t.chars().count() > max {
        return Err(DbError::Invalid("name length".into()));
    }
    Ok(t)
}
