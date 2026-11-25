//! Request scope. A `TenantScope` can only be built from a verified actor and
//! a tenant membership resolved server-side; client-supplied tenant ids are
//! never trusted on their own (doc 04 §2, "API" layer).

use crate::{Role, TenantId, UserId};

/// An authenticated principal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    pub user_id: UserId,
    pub subject: String,
}

/// Proof that `actor` holds `role` in `tenant_id`. Constructed only by the
/// membership resolver in the data layer after a database lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TenantScope {
    pub tenant_id: TenantId,
    pub actor: UserId,
    pub role: Role,
}
