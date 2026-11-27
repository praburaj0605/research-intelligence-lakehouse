//! The `project.suggest` job (US-5.4, TD-044): column meanings from the
//! latest profiles, and joins between the project's tables measured by real
//! value overlap. Stored suggestions hold counts and words, never values.

use crate::Lake;
use crate::query::{QueryLimits, QueryTable};
use rdl_core::ProjectId;
use rdl_db::{DatasetTable, NewSuggestion, SUGGEST_JOB};
use rdl_jobs::{JobContext, JobError, Worker};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

/// At most this many column pairs are measured per refresh.
pub const MAX_JOIN_CANDIDATES: usize = 30;
/// Below this share of matching values on both sides, no join is suggested.
pub const MIN_COVERAGE: f64 = 0.5;

/// One profiled column of a table.
#[derive(Debug, Clone)]
pub struct Col {
    pub table_id: uuid::Uuid,
    pub table: String,
    pub name: String,
    pub data_type: String,
    pub role: String,
    pub unit: Option<String>,
    pub confidence: f64,
    pub evidence: Vec<String>,
}

/// Columns of a table from its profile's `columns` JSON.
pub fn columns_of(t: &DatasetTable, profile_columns: &Value) -> Vec<Col> {
    profile_columns
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            let s = c.get("semantic")?;
            Some(Col {
                table_id: t.id,
                table: t.alias.clone(),
                name: c["name"].as_str()?.to_string(),
                data_type: c["data_type"].as_str().unwrap_or_default().to_string(),
                role: s["role"].as_str()?.to_string(),
                unit: s["unit"].as_str().map(str::to_string),
                confidence: s["confidence"].as_f64().unwrap_or(0.5),
                evidence: s["evidence"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.as_str().map(str::to_string))
                    .collect(),
            })
        })
        .collect()
}

fn meaning_key(c: &Col) -> String {
    format!("{}:{}", c.table_id, c.name)
}

/// Meanings worth a researcher's review: identifiers, dates, contact
/// details and measures with a unit. Plain categories and text are not.
pub fn meaning_suggestions(cols: &[Col]) -> Vec<NewSuggestion> {
    cols.iter()
        .filter(|c| {
            matches!(c.role.as_str(), "identifier" | "date" | "contact")
                || (c.role == "measure" && c.unit.is_some())
        })
        .map(|c| NewSuggestion {
            kind: "column_meaning",
            subject_key: meaning_key(c),
            proposal: json!({
                "table_id": c.table_id, "table": c.table, "column": c.name,
                "role": c.role, "unit": c.unit,
            }),
            confidence: c.confidence,
            evidence: c.evidence.clone(),
        })
        .collect()
}

fn toks(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn singular(s: &str) -> &str {
    s.strip_suffix('s').unwrap_or(s)
}

/// How strongly the names say `a` and `b` hold the same key, 0.2–1.
fn name_score(a: &Col, b: &Col) -> (f64, String) {
    let (ta, tb) = (toks(&a.name), toks(&b.name));
    if ta == tb {
        return (1.0, format!("the names match ({} and {})", a.name, b.name));
    }
    // students.school_id ↔ schools.id
    let refers = |own: &[String], other_col: &[String], other_table: &str| {
        own.len() >= 2
            && matches!(own.last().map(String::as_str), Some("id" | "code" | "key"))
            && other_col.len() == 1
            && own[..own.len() - 1].join("_") == singular(&other_table.to_lowercase())
    };
    if refers(&ta, &tb, &b.table) || refers(&tb, &ta, &a.table) {
        let (from, to) = if refers(&ta, &tb, &b.table) {
            (a, b)
        } else {
            (b, a)
        };
        return (
            0.9,
            format!(
                "{}.{} reads as a reference to {}.{}",
                from.table, from.name, to.table, to.name
            ),
        );
    }
    let generic = ["id", "code", "key", "uuid", "no", "number"];
    let shared: Vec<&String> = ta
        .iter()
        .filter(|t| !generic.contains(&t.as_str()) && tb.contains(t))
        .collect();
    if !shared.is_empty() {
        let words: Vec<&str> = shared.iter().map(|s| s.as_str()).collect();
        return (0.6, format!("the names share \"{}\"", words.join(" ")));
    }
    (0.2, "the names differ; found by comparing values".into())
}

/// Identifier columns of different tables that could hold the same keys,
/// best named first.
pub fn join_candidates(cols: &[Col]) -> Vec<(Col, Col, f64, String)> {
    let keys: Vec<&Col> = cols.iter().filter(|c| c.role == "identifier").collect();
    let mut out = Vec::new();
    for (i, a) in keys.iter().enumerate() {
        for b in &keys[i + 1..] {
            if a.table_id == b.table_id {
                continue;
            }
            let (score, why) = name_score(a, b);
            out.push(((*a).clone(), (*b).clone(), score, why));
        }
    }
    out.sort_by(|x, y| {
        y.2.total_cmp(&x.2).then_with(|| {
            (&x.0.table, &x.0.name, &x.1.table, &x.1.name)
                .cmp(&(&y.0.table, &y.0.name, &y.1.table, &y.1.name))
        })
    });
    out.truncate(MAX_JOIN_CANDIDATES);
    out
}

/// Measured overlap of two key columns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Overlap {
    pub distinct_a: u64,
    pub distinct_b: u64,
    pub matched: u64,
    pub rows_a: u64,
    pub rows_b: u64,
}

fn pct(x: f64) -> String {
    format!("{}%", (x * 100.0).round() as i64)
}

/// A join suggestion from a candidate and its measured overlap, or None
/// when too few values match. The unique side, if one, goes on the right.
pub fn join_suggestion(
    a: &Col,
    b: &Col,
    name: f64,
    why: &str,
    o: Overlap,
) -> Option<NewSuggestion> {
    if o.matched == 0 || o.distinct_a == 0 || o.distinct_b == 0 {
        return None;
    }
    let (cov_a, cov_b) = (
        o.matched as f64 / o.distinct_a as f64,
        o.matched as f64 / o.distinct_b as f64,
    );
    if cov_a.max(cov_b) < MIN_COVERAGE {
        return None;
    }
    let (ua, ub) = (o.distinct_a == o.rows_a, o.distinct_b == o.rows_b);
    // Orient: left is the "many" side when exactly one side is unique.
    let flip = ua && !ub;
    let (l, r, cl, cr) = if flip {
        (b, a, cov_b, cov_a)
    } else {
        (a, b, cov_a, cov_b)
    };
    let cardinality = match (ua, ub) {
        (true, true) => "one_to_one",
        (false, false) => "many_to_many",
        _ => "many_to_one",
    };
    let mut evidence = vec![why.to_string()];
    evidence.push(format!(
        "{} of the distinct {}.{} values appear in {}.{}",
        pct(cl),
        l.table,
        l.name,
        r.table,
        r.name
    ));
    evidence.push(format!(
        "{} of the distinct {}.{} values appear in {}.{}",
        pct(cr),
        r.table,
        r.name,
        l.table,
        l.name
    ));
    evidence.push(match cardinality {
        "one_to_one" => "each value appears once on both sides (one-to-one)".to_string(),
        "many_to_one" => format!(
            "each value appears once in {}, so each {} row matches at most one row (many-to-one)",
            r.table, l.table
        ),
        _ => "values repeat on both sides, so a join multiplies rows (many-to-many)".to_string(),
    });
    let confidence = 0.3 * name
        + 0.5 * cl.max(cr)
        + if cardinality == "many_to_many" {
            0.0
        } else {
            0.2
        };
    let side = |c: &Col| json!({"table_id": c.table_id, "table": c.table, "column": c.name});
    let mut ends = [meaning_key(l), meaning_key(r)];
    ends.sort();
    Some(NewSuggestion {
        kind: "join",
        subject_key: ends.join("|"),
        proposal: json!({
            "left": side(l), "right": side(r), "cardinality": cardinality,
            "left_coverage": (cl * 1000.0).round() / 1000.0,
            "right_coverage": (cr * 1000.0).round() / 1000.0,
            "matched": o.matched,
        }),
        confidence: (confidence * 100.0).round() / 100.0,
        evidence,
    })
}

fn ident(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

/// The overlap query: distinct keys on each side, how many match, and the
/// non-null row counts. Returns only counts.
pub fn overlap_sql(a: &Col, b: &Col) -> String {
    let (ta, ca, tb, cb) = (
        ident(&a.table),
        ident(&a.name),
        ident(&b.table),
        ident(&b.name),
    );
    format!(
        "WITH a AS (SELECT DISTINCT CAST({ca} AS VARCHAR) AS k FROM {ta} WHERE {ca} IS NOT NULL), \
         b AS (SELECT DISTINCT CAST({cb} AS VARCHAR) AS k FROM {tb} WHERE {cb} IS NOT NULL) \
         SELECT (SELECT count(*) FROM a) AS distinct_a, (SELECT count(*) FROM b) AS distinct_b, \
         (SELECT count(*) FROM a JOIN b ON a.k = b.k) AS matched, \
         (SELECT count({ca}) FROM {ta}) AS rows_a, (SELECT count({cb}) FROM {tb}) AS rows_b"
    )
}

fn as_u64(v: &Value) -> Option<u64> {
    v.as_u64()
        .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
}

pub fn register(worker: &mut Worker, lake: Lake) {
    worker.register(SUGGEST_JOB, move |ctx| {
        let lake = lake.clone();
        async move { run(ctx, lake).await }
    });
}

fn retry<E: std::fmt::Display>(what: &'static str) -> impl FnOnce(E) -> JobError {
    move |e| {
        tracing::warn!(error = %e, "{what}");
        JobError::retryable(what)
    }
}

pub async fn run(ctx: JobContext, lake: Lake) -> Result<Value, JobError> {
    let project = ctx
        .job
        .project_id
        .map(ProjectId)
        .ok_or_else(|| JobError::permanent("the job has no project"))?;
    let tables = ctx
        .db
        .list_dataset_tables(&ctx.scope, project)
        .await
        .map_err(retry("could not list the project's tables"))?;
    let mut cols = Vec::new();
    for t in &tables {
        match ctx.db.latest_profile(&ctx.scope, t.dataset_file_id).await {
            Ok(p) => cols.extend(columns_of(t, &p.columns)),
            Err(rdl_db::DbError::NotFound) => {}
            Err(e) => return Err(retry("could not load a profile")(e)),
        }
    }
    let mut items = meaning_suggestions(&cols);
    let candidates = join_candidates(&cols);
    let (mut measured, mut failed) = (0usize, 0usize);
    if !candidates.is_empty() {
        let qt: Vec<QueryTable> =
            crate::runs::project_tables(&ctx.db, &ctx.scope, project, &HashMap::new())
                .await
                .map_err(retry("could not load the project's tables"))?;
        let limits = QueryLimits {
            max_rows: 10,
            timeout: Duration::from_secs(30),
            ..Default::default()
        };
        for (a, b, score, why) in &candidates {
            let r = match lake.query(&qt, &overlap_sql(a, b), limits).await {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!(error = %e, "join overlap query failed; skipped");
                    failed += 1;
                    continue;
                }
            };
            measured += 1;
            let Some(row) = r.rows.first() else { continue };
            let n: Vec<u64> = row.iter().filter_map(as_u64).collect();
            let [distinct_a, distinct_b, matched, rows_a, rows_b] = n[..] else {
                continue;
            };
            let o = Overlap {
                distinct_a,
                distinct_b,
                matched,
                rows_a,
                rows_b,
            };
            if let Some(s) = join_suggestion(a, b, *score, why, o) {
                items.push(s);
            }
        }
    }
    let proposed = ctx
        .db
        .refresh_suggestions(&ctx.scope, project, &items)
        .await
        .map_err(retry("could not store the suggestions"))?;
    Ok(json!({
        "computed": items.len(), "proposed": proposed,
        "pairs_measured": measured, "pairs_failed": failed,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn col(t: &str, tid: u128, name: &str, role: &str) -> Col {
        Col {
            table_id: Uuid::from_u128(tid),
            table: t.into(),
            name: name.into(),
            data_type: "Int64".into(),
            role: role.into(),
            unit: None,
            confidence: 0.9,
            evidence: vec!["why".into()],
        }
    }

    #[test]
    fn names_rank_candidates() {
        let cols = [
            col("students", 1, "student_id", "identifier"),
            col("students", 1, "school_id", "identifier"),
            col("students", 1, "score", "measure"),
            col("schools", 2, "id", "identifier"),
            col("visits", 3, "student_id", "identifier"),
        ];
        let c = join_candidates(&cols);
        assert!(c.iter().all(|(a, b, ..)| a.table_id != b.table_id));
        assert!(
            c.iter()
                .all(|(a, b, ..)| a.role == "identifier" && b.role == "identifier")
        );
        assert_eq!(
            (c[0].0.name.as_str(), c[0].1.table.as_str(), c[0].2),
            ("student_id", "visits", 1.0)
        );
        let r = c
            .iter()
            .find(|(a, b, ..)| a.name == "school_id" && b.table == "schools")
            .unwrap();
        assert_eq!(r.2, 0.9, "{}", r.3);
    }

    #[test]
    fn overlap_decides_and_orients_the_join() {
        let visits = col("visits", 3, "student_id", "identifier");
        let students = col("students", 1, "student_id", "identifier");
        // Every visit's student exists; students are unique; visits repeat.
        let o = Overlap {
            distinct_a: 40,
            distinct_b: 50,
            matched: 40,
            rows_a: 300,
            rows_b: 50,
        };
        let s = join_suggestion(&visits, &students, 1.0, "names match", o).unwrap();
        assert_eq!(s.proposal["cardinality"], "many_to_one");
        assert_eq!(s.proposal["left"]["table"], "visits");
        assert_eq!(s.proposal["right"]["table"], "students");
        assert_eq!(s.confidence, 1.0);
        // The same pair the other way round is the same subject, same orientation.
        let s2 = join_suggestion(
            &students,
            &visits,
            1.0,
            "names match",
            Overlap {
                distinct_a: 50,
                distinct_b: 40,
                matched: 40,
                rows_a: 50,
                rows_b: 300,
            },
        )
        .unwrap();
        assert_eq!(s2.subject_key, s.subject_key);
        assert_eq!(s2.proposal["left"]["table"], "visits");
        // Too little overlap: nothing.
        let none = Overlap {
            distinct_a: 100,
            distinct_b: 100,
            matched: 30,
            rows_a: 100,
            rows_b: 100,
        };
        assert!(join_suggestion(&visits, &students, 1.0, "", none).is_none());
        let s3 = join_suggestion(
            &visits,
            &students,
            0.2,
            "values",
            Overlap {
                distinct_a: 10,
                distinct_b: 10,
                matched: 8,
                rows_a: 20,
                rows_b: 20,
            },
        )
        .unwrap();
        assert_eq!(s3.proposal["cardinality"], "many_to_many");
        assert!(s3.confidence < 0.5);
        assert!(
            !s3.evidence.join(" ").contains("8 "),
            "evidence has shares, not raw counts of values"
        );
    }

    #[test]
    fn meanings_worth_review_and_safe_sql() {
        let mut m = col("t", 1, "weight_kg", "measure");
        m.unit = Some("kg".into());
        let cols = [
            m,
            col("t", 1, "score", "measure"),
            col("t", 1, "when", "date"),
            col("t", 1, "group", "category"),
        ];
        let s = meaning_suggestions(&cols);
        let names: Vec<&str> = s
            .iter()
            .map(|x| x.proposal["column"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["weight_kg", "when"]);
        let sql = overlap_sql(
            &col("a\"b", 1, "x\"; DROP", "identifier"),
            &col("c", 2, "y", "identifier"),
        );
        assert!(sql.contains("\"a\"\"b\"") && sql.contains("\"x\"\"; DROP\""));
        crate::query::check_sql(&sql).unwrap();
    }
}
