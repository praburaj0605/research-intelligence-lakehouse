//! What of a project's data an AI model may see (US-10.1, doc 04 §7; TD-031).
//!
//! Restricted tables are never shown to or queried for a model. Columns a
//! steward flagged as sensitive are left out of the model's context, and SQL
//! that would read them (by name, or through `*` on such a table) is refused
//! before anything runs, so their values cannot reach the model in results.

use rdl_core::{ProjectId, TenantScope};
use rdl_db::{DatasetTable, Db};
use rdl_lake::query::{QueryError, QueryTable};
use rdl_lake::runs::project_tables;
use std::collections::HashMap;

/// A table may be shown to a model.
pub fn ai_visible(t: &DatasetTable) -> bool {
    t.sensitivity != "restricted"
}

/// The project's tables a model may query, and the sensitive columns among them.
pub async fn ai_tables(
    db: &Db,
    scope: &TenantScope,
    project: ProjectId,
) -> Result<(Vec<QueryTable>, Vec<String>), QueryError> {
    let registry = db
        .list_dataset_tables(scope, project)
        .await
        .map_err(|e| QueryError::Internal(e.to_string()))?;
    let allowed: Vec<&DatasetTable> = registry.iter().filter(|t| ai_visible(t)).collect();
    let tables = project_tables(db, scope, project, &HashMap::new())
        .await?
        .into_iter()
        .filter(|q| allowed.iter().any(|t| t.alias == q.alias))
        .collect();
    let hidden = allowed
        .iter()
        .flat_map(|t| t.sensitive_columns.iter().cloned())
        .collect();
    Ok((tables, hidden))
}

/// Identifiers in SQL (bare words and double-quoted names), lower-cased;
/// string literals are skipped. Conservative: keywords are included too.
fn identifiers(sql: &str) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut wildcard = false;
    let mut prev = String::new();
    let cs: Vec<char> = sql.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '\'' {
            i += 1;
            while i < cs.len() && !(cs[i] == '\'' && cs.get(i + 1) != Some(&'\'')) {
                i += if cs[i] == '\'' { 2 } else { 1 };
            }
            i += 1;
            prev = "'".into();
        } else if c == '"' {
            let mut w = String::new();
            i += 1;
            while i < cs.len() {
                if cs[i] == '"' && cs.get(i + 1) == Some(&'"') {
                    w.push('"');
                    i += 2;
                } else if cs[i] == '"' {
                    break;
                } else {
                    w.push(cs[i]);
                    i += 1;
                }
            }
            i += 1;
            prev = w.to_lowercase();
            out.push(prev.clone());
        } else if c.is_alphanumeric() || c == '_' {
            let mut w = String::new();
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_') {
                w.push(cs[i]);
                i += 1;
            }
            prev = w.to_lowercase();
            out.push(prev.clone());
        } else if c == '-' && cs.get(i + 1) == Some(&'-') {
            while i < cs.len() && cs[i] != '\n' {
                i += 1;
            }
        } else if c.is_whitespace() {
            i += 1;
        } else {
            // `*` right after SELECT, a comma or `t.` selects every column.
            if c == '*'
                && (prev == "select"
                    || prev == ","
                    || prev == "."
                    || prev == "distinct"
                    || prev == "all")
            {
                wildcard = true;
            }
            prev = c.to_string();
            i += 1;
        }
    }
    (out, wildcard)
}

/// Refuse SQL for a model that reads a sensitive column.
pub fn check_ai_sql(sql: &str, hidden: &[String]) -> Result<(), QueryError> {
    if hidden.is_empty() {
        return Ok(());
    }
    let (ids, wildcard) = identifiers(sql);
    if let Some(c) = hidden.iter().find(|h| ids.contains(&h.to_lowercase())) {
        return Err(QueryError::Forbidden(format!(
            "The query uses {c}, a column marked sensitive; it cannot be used in AI-assisted analysis."
        )));
    }
    if wildcard {
        return Err(QueryError::Forbidden(
            "Name the columns instead of using *: a table here has columns marked sensitive."
                .into(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sensitive_columns_are_refused_by_name_or_wildcard() {
        let hidden = vec!["email".to_string(), "Date Of Birth".to_string()];
        assert!(check_ai_sql("SELECT school, avg(score) FROM t GROUP BY school", &hidden).is_ok());
        assert!(check_ai_sql("SELECT count(*), 2 * score FROM t", &hidden).is_ok());
        assert!(
            check_ai_sql("SELECT 'email' AS label FROM t", &hidden).is_ok(),
            "string literals are not columns"
        );
        assert!(check_ai_sql("SELECT EMAIL FROM t", &hidden).is_err());
        assert!(check_ai_sql(r#"SELECT "Date Of Birth" FROM t"#, &hidden).is_err());
        assert!(check_ai_sql("SELECT * FROM t", &hidden).is_err());
        assert!(check_ai_sql("SELECT t.* FROM t", &hidden).is_err());
        assert!(check_ai_sql("SELECT a, * FROM t", &hidden).is_err());
        assert!(check_ai_sql("SELECT * FROM t", &[]).is_ok());
        assert!(
            check_ai_sql("SELECT x -- email\nFROM t", &hidden).is_ok(),
            "comments are ignored"
        );
    }
}
