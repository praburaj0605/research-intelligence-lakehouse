//! Workspace-wide brand colour (TD-048) and default theme (EN-6.2, TD-060).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use rdl_core::TenantScope;

/// The workspace's brand. `brand_color` is `#rrggbb` (lower case); `None` is the product default.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Branding {
    #[cfg_attr(feature = "openapi", schema(example = "#2b59c3"))]
    pub brand_color: Option<String>,
    /// `ledger`, `console`, `atlas`, `blueprint` or `monolith`; `None` = the product default.
    /// Applies to people who have not chosen a theme themselves.
    #[serde(default)]
    pub default_theme: Option<String>,
}

pub const THEMES: [&str; 5] = ["ledger", "console", "atlas", "blueprint", "monolith"];

impl Branding {
    /// Normalised copy, or why the colour is not accepted.
    pub fn validated(&self) -> Result<Branding, String> {
        let default_theme = match self.default_theme.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(t) if THEMES.contains(&t) => Some(t.to_string()),
            Some(_) => {
                return Err(
                    "default_theme must be ledger, console, atlas, blueprint or monolith".into(),
                );
            }
        };
        let brand_color = match &self.brand_color {
            None => None,
            Some(c) => {
                let c = c.trim().to_ascii_lowercase();
                let ok = c.len() == 7
                    && c.starts_with('#')
                    && c[1..].bytes().all(|b| b.is_ascii_hexdigit());
                if !ok {
                    return Err("brand_color must be a colour like #2b59c3".into());
                }
                Some(c)
            }
        };
        Ok(Branding {
            brand_color,
            default_theme,
        })
    }
}

impl Db {
    pub async fn branding(&self, scope: &TenantScope) -> DbResult<Branding> {
        let mut tx = self.tenant_tx(scope).await?;
        let row: Option<(Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT brand_color, default_theme FROM tenant_branding WHERE tenant_id = $1",
        )
        .bind(scope.tenant_id.as_uuid())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        let (brand_color, default_theme) = row.unwrap_or_default();
        Ok(Branding {
            brand_color,
            default_theme,
        })
    }

    /// Set or clear the brand (caller authorized as workspace admin). Audited.
    pub async fn set_branding(&self, scope: &TenantScope, b: &Branding) -> DbResult<Branding> {
        let b = b.validated().map_err(DbError::Invalid)?;
        let mut tx = self.tenant_tx(scope).await?;
        match (&b.brand_color, &b.default_theme) {
            (None, None) => {
                sqlx::query("DELETE FROM tenant_branding WHERE tenant_id = $1")
                    .bind(scope.tenant_id.as_uuid())
                    .execute(&mut *tx)
                    .await?;
            }
            (c, t) => {
                sqlx::query(
                    "INSERT INTO tenant_branding (tenant_id, brand_color, default_theme, updated_by) VALUES ($1, $2, $3, $4)
                     ON CONFLICT (tenant_id) DO UPDATE SET brand_color = EXCLUDED.brand_color,
                         default_theme = EXCLUDED.default_theme, updated_by = EXCLUDED.updated_by, updated_at = now()",
                )
                .bind(scope.tenant_id.as_uuid())
                .bind(c)
                .bind(t)
                .bind(scope.actor.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(DbError::from_sqlx)?;
            }
        }
        let ev = AuditEvent::success(
            "tenant_branding.update",
            "tenant",
            scope.tenant_id.as_uuid(),
        )
        .with_metadata(serde_json::to_value(&b).unwrap_or_default());
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(b)
    }
}
