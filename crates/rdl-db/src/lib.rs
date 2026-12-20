//! PostgreSQL control plane.
//!
//! All tenant data access goes through [`Db::tenant_tx`], which opens a
//! transaction with `app.tenant_id` / `app.user_id` set so row-level security
//! applies. Repositories also filter by tenant explicitly (defence in depth).

pub mod access_reviews;
pub mod activity;
pub mod agents;
pub mod ai;
pub mod audit;
pub mod branding;
pub mod budgets;
pub mod connections;
pub mod design;
pub mod domains;
pub mod embeddings;
pub mod jobs;
pub mod models;
pub mod my_data;
pub mod platform;
pub mod policy;
pub mod profiles;
pub mod project_members;
pub mod query_runs;
pub mod quotas;
mod repo;
pub mod scim_groups;
pub mod support;
pub mod teams;
pub mod workspace_owners;
pub use repo::InviteOptions;
pub mod reports;
pub mod retention;
pub mod scim;
pub mod secretbox;
mod security;
pub mod sso;
pub mod stats_runs;
pub mod suggestions;
pub mod tables;
pub mod tenant_members;
#[cfg(feature = "testing")]
pub mod testing;
pub mod uploads;

pub use access_reviews::{AccessReview, ReviewItem};
pub use activity::ActivityEvent;
pub use agents::{AgentOwner, AgentTask, ConnectionAgent, NewAgentTask};
pub use ai::{
    AI_EXECUTE_JOB, AI_INTERPRET_JOB, AI_PLAN_JOB, AiPolicy, AiRun, AiStep, AiUsage, NewAiStep,
};
pub use audit::{AuditEvent, AuditRecord, ChainedAuditRecord, Outcome, with_request_id};
pub use branding::Branding;
pub use budgets::{Usage, UsageLine};
pub use connections::{
    ConnectionInput, DataConnection, DataImport, ICEBERG_REST, ImportFile, ImportTarget,
    NewDataImport,
};
pub use design::{DESIGN_KINDS, DesignInput, DesignItem};
pub use domains::TenantDomain;
pub use embeddings::{NewTableEmbedding, TableForSearch};
pub use jobs::{FailOutcome, Job, NewJob};
pub use models::*;
pub use platform::{
    PLANS, PLATFORM_ROLES, PlatformAuditEntry, PlatformMember, PlatformTenant, PlatformUsage,
};
pub use policy::{EffectivePolicy, PlatformPolicy, PolicyItem};
pub use profiles::{DatasetProfile, NewProfile};
pub use project_members::{PROJECT_ROLES, ProjectAccess, ProjectMember};
pub use query_runs::{NewQueryRun, QUERY_JOB_KIND, QueryOutcome, QueryRun};
pub use quotas::{TenantQuotas, exceeds_ceiling, plan_ceilings};
pub use reports::{OpenedShare, Report, ReportShare};
pub use retention::{DueDeletion, DueErasure, PROJECT_DELETE_JOB, PROJECT_EXPORT_JOB};
pub use scim::{ScimToken, ScimUser, ScimUserInput};
pub use scim_groups::ScimGroup;
pub use secretbox::SecretBox;
pub use sso::{GroupRole, SSO_ROLES, SsoMapping, SsoSync};
pub use stats_runs::{NewStatsRun, STATS_ANALYSES, STATS_JOB_KIND, StatsOutcome, StatsRun};
pub use suggestions::{MEANING_ROLES, NewSuggestion, SUGGEST_JOB, Suggestion, SuggestionDecision};
pub use support::{MySupportRequest, SupportDecision, SupportRequest};
pub use tables::{
    DatasetSearchHit, DatasetTable, DatasetTableVersion, NewDatasetTable, NewTableReplacement,
    NewTableVersion, SENSITIVITY_LABELS, TableMetadataUpdate, export_blocked, suggest_sensitivity,
};
pub use teams::{TEAM_GRANT_ROLES, Team, TeamGrant, TeamMemberRow};
pub use tenant_members::{OwnerRequest, PendingInvitation, TenantMember, TenantMembers};
pub use uploads::{DatasetFile, ExpiredUpload, IngestResult, UploadPart, UploadSession};
pub use workspace_owners::WorkspaceOwner;

use rdl_core::{TenantScope, UserId};
use sqlx::postgres::{PgPool, PgPoolOptions};
use sqlx::{Postgres, Transaction};
use thiserror::Error;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

#[derive(Debug, Error)]
pub enum DbError {
    #[error("not found")]
    NotFound,
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("invalid input: {0}")]
    Invalid(String),
    /// A worker tried to change a job whose lease it no longer holds.
    #[error("job lease lost")]
    LeaseLost,
    /// A row-level security write check refused the change (e.g. a read-only
    /// member of a restricted project).
    #[error("forbidden")]
    Forbidden,
    #[error(transparent)]
    Sqlx(sqlx::Error),
}

impl From<sqlx::Error> for DbError {
    fn from(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(db) = &e {
            match db.code().as_deref() {
                Some("42501") => return DbError::Forbidden,
                Some("P0002") => return DbError::NotFound,
                Some("55000") => {
                    return DbError::Conflict("the project is archived and read-only".into());
                }
                _ => {}
            }
        }
        DbError::Sqlx(e)
    }
}

impl DbError {
    /// Map constraint violations to domain errors; never leak SQL text.
    pub(crate) fn from_sqlx(e: sqlx::Error) -> Self {
        if let sqlx::Error::Database(db) = &e {
            match db.code().as_deref() {
                Some("23505") => return DbError::Conflict("already exists".into()),
                Some("23503") => return DbError::NotFound,
                Some("23514") => return DbError::Invalid("constraint violated".into()),
                // RLS WITH CHECK failure surfaces as insufficient_privilege:
                // the row is visible but the caller may not write it (TD-030).
                Some("42501") => return DbError::Forbidden,
                // Raised by the project write trigger for a project the caller cannot see.
                Some("P0002") => return DbError::NotFound,
                Some("55000") => {
                    return DbError::Conflict("the project is archived and read-only".into());
                }
                _ => {}
            }
        }
        DbError::Sqlx(e)
    }
}

pub type DbResult<T> = Result<T, DbError>;

#[derive(Clone)]
pub struct Db {
    pool: PgPool,
}

impl Db {
    pub async fn connect(url: &str, max_connections: u32) -> DbResult<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(std::time::Duration::from_secs(5))
            .connect(url)
            .await?;
        Ok(Self { pool })
    }

    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Fail closed if this connection's role could bypass row-level security
    /// (superuser or BYPASSRLS). The API must never run with such a role.
    pub async fn assert_rls_enforced(&self) -> DbResult<()> {
        let (superuser, bypass): (bool, bool) = sqlx::query_as(
            "SELECT rolsuper, rolbypassrls FROM pg_roles WHERE rolname = current_user",
        )
        .fetch_one(&self.pool)
        .await?;
        if superuser || bypass {
            return Err(DbError::Invalid(
                "database role bypasses row-level security; connect as a non-superuser member of rdl_app".into(),
            ));
        }
        Ok(())
    }

    pub async fn ping(&self) -> DbResult<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }

    /// Transaction scoped to a verified tenant membership.
    pub async fn tenant_tx(&self, scope: &TenantScope) -> DbResult<Transaction<'static, Postgres>> {
        let mut tx = self.pool.begin().await?;
        set_context(
            &mut tx,
            Some(scope.tenant_id.as_uuid()),
            Some(scope.actor.as_uuid()),
        )
        .await?;
        Ok(tx)
    }

    /// Transaction scoped only to a user (lists their memberships; no tenant data).
    pub async fn user_tx(&self, user: UserId) -> DbResult<Transaction<'static, Postgres>> {
        let mut tx = self.pool.begin().await?;
        set_context(&mut tx, None, Some(user.as_uuid())).await?;
        Ok(tx)
    }
}

pub(crate) async fn set_context(
    tx: &mut Transaction<'static, Postgres>,
    tenant: Option<uuid::Uuid>,
    user: Option<uuid::Uuid>,
) -> DbResult<()> {
    // set_config(..., is_local => true) lasts only for this transaction, so a
    // pooled connection never carries a previous request's tenant.
    sqlx::query(
        "SELECT set_config('app.tenant_id', $1, true), set_config('app.user_id', $2, true),
                set_config('app.request_id', $3, true)",
    )
    .bind(tenant.map(|t| t.to_string()).unwrap_or_default())
    .bind(user.map(|u| u.to_string()).unwrap_or_default())
    .bind(audit::current_request_id().unwrap_or_default())
    .execute(&mut **tx)
    .await?;
    Ok(())
}
