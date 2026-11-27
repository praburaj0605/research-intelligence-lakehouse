//! A project's research design (US-3.2, TD-041): hypotheses, variables,
//! methodology notes and milestones.

use crate::{AuditEvent, Db, DbError, DbResult, audit};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

pub const DESIGN_KINDS: &[&str] = &["hypothesis", "variable", "note", "milestone"];
pub const HYPOTHESIS_STATUSES: &[&str] = &["unverified", "supported", "refuted", "inconclusive"];
pub const VARIABLE_ROLES: &[&str] = &[
    "outcome",
    "predictor",
    "covariate",
    "grouping",
    "identifier",
    "other",
];
/// What a hypothesis may cite as evidence: runs and reports of the same project.
pub const EVIDENCE_KINDS: &[&str] = &["query_run", "stats_run", "copilot_run", "report"];

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DesignItem {
    pub id: Uuid,
    pub project_id: Uuid,
    /// `hypothesis`, `variable`, `note` or `milestone`.
    pub kind: String,
    pub title: String,
    pub body: String,
    /// Fields of the kind: see `DesignInput::details`.
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub details: Value,
    pub position: i32,
    pub created_by: Uuid,
    pub updated_by: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(skip)]
    pub tenant_id: Uuid,
}

/// A new or changed design item.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DesignInput {
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub body: String,
    /// hypothesis: `status` (unverified, supported, refuted, inconclusive),
    /// `rationale`, `proposed_test`, `evidence` ([{kind, id, note}]);
    /// variable: `role` (outcome, predictor, covariate, grouping,
    /// identifier, other), `table`, `column`, `definition`, `unit`;
    /// milestone: `due_date` (YYYY-MM-DD), `done`; note: none.
    #[serde(default)]
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub details: Value,
    #[serde(default)]
    pub position: i32,
}

fn text(v: &Value, key: &str, max: usize) -> Result<Option<String>, String> {
    match &v[key] {
        Value::Null => Ok(None),
        Value::String(s) if s.chars().count() <= max => {
            Ok(Some(s.trim().to_string()).filter(|s| !s.is_empty()))
        }
        Value::String(_) => Err(format!("{key} is longer than {max} characters")),
        _ => Err(format!("{key} must be text")),
    }
}

fn one_of(v: &Value, key: &str, allowed: &[&str], default: &str) -> Result<String, String> {
    match text(v, key, 40)? {
        None => Ok(default.to_string()),
        Some(s) if allowed.contains(&s.as_str()) => Ok(s),
        Some(s) => Err(format!("{key} {s:?} must be one of {}", allowed.join(", "))),
    }
}

impl DesignInput {
    /// Check the kind and its fields; returns the normalised details (only
    /// the known fields are kept).
    pub fn validate(&self) -> Result<Value, String> {
        let t = self.title.trim();
        if t.is_empty() || t.chars().count() > 300 {
            return Err("title must be 1 to 300 characters".into());
        }
        if self.body.chars().count() > 20_000 {
            return Err("body is longer than 20,000 characters".into());
        }
        let d = if self.details.is_null() {
            Value::Object(Default::default())
        } else {
            self.details.clone()
        };
        if !d.is_object() {
            return Err("details must be an object".into());
        }
        let out = match self.kind.as_str() {
            "hypothesis" => {
                let evidence = match &d["evidence"] {
                    Value::Null => vec![],
                    Value::Array(a) if a.len() <= 50 => a
                        .iter()
                        .map(|e| {
                            let kind = one_of(e, "kind", EVIDENCE_KINDS, "")?;
                            if kind.is_empty() {
                                return Err("each evidence item needs a kind".to_string());
                            }
                            let id = e["id"].as_str().and_then(|s| Uuid::parse_str(s).ok()).ok_or("each evidence item needs an id")?;
                            Ok(serde_json::json!({ "kind": kind, "id": id, "note": text(e, "note", 500)? }))
                        })
                        .collect::<Result<Vec<_>, String>>()?,
                    _ => return Err("evidence must be a list of at most 50 items".into()),
                };
                serde_json::json!({
                    "status": one_of(&d, "status", HYPOTHESIS_STATUSES, "unverified")?,
                    "rationale": text(&d, "rationale", 4000)?,
                    "proposed_test": text(&d, "proposed_test", 1000)?,
                    "evidence": evidence,
                })
            }
            "variable" => serde_json::json!({
                "role": one_of(&d, "role", VARIABLE_ROLES, "other")?,
                "table": text(&d, "table", 128)?,
                "column": text(&d, "column", 128)?,
                "definition": text(&d, "definition", 2000)?,
                "unit": text(&d, "unit", 64)?,
            }),
            "milestone" => {
                let due = text(&d, "due_date", 10)?;
                if let Some(due) = &due {
                    chrono::NaiveDate::parse_from_str(due, "%Y-%m-%d")
                        .map_err(|_| "due_date must be YYYY-MM-DD")?;
                }
                let done = match &d["done"] {
                    Value::Null => false,
                    Value::Bool(b) => *b,
                    _ => return Err("done must be true or false".into()),
                };
                serde_json::json!({ "due_date": due, "done": done })
            }
            "note" => serde_json::json!({}),
            other => {
                return Err(format!(
                    "kind {other:?} must be one of {}",
                    DESIGN_KINDS.join(", ")
                ));
            }
        };
        Ok(out)
    }
}

impl Db {
    pub async fn list_design_items(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Vec<DesignItem>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, DesignItem>(
            "SELECT * FROM project_design_items WHERE tenant_id = $1 AND project_id = $2
             ORDER BY array_position(ARRAY['hypothesis','variable','note','milestone'], kind), position, created_at, id",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    pub async fn get_design_item(&self, scope: &TenantScope, id: Uuid) -> DbResult<DesignItem> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, DesignItem>(
            "SELECT * FROM project_design_items WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        tx.commit().await?;
        Ok(v)
    }

    /// Hypothesis evidence must be a run or report of the same project.
    pub async fn design_evidence_exists(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        kind: &str,
        id: Uuid,
    ) -> DbResult<bool> {
        let sql = match kind {
            "query_run" => {
                "SELECT EXISTS (SELECT 1 FROM query_runs WHERE tenant_id = $1 AND project_id = $2 AND id = $3)"
            }
            "stats_run" => {
                "SELECT EXISTS (SELECT 1 FROM stats_runs WHERE tenant_id = $1 AND project_id = $2 AND id = $3)"
            }
            "copilot_run" => {
                "SELECT EXISTS (SELECT 1 FROM ai_runs WHERE tenant_id = $1 AND project_id = $2 AND id = $3)"
            }
            "report" => {
                "SELECT EXISTS (SELECT 1 FROM reports WHERE tenant_id = $1 AND project_id = $2 AND id = $3)"
            }
            _ => return Ok(false),
        };
        let mut tx = self.tenant_tx(scope).await?;
        let ok: bool = sqlx::query_scalar(sql)
            .bind(scope.tenant_id.as_uuid())
            .bind(project.as_uuid())
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(ok)
    }

    /// Create an item; `details` must already be validated.
    pub async fn create_design_item(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        input: &DesignInput,
        details: &Value,
    ) -> DbResult<DesignItem> {
        let mut tx = self.tenant_tx(scope).await?;
        let id = Uuid::now_v7();
        let item = sqlx::query_as::<_, DesignItem>(
            "INSERT INTO project_design_items (id, tenant_id, project_id, kind, title, body, details, position, created_by, updated_by)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $9) RETURNING *",
        )
        .bind(id)
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(&input.kind)
        .bind(input.title.trim())
        .bind(&input.body)
        .bind(details)
        .bind(input.position)
        .bind(scope.actor.as_uuid())
        .fetch_one(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let ev = AuditEvent::success("design_item.create", "design_item", id).with_metadata(
            serde_json::json!({ "kind": input.kind, "project_id": project.as_uuid() }),
        );
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(item)
    }

    /// Change an item; its kind cannot change.
    pub async fn update_design_item(
        &self,
        scope: &TenantScope,
        id: Uuid,
        input: &DesignInput,
        details: &Value,
    ) -> DbResult<DesignItem> {
        let mut tx = self.tenant_tx(scope).await?;
        let item = sqlx::query_as::<_, DesignItem>(
            "UPDATE project_design_items SET title = $3, body = $4, details = $5, position = $6, updated_by = $7, updated_at = now()
             WHERE tenant_id = $1 AND id = $2 AND kind = $8 RETURNING *",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(input.title.trim())
        .bind(&input.body)
        .bind(details)
        .bind(input.position)
        .bind(scope.actor.as_uuid())
        .bind(&input.kind)
        .fetch_optional(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?
        .ok_or(DbError::NotFound)?;
        let ev = AuditEvent::success("design_item.update", "design_item", id).with_metadata(
            serde_json::json!({ "kind": input.kind, "project_id": item.project_id }),
        );
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(item)
    }

    pub async fn delete_design_item(&self, scope: &TenantScope, id: Uuid) -> DbResult<()> {
        let mut tx = self.tenant_tx(scope).await?;
        let project: Option<Uuid> =
            sqlx::query_scalar("DELETE FROM project_design_items WHERE tenant_id = $1 AND id = $2 RETURNING project_id")
                .bind(scope.tenant_id.as_uuid())
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
                .map_err(DbError::from_sqlx)?;
        let project = project.ok_or(DbError::NotFound)?;
        let ev = AuditEvent::success("design_item.delete", "design_item", id)
            .with_metadata(serde_json::json!({ "project_id": project }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn input(kind: &str, details: Value) -> DesignInput {
        DesignInput {
            kind: kind.into(),
            title: "t".into(),
            body: String::new(),
            details,
            position: 0,
        }
    }

    #[test]
    fn details_are_checked_and_normalised_per_kind() {
        let h = input("hypothesis", json!({"rationale": " because ", "extra": 1}))
            .validate()
            .unwrap();
        assert_eq!(
            h,
            json!({"status": "unverified", "rationale": "because", "proposed_test": null, "evidence": []})
        );
        assert!(
            input("hypothesis", json!({"status": "proven"}))
                .validate()
                .is_err()
        );
        assert!(
            input("hypothesis", json!({"evidence": [{"kind": "query_run"}]}))
                .validate()
                .is_err()
        );
        let v = input(
            "variable",
            json!({"role": "outcome", "table": "scores", "column": "score", "unit": "points"}),
        )
        .validate()
        .unwrap();
        assert_eq!(v["role"], "outcome");
        assert!(
            input("variable", json!({"role": "target"}))
                .validate()
                .is_err()
        );
        assert!(
            input("milestone", json!({"due_date": "2026-13-01"}))
                .validate()
                .is_err()
        );
        assert_eq!(
            input("milestone", json!({"due_date": "2026-12-15", "done": true}))
                .validate()
                .unwrap()["done"],
            true
        );
        assert_eq!(
            input("note", json!({"anything": 1})).validate().unwrap(),
            json!({})
        );
        assert!(input("task", json!({})).validate().is_err());
        let mut long = input("note", json!({}));
        long.title = "x".repeat(301);
        assert!(long.validate().is_err());
    }
}
