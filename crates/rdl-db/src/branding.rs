//! Workspace-wide brand colour (TD-048).

use crate::audit::{self, AuditEvent};
use crate::{Db, DbError, DbResult};
use rdl_core::TenantScope;

/// The workspace's brand. `brand_color` is `#rrggbb` (lower case); `None` is the product default.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Branding {
    #[cfg_attr(feature = "openapi", schema(example = "#2b59c3"))]
    pub brand_color: Option<String>,
}

impl Branding {
    /// Normalised copy, or why the colour is not accepted.
    pub fn validated(&self) -> Result<Branding, String> {
        match &self.brand_color {
            None => Ok(Branding::default()),
            Some(c) => {
                let c = c.trim().to_ascii_lowercase();
                let ok = c.len() == 7
                    && c.starts_with('#')
                    && c[1..].bytes().all(|b| b.is_ascii_hexdigit());
                if ok {
                    Ok(Branding {
                        brand_color: Some(c),
                    })
                } else {
                    Err("brand_color must be a colour like #2b59c3".into())
                }
            }
        }
    }
}

impl Db {
    pub async fn branding(&self, scope: &TenantScope) -> DbResult<Branding> {
        let mut tx = self.tenant_tx(scope).await?;
        let c: Option<String> =
            sqlx::query_scalar("SELECT brand_color FROM tenant_branding WHERE tenant_id = $1")
                .bind(scope.tenant_id.as_uuid())
                .fetch_optional(&mut *tx)
                .await?;
        tx.commit().await?;
        Ok(Branding { brand_color: c })
    }

    /// Set or clear the brand (caller authorized as workspace admin). Audited.
    pub async fn set_branding(&self, scope: &TenantScope, b: &Branding) -> DbResult<Branding> {
        let b = b.validated().map_err(DbError::Invalid)?;
        let mut tx = self.tenant_tx(scope).await?;
        match &b.brand_color {
            Some(c) => {
                sqlx::query(
                    "INSERT INTO tenant_branding (tenant_id, brand_color, updated_by) VALUES ($1, $2, $3)
                     ON CONFLICT (tenant_id) DO UPDATE SET brand_color = EXCLUDED.brand_color,
                         updated_by = EXCLUDED.updated_by, updated_at = now()",
                )
                .bind(scope.tenant_id.as_uuid())
                .bind(c)
                .bind(scope.actor.as_uuid())
                .execute(&mut *tx)
                .await
                .map_err(DbError::from_sqlx)?;
            }
            None => {
                sqlx::query("DELETE FROM tenant_branding WHERE tenant_id = $1")
                    .bind(scope.tenant_id.as_uuid())
                    .execute(&mut *tx)
                    .await?;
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
