use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct User {
    pub id: Uuid,
    pub subject: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Tenant {
    pub id: Uuid,
    #[cfg_attr(feature = "openapi", schema(value_type = TenantKind))]
    pub kind: String,
    pub name: String,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct TenantWithRole {
    #[serde(flatten)]
    pub tenant: Tenant,
    pub role: String,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Membership {
    pub tenant_id: Uuid,
    pub user_id: Uuid,
    pub role: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Workspace {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub name: String,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, sqlx::FromRow, PartialEq, Eq)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Project {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub workspace_id: Uuid,
    pub title: String,
    pub description: String,
    pub domain: String,
    pub questions: Vec<String>,
    pub tags: Vec<String>,
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    /// `tenant` (every tenant member, by tenant role) or `members` (project members only).
    pub visibility: String,
    /// Archived projects are read-only (US-10.3).
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub archived_at: Option<DateTime<Utc>>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub archived_by: Option<Uuid>,
    /// Deletion was requested; the project disappears when the deletion job finishes.
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub deletion_requested_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default)]
pub struct NewProject {
    pub title: String,
    pub description: String,
    pub domain: String,
    pub questions: Vec<String>,
    pub tags: Vec<String>,
}

/// Documentation-only enum for the `tenants.kind` column (CHECK-constrained in SQL).
#[cfg(feature = "openapi")]
#[derive(utoipa::ToSchema)]
#[schema(rename_all = "snake_case")]
pub enum TenantKind {
    Personal,
    Organization,
}

/// The facts an invitation email states (US-2.2).
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct InvitationMail {
    pub email: String,
    pub role: String,
    pub tenant_name: String,
    pub inviter: String,
    pub expires_at: DateTime<Utc>,
}
