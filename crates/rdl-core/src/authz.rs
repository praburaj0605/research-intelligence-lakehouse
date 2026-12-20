//! RBAC baseline (doc 04 §4) with a default-deny decision function.
//!
//! Anything not explicitly granted in [`allows`] is denied. ABAC extensions
//! (sensitivity, consent, purpose, residency) layer on top later (backlog
//! GOV items) and may only further restrict.

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    PlatformAdmin,
    TenantAdmin,
    WorkspaceOwner,
    ProjectOwner,
    Researcher,
    Collaborator,
    DataSteward,
    Auditor,
    ReadOnly,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Role::PlatformAdmin => "platform_admin",
            Role::TenantAdmin => "tenant_admin",
            Role::WorkspaceOwner => "workspace_owner",
            Role::ProjectOwner => "project_owner",
            Role::Researcher => "researcher",
            Role::Collaborator => "collaborator",
            Role::DataSteward => "data_steward",
            Role::Auditor => "auditor",
            Role::ReadOnly => "read_only",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        Some(match s {
            "platform_admin" => Role::PlatformAdmin,
            "tenant_admin" => Role::TenantAdmin,
            "workspace_owner" => Role::WorkspaceOwner,
            "project_owner" => Role::ProjectOwner,
            "researcher" => Role::Researcher,
            "collaborator" => Role::Collaborator,
            "data_steward" => Role::DataSteward,
            "auditor" => Role::Auditor,
            "read_only" => Role::ReadOnly,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    TenantRead,
    TenantManageMembers,
    WorkspaceCreate,
    WorkspaceRead,
    ProjectCreate,
    ProjectRead,
    ProjectUpdate,
    AuditRead,
    JobRead,
    /// Cancel any job in the tenant (owners can always cancel their own).
    JobCancelAny,
    /// Run read-only SQL over a project's tables (US-6.3).
    QueryRun,
    /// Set tenant policy and quotas (US-6.5).
    TenantManageSettings,
    /// Set a dataset's sensitivity label and sensitive columns (US-10.1).
    DatasetClassify,
}

impl Action {
    /// Actions that only read stored records. A suspended organisation (AM-1)
    /// still allows these; everything else, queries included, is refused.
    pub fn is_read_only(&self) -> bool {
        matches!(
            self,
            Action::TenantRead
                | Action::WorkspaceRead
                | Action::ProjectRead
                | Action::AuditRead
                | Action::JobRead
        )
    }

    /// Stable audit name, `<area>.<verb>`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Action::TenantRead => "tenant.read",
            Action::TenantManageMembers => "membership.manage",
            Action::WorkspaceCreate => "workspace.create",
            Action::WorkspaceRead => "workspace.read",
            Action::ProjectCreate => "project.create",
            Action::ProjectRead => "project.read",
            Action::ProjectUpdate => "project.update",
            Action::AuditRead => "audit.read",
            Action::JobRead => "job.read",
            Action::JobCancelAny => "job.cancel_any",
            Action::QueryRun => "query.run",
            Action::TenantManageSettings => "tenant.manage_settings",
            Action::DatasetClassify => "dataset.classify",
        }
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AuthzError {
    #[error("forbidden: role {role:?} may not perform {action:?}")]
    Forbidden { role: Role, action: Action },
}

fn allows(role: Role, action: Action) -> bool {
    use Action::*;
    use Role::*;
    match role {
        // Platform admins operate the platform; they get no implicit access to
        // tenant research data (privacy by design).
        PlatformAdmin => false,
        TenantAdmin => matches!(
            action,
            TenantRead
                | TenantManageMembers
                | WorkspaceCreate
                | WorkspaceRead
                | ProjectCreate
                | ProjectRead
                | ProjectUpdate
                | AuditRead
                | JobRead
                | JobCancelAny
                | QueryRun
                | TenantManageSettings
                | DatasetClassify
        ),
        WorkspaceOwner => matches!(
            action,
            TenantRead
                | WorkspaceCreate
                | WorkspaceRead
                | ProjectCreate
                | ProjectRead
                | ProjectUpdate
                | JobRead
                | JobCancelAny
                | QueryRun
        ),
        ProjectOwner | Researcher => matches!(
            action,
            TenantRead
                | WorkspaceRead
                | ProjectCreate
                | ProjectRead
                | ProjectUpdate
                | JobRead
                | QueryRun
        ),
        Collaborator => matches!(
            action,
            TenantRead | WorkspaceRead | ProjectRead | ProjectUpdate | JobRead | QueryRun
        ),
        DataSteward => matches!(
            action,
            TenantRead | WorkspaceRead | ProjectRead | JobRead | QueryRun | DatasetClassify
        ),
        Auditor => matches!(action, TenantRead | AuditRead),
        ReadOnly => matches!(
            action,
            TenantRead | WorkspaceRead | ProjectRead | JobRead | QueryRun
        ),
    }
}

/// Default-deny authorization check.
pub fn authorize(role: Role, action: Action) -> Result<(), AuthzError> {
    if allows(role, action) {
        Ok(())
    } else {
        Err(AuthzError::Forbidden { role, action })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_ROLES: [Role; 9] = [
        Role::PlatformAdmin,
        Role::TenantAdmin,
        Role::WorkspaceOwner,
        Role::ProjectOwner,
        Role::Researcher,
        Role::Collaborator,
        Role::DataSteward,
        Role::Auditor,
        Role::ReadOnly,
    ];

    #[test]
    fn role_string_round_trip() {
        for r in ALL_ROLES {
            assert_eq!(Role::parse(r.as_str()), Some(r));
        }
        assert_eq!(Role::parse("superuser"), None);
    }

    #[test]
    fn platform_admin_has_no_implicit_data_access() {
        for a in [
            Action::ProjectRead,
            Action::WorkspaceRead,
            Action::TenantRead,
        ] {
            assert!(authorize(Role::PlatformAdmin, a).is_err());
        }
    }

    #[test]
    fn read_only_cannot_write() {
        assert!(authorize(Role::ReadOnly, Action::ProjectRead).is_ok());
        assert!(authorize(Role::ReadOnly, Action::ProjectCreate).is_err());
        assert!(authorize(Role::ReadOnly, Action::ProjectUpdate).is_err());
    }

    #[test]
    fn only_tenant_admin_manages_members() {
        for r in ALL_ROLES {
            let ok = authorize(r, Action::TenantManageMembers).is_ok();
            assert_eq!(ok, r == Role::TenantAdmin, "{r:?}");
        }
    }

    #[test]
    fn only_admins_may_cancel_other_peoples_jobs() {
        for r in ALL_ROLES {
            let ok = authorize(r, Action::JobCancelAny).is_ok();
            assert_eq!(
                ok,
                matches!(r, Role::TenantAdmin | Role::WorkspaceOwner),
                "{r:?}"
            );
        }
        assert!(authorize(Role::Auditor, Action::JobRead).is_err());
    }

    #[test]
    fn only_tenant_admin_sets_quotas() {
        for r in ALL_ROLES {
            assert_eq!(
                authorize(r, Action::TenantManageSettings).is_ok(),
                r == Role::TenantAdmin,
                "{r:?}"
            );
        }
    }

    #[test]
    fn only_admins_and_stewards_classify() {
        for r in ALL_ROLES {
            assert_eq!(
                authorize(r, Action::DatasetClassify).is_ok(),
                matches!(r, Role::TenantAdmin | Role::DataSteward),
                "{r:?}"
            );
        }
    }

    #[test]
    fn queries_need_data_access() {
        for r in ALL_ROLES {
            let ok = authorize(r, Action::QueryRun).is_ok();
            assert_eq!(
                ok,
                !matches!(r, Role::PlatformAdmin | Role::Auditor),
                "{r:?}"
            );
        }
    }

    #[test]
    fn auditor_reads_audit_but_not_project_data() {
        assert!(authorize(Role::Auditor, Action::AuditRead).is_ok());
        assert!(authorize(Role::Auditor, Action::ProjectRead).is_err());
    }
}
