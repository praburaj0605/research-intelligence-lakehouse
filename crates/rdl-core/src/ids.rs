//! Newtype identifiers. Distinct types stop a `ProjectId` being passed where a
//! `TenantId` is expected — a common source of cross-tenant bugs.

use serde::{Deserialize, Serialize};
use std::fmt;
use uuid::Uuid;

macro_rules! id_type {
    ($name:ident) => {
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// New time-ordered (UUIDv7) identifier.
            pub fn new() -> Self {
                Self(Uuid::now_v7())
            }
            pub fn as_uuid(&self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl From<Uuid> for $name {
            fn from(u: Uuid) -> Self {
                Self(u)
            }
        }
    };
}

id_type!(TenantId);
id_type!(UserId);
id_type!(WorkspaceId);
id_type!(ProjectId);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_time_ordered() {
        let a = TenantId::new();
        let b = TenantId::new();
        assert_ne!(a, b);
        assert!(a < b, "UUIDv7 ids should sort by creation time");
    }

    #[test]
    fn ids_display_as_hyphenated_uuid() {
        assert_eq!(ProjectId::new().to_string().len(), 36);
    }
}
