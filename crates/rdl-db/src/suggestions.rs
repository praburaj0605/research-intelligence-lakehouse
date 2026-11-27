//! Suggestions about a project's data (US-5.4, US-5.5, TD-044): column
//! meanings and joins, each reviewed by a researcher.

use crate::{AuditEvent, Db, DbError, DbResult, audit};
use chrono::{DateTime, Utc};
use rdl_core::{ProjectId, TenantScope};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

pub const SUGGEST_JOB: &str = "project.suggest";
pub const SUGGESTION_KINDS: &[&str] = &["column_meaning", "join"];
pub const SUGGESTION_STATUSES: &[&str] = &["proposed", "accepted", "rejected"];
/// Column roles (the same list as `rdl_ingest::semantic::Role::ALL`).
pub const MEANING_ROLES: &[&str] = &[
    "identifier",
    "date",
    "measure",
    "category",
    "flag",
    "contact",
    "text",
    "other",
];

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct Suggestion {
    pub id: Uuid,
    pub project_id: Uuid,
    /// `column_meaning` or `join`.
    pub kind: String,
    /// Stable identity of what the suggestion is about.
    pub subject_key: String,
    /// column_meaning: `{table_id, table, column, role, unit}`;
    /// join: `{left: {table_id, table, column}, right: {…}, cardinality,
    /// left_coverage, right_coverage, matched}`.
    #[cfg_attr(feature = "openapi", schema(value_type = Object))]
    pub proposal: Value,
    pub confidence: f64,
    /// Why, in words (no data values).
    #[cfg_attr(feature = "openapi", schema(value_type = Vec<String>))]
    pub evidence: Value,
    /// `proposed`, `accepted` or `rejected`.
    pub status: String,
    /// The researcher's edits: `{role, unit, note}`.
    #[cfg_attr(feature = "openapi", schema(value_type = Option<Object>, required = true))]
    pub decision: Option<Value>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub decided_by: Option<Uuid>,
    #[cfg_attr(feature = "openapi", schema(required = true))]
    pub decided_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(skip)]
    pub tenant_id: Uuid,
}

impl Suggestion {
    /// The meaning a researcher settled on: their edit (a `null` edit
    /// clears the field), else the proposal.
    pub fn effective(&self, field: &str) -> Option<String> {
        self.decision
            .as_ref()
            .and_then(|d| d.get(field))
            .or_else(|| self.proposal.get(field))
            .and_then(Value::as_str)
            .map(str::to_string)
    }
}

/// A suggestion computed by the `project.suggest` job.
#[derive(Debug, Clone)]
pub struct NewSuggestion {
    pub kind: &'static str,
    pub subject_key: String,
    pub proposal: Value,
    pub confidence: f64,
    pub evidence: Vec<String>,
}

/// A researcher's review of one suggestion.
#[derive(Debug, Clone, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SuggestionDecision {
    /// `accepted`, `rejected`, or `proposed` to undo a decision.
    pub status: String,
    /// column_meaning only: the corrected role.
    #[serde(default)]
    pub role: Option<String>,
    /// column_meaning only: the corrected unit; empty clears it.
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub note: Option<String>,
}

impl SuggestionDecision {
    /// Checks the decision for a suggestion of `kind`; returns what to store.
    pub fn validate(&self, kind: &str) -> Result<Option<Value>, String> {
        if !SUGGESTION_STATUSES.contains(&self.status.as_str()) {
            return Err("status must be accepted, rejected or proposed".into());
        }
        let edits = self.role.is_some() || self.unit.is_some();
        if edits && kind != "column_meaning" {
            return Err("only a column meaning has a role and a unit to edit".into());
        }
        if edits && self.status != "accepted" {
            return Err("an edited suggestion is accepted".into());
        }
        if let Some(r) = &self.role
            && !MEANING_ROLES.contains(&r.as_str())
        {
            return Err(format!("role must be one of {}", MEANING_ROLES.join(", ")));
        }
        let unit = self.unit.as_deref().map(str::trim);
        if unit.is_some_and(|u| u.chars().count() > 32) {
            return Err("unit is at most 32 characters".into());
        }
        let note = self
            .note
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty());
        if note.is_some_and(|n| n.chars().count() > 1000) {
            return Err("note is at most 1000 characters".into());
        }
        if self.status == "proposed" {
            return Ok(None);
        }
        let mut d = serde_json::Map::new();
        if let Some(r) = &self.role {
            d.insert("role".into(), json!(r));
        }
        if let Some(u) = unit {
            // An empty unit records "no unit", overriding the proposal.
            d.insert(
                "unit".into(),
                if u.is_empty() { Value::Null } else { json!(u) },
            );
        }
        if let Some(n) = note {
            d.insert("note".into(), json!(n));
        }
        Ok((!d.is_empty()).then_some(Value::Object(d)))
    }
}

/// Recompute the project's tables' `meaning_terms` (US-5.6): the roles and
/// units of column meanings that were not rejected, corrections first.
async fn sync_meaning_terms(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    tenant: Uuid,
    project: Uuid,
) -> DbResult<()> {
    sqlx::query(
        "UPDATE dataset_tables t SET meaning_terms = coalesce((
             SELECT string_agg(DISTINCT term, ' ' ORDER BY term)
             FROM data_suggestions s,
                  LATERAL (VALUES
                      (coalesce(s.decision->>'role', s.proposal->>'role')),
                      (CASE WHEN s.decision ? 'unit' THEN s.decision->>'unit' ELSE s.proposal->>'unit' END)
                  ) v(term)
             WHERE s.tenant_id = t.tenant_id AND s.project_id = t.project_id
               AND s.kind = 'column_meaning' AND s.status <> 'rejected'
               AND s.proposal->>'table_id' = t.id::text AND v.term IS NOT NULL AND v.term <> ''), '')
         WHERE t.tenant_id = $1 AND t.project_id = $2",
    )
    .bind(tenant)
    .bind(project)
    .execute(&mut **tx)
    .await
    .map_err(DbError::from_sqlx)?;
    Ok(())
}

impl Db {
    /// Whether the caller may change the project's content (its project
    /// role, and the project is not archived): the triggers' own check.
    pub async fn project_writable(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<bool> {
        let mut tx = self.tenant_tx(scope).await?;
        let w: Option<bool> = sqlx::query_scalar("SELECT app_project_writable($1)")
            .bind(project.as_uuid())
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(w.unwrap_or(false))
    }

    pub async fn list_suggestions(
        &self,
        scope: &TenantScope,
        project: ProjectId,
    ) -> DbResult<Vec<Suggestion>> {
        let mut tx = self.tenant_tx(scope).await?;
        let v = sqlx::query_as::<_, Suggestion>(
            "SELECT * FROM data_suggestions WHERE tenant_id = $1 AND project_id = $2
             ORDER BY array_position(ARRAY['join','column_meaning'], kind),
                      array_position(ARRAY['proposed','accepted','rejected'], status),
                      confidence DESC, subject_key",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(v)
    }

    pub async fn get_suggestion(&self, scope: &TenantScope, id: Uuid) -> DbResult<Suggestion> {
        let mut tx = self.tenant_tx(scope).await?;
        let s = sqlx::query_as::<_, Suggestion>(
            "SELECT * FROM data_suggestions WHERE tenant_id = $1 AND id = $2",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(DbError::NotFound)?;
        tx.commit().await?;
        Ok(s)
    }

    /// Replace the project's proposed suggestions with `items`. Decided
    /// suggestions are kept as they are, and a subject already decided is
    /// not proposed again. Returns how many are proposed now.
    pub async fn refresh_suggestions(
        &self,
        scope: &TenantScope,
        project: ProjectId,
        items: &[NewSuggestion],
    ) -> DbResult<usize> {
        let mut tx = self.tenant_tx(scope).await?;
        let keys: Vec<String> = items
            .iter()
            .map(|i| format!("{}\u{1f}{}", i.kind, i.subject_key))
            .collect();
        sqlx::query(
            "DELETE FROM data_suggestions WHERE tenant_id = $1 AND project_id = $2 AND status = 'proposed'
             AND NOT (kind || chr(31) || subject_key = ANY($3))",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(project.as_uuid())
        .bind(&keys)
        .execute(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?;
        let mut proposed = 0usize;
        for i in items {
            let r = sqlx::query(
                "INSERT INTO data_suggestions (id, tenant_id, project_id, kind, subject_key, proposal, confidence, evidence)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
                 ON CONFLICT (tenant_id, project_id, kind, subject_key) DO UPDATE
                 SET proposal = EXCLUDED.proposal, confidence = EXCLUDED.confidence,
                     evidence = EXCLUDED.evidence, updated_at = now()
                 WHERE data_suggestions.status = 'proposed'",
            )
            .bind(Uuid::now_v7())
            .bind(scope.tenant_id.as_uuid())
            .bind(project.as_uuid())
            .bind(i.kind)
            .bind(&i.subject_key)
            .bind(&i.proposal)
            .bind(i.confidence.clamp(0.0, 1.0))
            .bind(json!(i.evidence))
            .execute(&mut *tx)
            .await
            .map_err(DbError::from_sqlx)?;
            proposed += r.rows_affected() as usize;
        }
        sync_meaning_terms(&mut tx, scope.tenant_id.as_uuid(), project.as_uuid()).await?;
        let ev = AuditEvent::success("suggestion.refresh", "project", project.as_uuid())
            .with_metadata(json!({ "computed": items.len(), "proposed": proposed }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(proposed)
    }

    /// Accept, reject, edit or reopen a suggestion. `decision` comes from
    /// `SuggestionDecision::validate`.
    pub async fn decide_suggestion(
        &self,
        scope: &TenantScope,
        id: Uuid,
        status: &str,
        decision: Option<&Value>,
    ) -> DbResult<Suggestion> {
        let mut tx = self.tenant_tx(scope).await?;
        let s = sqlx::query_as::<_, Suggestion>(
            "UPDATE data_suggestions SET status = $3, decision = $4,
                 decided_by = CASE WHEN $3 = 'proposed' THEN NULL ELSE $5 END,
                 decided_at = CASE WHEN $3 = 'proposed' THEN NULL ELSE now() END,
                 updated_at = now()
             WHERE tenant_id = $1 AND id = $2 RETURNING *",
        )
        .bind(scope.tenant_id.as_uuid())
        .bind(id)
        .bind(status)
        .bind(decision)
        .bind(scope.actor.as_uuid())
        .fetch_optional(&mut *tx)
        .await
        .map_err(DbError::from_sqlx)?
        .ok_or(DbError::NotFound)?;
        if s.kind == "column_meaning" {
            sync_meaning_terms(&mut tx, scope.tenant_id.as_uuid(), s.project_id).await?;
        }
        let ev = AuditEvent::success("suggestion.decide", "data_suggestion", id).with_metadata(json!({
            "project_id": s.project_id,
            "kind": s.kind,
            "status": status,
            "edited": decision.is_some_and(|d| d.get("role").is_some() || d.get("unit").is_some()),
        }));
        audit::record(
            &mut tx,
            scope.tenant_id.as_uuid(),
            scope.actor.as_uuid(),
            &ev,
        )
        .await?;
        tx.commit().await?;
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(status: &str, role: Option<&str>, unit: Option<&str>) -> SuggestionDecision {
        SuggestionDecision {
            status: status.into(),
            role: role.map(Into::into),
            unit: unit.map(Into::into),
            note: None,
        }
    }

    #[test]
    fn decisions_are_checked() {
        assert_eq!(d("accepted", None, None).validate("join"), Ok(None));
        assert_eq!(d("proposed", None, None).validate("join"), Ok(None));
        assert!(d("maybe", None, None).validate("join").is_err());
        assert!(
            d("accepted", Some("date"), None).validate("join").is_err(),
            "joins have no role"
        );
        assert!(
            d("rejected", Some("date"), None)
                .validate("column_meaning")
                .is_err()
        );
        assert!(
            d("accepted", Some("colour"), None)
                .validate("column_meaning")
                .is_err()
        );
        assert!(
            d("accepted", None, Some(&"x".repeat(33)))
                .validate("column_meaning")
                .is_err()
        );
        assert_eq!(
            d("accepted", Some("measure"), Some(" kg ")).validate("column_meaning"),
            Ok(Some(json!({"role": "measure", "unit": "kg"})))
        );
        assert_eq!(
            d("accepted", None, Some("")).validate("column_meaning"),
            Ok(Some(json!({"unit": null})))
        );
    }

    #[test]
    fn effective_prefers_the_edit() {
        let s = |decision: Option<Value>| Suggestion {
            id: Uuid::nil(),
            project_id: Uuid::nil(),
            kind: "column_meaning".into(),
            subject_key: "k".into(),
            proposal: json!({"role": "measure", "unit": "cm"}),
            confidence: 0.8,
            evidence: json!([]),
            status: "accepted".into(),
            decision,
            decided_by: None,
            decided_at: None,
            created_at: Utc::now(),
            updated_at: Utc::now(),
            tenant_id: Uuid::nil(),
        };
        assert_eq!(s(None).effective("unit").as_deref(), Some("cm"));
        assert_eq!(
            s(Some(json!({"unit": "mm"}))).effective("unit").as_deref(),
            Some("mm")
        );
        assert_eq!(
            s(Some(json!({"unit": null}))).effective("unit"),
            None,
            "cleared"
        );
        assert_eq!(
            s(Some(json!({"role": "date"})))
                .effective("unit")
                .as_deref(),
            Some("cm")
        );
    }
}
