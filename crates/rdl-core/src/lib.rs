//! Core domain model for the Research Intelligence Lakehouse.
//!
//! This crate has no I/O. It defines strongly typed identifiers, the RBAC
//! baseline from the security blueprint (doc 04 §4) and the default-deny
//! authorization function every service must call before touching data.

pub mod authz;
pub mod ids;
pub mod scope;

pub use authz::{Action, AuthzError, Role, authorize};
pub use ids::{ProjectId, TenantId, UserId, WorkspaceId};
pub use scope::{Actor, TenantScope};
