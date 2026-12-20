//! Institutional SSO role mapping (US-10.4; TD-033).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult, set_context};
use rdl_core::{TenantScope, UserId};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Roles a mapping may grant, most to least privileged. `platform_admin` is
/// never grantable from a tenant.
pub const SSO_ROLES: &[&str] = &[
    "tenant_admin",
    "workspace_owner",
    "project_owner",
    "researcher",
    "data_steward",
    "collaborator",
    "auditor",
    "read_only",
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GroupRole {
    /// Group name exactly as the identity provider sends it.
    pub group: String,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[serde(default)]
pub struct SsoMapping {
    pub enabled: bool,
    /// Claim with the user's groups; dots descend into objects (`realm_access.roles`).
    pub group_claim: String,
    pub group_roles: Vec<GroupRole>,
    /// Verified email domains that join with `domain_role` when no group matches.
    pub email_domains: Vec<String>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub domain_role: Option<String>,
    /// Remove SSO-created memberships of users who no longer match.
    pub deprovision: bool,
}

impl Default for SsoMapping {
    fn default() -> Self {
        Self {
            enabled: false,
            group_claim: "groups".into(),
            group_roles: vec![],
            email_domains: vec![],
            domain_role: None,
            deprovision: true,
        }
    }
}

impl SsoMapping {
    pub fn validate(&mut self) -> Result<(), String> {
        let claim_ok = !self.group_claim.is_empty()
            && self.group_claim.len() <= 100
            && self
                .group_claim
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_:/.-".contains(c));
        if !claim_ok {
            return Err(
                "group_claim must be 1-100 characters of letters, digits and _ : / . -".into(),
            );
        }
        if self.group_roles.len() > 100 {
            return Err("at most 100 group mappings".into());
        }
        for g in &mut self.group_roles {
            g.group = g.group.trim().to_string();
            if g.group.is_empty() || g.group.chars().count() > 200 {
                return Err("each group needs a name of up to 200 characters".into());
            }
            if !SSO_ROLES.contains(&g.role.as_str()) {
                return Err(format!("{} is not a role a mapping can grant", g.role));
            }
        }
        self.email_domains = self
            .email_domains
            .iter()
            .map(|d| d.trim().trim_start_matches('@').to_lowercase())
            .filter(|d| !d.is_empty())
            .collect();
        self.email_domains.sort();
        self.email_domains.dedup();
        if self.email_domains.len() > 50
            || self.email_domains.iter().any(|d| {
                !d.contains('.')
                    || d.len() > 253
                    || !d
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
            })
        {
            return Err("email domains must look like example.edu (at most 50)".into());
        }
        match (&self.domain_role, self.email_domains.is_empty()) {
            (Some(r), _) if r == "tenant_admin" || !SSO_ROLES.contains(&r.as_str()) => {
                Err("domain_role must be a non-admin role".into())
            }
            (None, false) => Err("set domain_role for the email domains".into()),
            _ => Ok(()),
        }
    }

    /// The role this mapping grants for these claims, if any.
    pub fn role_for(
        &self,
        claims: &serde_json::Value,
        verified_email: Option<&str>,
    ) -> Option<String> {
        let groups = groups_in(claims, &self.group_claim);
        let best = self
            .group_roles
            .iter()
            .filter(|g| groups.iter().any(|x| x == &g.group))
            .min_by_key(|g| {
                SSO_ROLES
                    .iter()
                    .position(|r| *r == g.role)
                    .unwrap_or(usize::MAX)
            })
            .map(|g| g.role.clone());
        best.or_else(|| {
            let domain = verified_email?.rsplit_once('@')?.1.to_lowercase();
            self.email_domains
                .contains(&domain)
                .then(|| self.domain_role.clone())
                .flatten()
        })
    }
}

/// Group names at a dotted claim path: an array of strings, or one string.
pub fn groups_in(claims: &serde_json::Value, path: &str) -> Vec<String> {
    let mut v = claims;
    for part in path.split('.') {
        match v.get(part) {
            Some(x) => v = x,
            None => return vec![],
        }
    }
    match v {
        serde_json::Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect(),
        serde_json::Value::String(s) => vec![s.clone()],
        _ => vec![],
    }
}

/// A stored mapping row: enabled, claim, group roles, domains, domain role, deprovision.
type MappingRow = (
    bool,
    String,
    serde_json::Value,
    Vec<String>,
    Option<String>,
    bool,
);
/// An enabled mapping across tenants: tenant, claim, group roles, domains, domain role, deprovision.
type ConfigRow = (
    Uuid,
    String,
    serde_json::Value,
    Vec<String>,
    Option<String>,
    bool,
);

/// What a sign-in changed.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct SsoSync {
    pub joined: usize,
    pub changed: usize,
    pub removed: usize,
}

impl Db {
    pub async fn sso_mapping(&self, scope: &TenantScope) -> DbResult<SsoMapping> {
        let mut tx = self.tenant_tx(scope).await?;
        let row: Option<MappingRow> = sqlx::query_as(
            "SELECT enabled, group_claim, group_roles, email_domains, domain_role, deprovision FROM tenant_sso WHERE tenant_id = $1",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(match row {
            Some((enabled, group_claim, gr, email_domains, domain_role, deprovision)) => {
                SsoMapping {
                    enabled,
                    group_claim,
                    group_roles: serde_json::from_value(gr).unwrap_or_default(),
                    email_domains,
                    domain_role,
                    deprovision,
                }
            }
            None => SsoMapping::default(),
        })
    }

    /// Replace the tenant's mapping (caller authorized as tenant admin). Audited.
    pub async fn set_sso_mapping(
        &self,
        scope: &TenantScope,
        m: &SsoMapping,
    ) -> DbResult<SsoMapping> {
        let mut m = m.clone();
        m.validate().map_err(DbError::Invalid)?;
        let bad = self.unverified_domains(scope, &m.email_domains).await?;
        if !bad.is_empty() {
            return Err(DbError::Invalid(format!(
                "verify these domains first: {}",
                bad.join(", ")
            )));
        }
        let mut tx = self.tenant_tx(scope).await?;
        sqlx::query(
            "INSERT INTO tenant_sso (tenant_id, enabled, group_claim, group_roles, email_domains, domain_role, deprovision, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (tenant_id) DO UPDATE SET enabled = EXCLUDED.enabled, group_claim = EXCLUDED.group_claim,
                 group_roles = EXCLUDED.group_roles, email_domains = EXCLUDED.email_domains, domain_role = EXCLUDED.domain_role,
                 deprovision = EXCLUDED.deprovision, updated_by = EXCLUDED.updated_by, updated_at = now()",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(m.enabled)
        .bind(&m.group_claim)
        .bind(serde_json::to_value(&m.group_roles).unwrap_or_default())
        .bind(&m.email_domains)
        .bind(&m.domain_role)
        .bind(m.deprovision)
        .bind(scope.actor.as_uuid())
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("tenant_sso.update", "tenant", scope.tenant_id.as_uuid())
            .with_metadata(serde_json::to_value(&m).unwrap_or_default());
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        self.sso_mapping(scope).await
    }

    /// Apply every enabled mapping to a signed-in user. Only memberships with
    /// source `sso` are changed or removed; the last tenant admin stays.
    pub async fn sso_sync(
        &self,
        user: UserId,
        claims: &serde_json::Value,
        verified_email: Option<&str>,
    ) -> DbResult<SsoSync> {
        let mut tx = self.user_tx(user).await?;
        let configs: Vec<ConfigRow> =
            sqlx::query_as("SELECT tenant_id, group_claim, group_roles, email_domains, domain_role, deprovision FROM app_sso_configs()")
                .fetch_all(&mut *tx)
                .await?;
        let mut out = SsoSync::default();
        for (tenant, group_claim, gr, email_domains, domain_role, deprovision) in configs {
            let m = SsoMapping {
                enabled: true,
                group_claim,
                group_roles: serde_json::from_value(gr).unwrap_or_default(),
                email_domains,
                domain_role,
                deprovision,
            };
            let want = m.role_for(claims, verified_email);
            set_context(&mut tx, Some(tenant), Some(user.as_uuid())).await?;
            let have: Option<(String, String)> = sqlx::query_as(
                "SELECT role, source FROM memberships WHERE tenant_id = $1 AND user_id = $2",
            )
            .bind(tenant)
            .bind(user.as_uuid())
            .fetch_optional(&mut *tx)
            .await?;
            let event = match (&have, &want) {
                (None, Some(role)) => {
                    sqlx::query("INSERT INTO memberships (tenant_id, user_id, role, source) VALUES ($1, $2, $3, 'sso')")
                        .bind(tenant)
                        .bind(user.as_uuid())
                        .bind(role)
                        .execute(&mut *tx)
                        .await
                        .map_err(DbError::from_sqlx)?;
                    out.joined += 1;
                    Some(("membership.sso_join", serde_json::json!({ "role": role })))
                }
                (Some((old, src)), Some(role)) if src == "sso" && old != role => {
                    if old == "tenant_admin" && self.last_admin(&mut tx, tenant, user).await? {
                        None
                    } else {
                        sqlx::query("UPDATE memberships SET role = $3 WHERE tenant_id = $1 AND user_id = $2")
                            .bind(tenant)
                            .bind(user.as_uuid())
                            .bind(role)
                            .execute(&mut *tx)
                            .await?;
                        out.changed += 1;
                        Some((
                            "membership.sso_role",
                            serde_json::json!({ "from": old, "to": role }),
                        ))
                    }
                }
                (Some((old, src)), None) if src == "sso" && m.deprovision => {
                    if old == "tenant_admin" && self.last_admin(&mut tx, tenant, user).await? {
                        None
                    } else {
                        sqlx::query(
                            "DELETE FROM memberships WHERE tenant_id = $1 AND user_id = $2",
                        )
                        .bind(tenant)
                        .bind(user.as_uuid())
                        .execute(&mut *tx)
                        .await?;
                        out.removed += 1;
                        Some(("membership.sso_remove", serde_json::json!({ "role": old })))
                    }
                }
                _ => None,
            };
            if let Some((action, meta)) = event {
                let ev = AuditEvent::success(action, "user", user.as_uuid()).with_metadata(meta);
                audit::record(&mut tx, tenant, user.as_uuid(), &ev).await?;
            }
            // AM-3: identity-provider teams follow the group claim.
            let groups = groups_in(claims, &m.group_claim);
            crate::teams::sync_idp_teams(&mut tx, tenant, user.as_uuid(), &groups).await?;
            crate::scim_groups::materialize(&mut tx, tenant, None, Some(user.as_uuid())).await?;
        }
        tx.commit().await?;
        Ok(out)
    }

    async fn last_admin(
        &self,
        tx: &mut sqlx::Transaction<'static, sqlx::Postgres>,
        tenant: Uuid,
        user: UserId,
    ) -> DbResult<bool> {
        let others: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM memberships WHERE tenant_id = $1 AND role = 'tenant_admin' AND user_id <> $2",
        )
        .bind(tenant)
        .bind(user.as_uuid())
        .fetch_one(&mut **tx)
        .await?;
        Ok(others == 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn m() -> SsoMapping {
        SsoMapping {
            enabled: true,
            group_claim: "realm_access.roles".into(),
            group_roles: vec![
                GroupRole {
                    group: "lab-staff".into(),
                    role: "researcher".into(),
                },
                GroupRole {
                    group: "lab-admins".into(),
                    role: "tenant_admin".into(),
                },
            ],
            email_domains: vec!["uni.edu".into()],
            domain_role: Some("read_only".into()),
            deprovision: true,
        }
    }

    #[test]
    fn the_most_privileged_matching_group_wins_then_the_domain() {
        let c = json!({"realm_access": {"roles": ["lab-staff", "lab-admins"]}});
        assert_eq!(m().role_for(&c, None).as_deref(), Some("tenant_admin"));
        let c = json!({"realm_access": {"roles": "lab-staff"}});
        assert_eq!(m().role_for(&c, None).as_deref(), Some("researcher"));
        assert_eq!(
            m().role_for(&json!({}), Some("ann@UNI.edu")).as_deref(),
            Some("read_only")
        );
        assert_eq!(m().role_for(&json!({}), Some("ann@other.edu")), None);
        assert_eq!(
            m().role_for(&json!({}), None),
            None,
            "domains need a verified email"
        );
    }

    #[test]
    fn validation() {
        let mut ok = m();
        ok.email_domains = vec!["@Uni.EDU ".into(), "uni.edu".into()];
        ok.validate().unwrap();
        assert_eq!(ok.email_domains, ["uni.edu"]);
        let mut bad = m();
        bad.group_roles[0].role = "platform_admin".into();
        assert!(bad.validate().is_err());
        let mut bad = m();
        bad.domain_role = Some("tenant_admin".into());
        assert!(
            bad.validate().is_err(),
            "a whole domain never becomes admin"
        );
        let mut bad = m();
        bad.group_claim = "a b".into();
        assert!(bad.validate().is_err());
    }
}
