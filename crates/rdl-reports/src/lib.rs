//! Reports (M6: US-9.4, US-9.5).
//!
//! A report is an ordered list of blocks. [`resolve`] turns it into a
//! [`Document`]: every referenced run is fetched within the tenant scope and
//! inlined with its data versions and hashes, numbered as evidence (S1, Q1,
//! C1, …), and methods, data versions and caveats are derived from the runs.
//! A final report stores its document, so its exports never change.

pub mod export;
mod pdf;
mod render;

pub use pdf::to_pdf;
pub use render::{to_html, to_markdown};

use rdl_core::{ProjectId, TenantScope};
use rdl_db::{Db, DbError, Report};
use rdl_storage::Storage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use uuid::Uuid;

pub const TEMPLATES: &[&str] = &["research_report", "blank"];
const MAX_BLOCKS: usize = 200;
const PREVIEW_ROWS: usize = 20;

/// One block of a draft as stored and edited.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Block {
    Text {
        #[serde(default)]
        heading: String,
        #[serde(default)]
        body: String,
    },
    StatsRun {
        id: Uuid,
        #[serde(default)]
        note: String,
    },
    QueryRun {
        id: Uuid,
        #[serde(default)]
        note: String,
    },
    Copilot {
        id: Uuid,
        #[serde(default)]
        note: String,
    },
}

/// Validate edited blocks (shape and sizes).
pub fn parse_blocks(v: &serde_json::Value) -> Result<Vec<Block>, String> {
    let blocks: Vec<Block> =
        serde_json::from_value(v.clone()).map_err(|e| format!("blocks are not valid: {e}"))?;
    if blocks.len() > MAX_BLOCKS {
        return Err(format!("a report has at most {MAX_BLOCKS} blocks"));
    }
    for b in &blocks {
        let (a, b) = match b {
            Block::Text { heading, body } => {
                (heading.chars().count() > 200, body.chars().count() > 20_000)
            }
            Block::StatsRun { note, .. }
            | Block::QueryRun { note, .. }
            | Block::Copilot { note, .. } => (false, note.chars().count() > 5_000),
        };
        if a || b {
            return Err(
                "a heading has at most 200 characters, a text or note at most 20,000".into(),
            );
        }
    }
    Ok(blocks)
}

/// Starting blocks for a template.
pub fn template_blocks(template: &str) -> Vec<Block> {
    let t = |h: &str, b: &str| Block::Text {
        heading: h.into(),
        body: b.into(),
    };
    match template {
        "research_report" => vec![
            t(
                "Research question",
                "State the question and why it matters.",
            ),
            t(
                "Data",
                "Describe the datasets, how they were collected and any exclusions.",
            ),
            t(
                "Results",
                "Add analyses, queries and copilot answers below, with your interpretation.",
            ),
            t(
                "Discussion",
                "Interpret the findings, including limitations.",
            ),
            t("Conclusion", ""),
        ],
        _ => vec![],
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    /// `S1`, `Q1`, `C1`, …
    pub id: String,
    /// `stats_run`, `query_run` or `copilot`.
    pub kind: String,
    pub ref_id: Uuid,
    pub label: String,
    /// Table → snapshot id read.
    pub snapshots: BTreeMap<String, String>,
    pub sql_sha256: Option<String>,
    pub output_sha256: Option<String>,
    pub engine: Option<serde_json::Value>,
    pub executed_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DocBlock {
    Text {
        heading: String,
        body: String,
    },
    Stats {
        evidence: String,
        note: String,
        analysis: String,
        table: String,
        result: serde_json::Value,
    },
    Query {
        evidence: String,
        note: String,
        sql: String,
        row_count: Option<i64>,
        truncated: Option<bool>,
        columns: Vec<String>,
        preview: Vec<Vec<serde_json::Value>>,
    },
    Copilot {
        evidence: String,
        note: String,
        question: String,
        answer: serde_json::Value,
    },
    Missing {
        kind: String,
        id: Uuid,
        reason: String,
    },
}

/// A resolved report: everything needed to render or audit it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub report_id: Uuid,
    pub project_id: Uuid,
    pub title: String,
    pub status: String,
    pub generated_at: String,
    pub blocks: Vec<DocBlock>,
    pub methods: Vec<String>,
    pub data_versions: Vec<(String, String)>,
    pub caveats: Vec<String>,
    pub evidence: Vec<Evidence>,
}

impl Document {
    /// SHA-256 of the canonical JSON (struct order fixed, maps sorted).
    pub fn sha256(&self) -> String {
        rdl_stats::sha256_hex(&serde_json::to_vec(self).unwrap_or_default())
    }
}

fn snapshots(v: Option<&serde_json::Value>) -> BTreeMap<String, String> {
    v.and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

fn num(v: &serde_json::Value) -> String {
    match v.as_f64() {
        Some(x) if x.abs() >= 1e5 || (x != 0.0 && x.abs() < 1e-3) => format!("{x:.3e}"),
        Some(x) if x.fract() == 0.0 => format!("{x:.0}"),
        Some(x) => format!("{x:.3}"),
        None => "—".into(),
    }
}

fn missing(kind: &str, id: Uuid, reason: impl Into<String>) -> DocBlock {
    DocBlock::Missing {
        kind: kind.into(),
        id,
        reason: reason.into(),
    }
}

/// Resolve a report's blocks into a document (live runs, tenant-scoped).
pub async fn resolve(
    db: &Db,
    storage: &Storage,
    scope: &TenantScope,
    report: &Report,
) -> Result<Document, DbError> {
    let blocks = parse_blocks(&report.blocks).map_err(DbError::Invalid)?;
    let project = report.project_id;
    let mut out = Vec::new();
    let mut evidence: Vec<Evidence> = Vec::new();
    let mut methods = Vec::new();
    let mut caveats = Vec::new();
    let mut versions: BTreeMap<(String, String), ()> = BTreeMap::new();
    let mut seq = (0, 0, 0);
    // A run cited twice is one evidence item.
    let mut cited: BTreeMap<Uuid, String> = BTreeMap::new();
    for b in blocks {
        match b {
            Block::Text { heading, body } => out.push(DocBlock::Text { heading, body }),
            Block::StatsRun { id, note } => {
                let run = match db.get_stats_run(scope, id).await {
                    Ok(r) if r.project_id == project => r,
                    Ok(_) | Err(DbError::NotFound) => {
                        out.push(missing(
                            "stats_run",
                            id,
                            "This analysis is not in the project.",
                        ));
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let Some(result) = run.result.clone().filter(|_| run.status == "succeeded") else {
                    out.push(missing(
                        "stats_run",
                        id,
                        format!("This analysis has no result (status {}).", run.status),
                    ));
                    continue;
                };
                let ev = cited.entry(id).or_insert_with(|| {
                    seq.0 += 1;
                    format!("S{}", seq.0)
                });
                let ev = ev.clone();
                let snaps = snapshots(run.snapshots.as_ref());
                if !evidence.iter().any(|e| e.id == ev) {
                    for (t, s) in &snaps {
                        versions.insert((t.clone(), s.clone()), ());
                    }
                    let method = result["method"]
                        .as_str()
                        .unwrap_or(&run.analysis)
                        .to_string();
                    let checks: Vec<String> = result["assumptions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|a| {
                            let s = match a["passed"].as_bool() {
                                Some(true) => "met",
                                Some(false) => "not met",
                                None => "not tested",
                            };
                            format!("{} ({s})", a["name"].as_str().unwrap_or("check"))
                        })
                        .collect();
                    methods.push(format!(
                        "{ev}: {method} on {} ({}), n = {}{}. Engine {}.",
                        run.table_alias,
                        snaps
                            .iter()
                            .map(|(t, s)| format!("{t} @ {s}"))
                            .collect::<Vec<_>>()
                            .join(", "),
                        num(&result["n"]),
                        if checks.is_empty() {
                            String::new()
                        } else {
                            format!("; assumptions checked: {}", checks.join(", "))
                        },
                        run.engine
                            .as_ref()
                            .and_then(|e| e["engine_version"].as_str())
                            .unwrap_or("?"),
                    ));
                    for w in result["warnings"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|w| w.as_str())
                    {
                        caveats.push(format!("{ev}: {w}"));
                    }
                    evidence.push(Evidence {
                        id: ev.clone(),
                        kind: "stats_run".into(),
                        ref_id: id,
                        label: format!("{method} on {}", run.table_alias),
                        snapshots: snaps,
                        sql_sha256: Some(run.sql_sha256.clone()),
                        output_sha256: run.output_sha256.clone(),
                        engine: run.engine.clone(),
                        executed_at: run.finished_at.map(|t| t.to_rfc3339()),
                    });
                }
                out.push(DocBlock::Stats {
                    evidence: ev,
                    note,
                    analysis: run.analysis,
                    table: run.table_alias,
                    result,
                });
            }
            Block::QueryRun { id, note } => {
                let run = match db.get_query_run(scope, id).await {
                    Ok(r) if r.project_id == project => r,
                    Ok(_) | Err(DbError::NotFound) => {
                        out.push(missing(
                            "query_run",
                            id,
                            "This query is not in the project.",
                        ));
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                if run.status != "succeeded" {
                    out.push(missing(
                        "query_run",
                        id,
                        format!("This query did not succeed (status {}).", run.status),
                    ));
                    continue;
                }
                let ev = cited
                    .entry(id)
                    .or_insert_with(|| {
                        seq.1 += 1;
                        format!("Q{}", seq.1)
                    })
                    .clone();
                let snaps = snapshots(Some(&run.snapshots));
                let columns: Vec<String> = run
                    .columns
                    .as_ref()
                    .and_then(|c| c.as_array())
                    .map(|c| {
                        c.iter()
                            .filter_map(|c| c["name"].as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default();
                let preview = query_preview(storage, scope, &run).await;
                if !evidence.iter().any(|e| e.id == ev) {
                    for (t, s) in &snaps {
                        versions.insert((t.clone(), s.clone()), ());
                    }
                    methods.push(format!(
                        "{ev}: read-only SQL query (SQL SHA-256 {}), {} row(s).",
                        &run.sql_sha256[..12],
                        run.row_count.unwrap_or(0)
                    ));
                    if run.truncated == Some(true) {
                        caveats.push(format!(
                            "{ev}: the query result was truncated at the row limit."
                        ));
                    }
                    evidence.push(Evidence {
                        id: ev.clone(),
                        kind: "query_run".into(),
                        ref_id: id,
                        label: "SQL query".into(),
                        snapshots: snaps,
                        sql_sha256: Some(run.sql_sha256.clone()),
                        output_sha256: None,
                        engine: None,
                        executed_at: run.finished_at.map(|t| t.to_rfc3339()),
                    });
                }
                out.push(DocBlock::Query {
                    evidence: ev,
                    note,
                    sql: run.sql_text,
                    row_count: run.row_count,
                    truncated: run.truncated,
                    columns,
                    preview,
                });
            }
            Block::Copilot { id, note } => {
                let run = match db.get_ai_run(scope, id).await {
                    Ok(r) if r.project_id == project => r,
                    Ok(_) | Err(DbError::NotFound) => {
                        out.push(missing(
                            "copilot",
                            id,
                            "This copilot answer is not in the project.",
                        ));
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let Some(answer) = run.answer.clone().filter(|_| run.status == "succeeded") else {
                    out.push(missing(
                        "copilot",
                        id,
                        format!("This question has no answer (status {}).", run.status),
                    ));
                    continue;
                };
                let ev = cited
                    .entry(id)
                    .or_insert_with(|| {
                        seq.2 += 1;
                        format!("C{}", seq.2)
                    })
                    .clone();
                if !evidence.iter().any(|e| e.id == ev) {
                    let e1 = &answer["evidence"][0];
                    let snaps = snapshots(Some(&e1["snapshots"]));
                    for (t, s) in &snaps {
                        versions.insert((t.clone(), s.clone()), ());
                    }
                    let unverified = answer["unverified_claims"].as_i64().unwrap_or(0);
                    methods.push(format!(
                        "{ev}: AI-assisted analysis. A model proposed the plan and SQL; a researcher approved it before it ran; result claims were checked against the query output."
                    ));
                    if unverified > 0 {
                        caveats.push(format!(
                            "{ev}: {unverified} claim(s) could not be checked against the data."
                        ));
                    }
                    for l in answer["limitations"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|l| l.as_str())
                    {
                        caveats.push(format!("{ev}: {l}"));
                    }
                    evidence.push(Evidence {
                        id: ev.clone(),
                        kind: "copilot".into(),
                        ref_id: id,
                        label: "Copilot answer".into(),
                        snapshots: snaps,
                        sql_sha256: e1["sql_sha256"].as_str().map(String::from),
                        output_sha256: e1["output_sha256"].as_str().map(String::from),
                        engine: None,
                        executed_at: Some(run.updated_at.to_rfc3339()),
                    });
                }
                out.push(DocBlock::Copilot {
                    evidence: ev,
                    note,
                    question: run.question,
                    answer,
                });
            }
        }
    }
    for b in &out {
        if let DocBlock::Missing { reason, .. } = b {
            caveats.push(format!("Missing from the report: {reason}"));
        }
    }
    Ok(Document {
        report_id: report.id,
        project_id: project,
        title: report.title.clone(),
        status: report.status.clone(),
        generated_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        blocks: out,
        methods,
        data_versions: versions.into_keys().collect(),
        caveats,
        evidence,
    })
}

async fn query_preview(
    storage: &Storage,
    scope: &TenantScope,
    run: &rdl_db::QueryRun,
) -> Vec<Vec<serde_json::Value>> {
    let Ok(key) = rdl_lake::runs::result_key(scope, ProjectId(run.project_id), run.id) else {
        return vec![];
    };
    if run.result_key.as_deref() != Some(key.as_str()) {
        return vec![];
    }
    let Ok(bytes) = storage.get(&key).await else {
        return vec![];
    };
    let Ok(f) = tempfile::NamedTempFile::new() else {
        return vec![];
    };
    if std::fs::write(f.path(), &bytes).is_err() {
        return vec![];
    }
    rdl_lake::query::read_result_page(f.path(), 0, PREVIEW_ROWS).unwrap_or_default()
}

#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    #[error("{0}")]
    Io(String),
}

/// A reproducibility bundle (US-9.5): report (Markdown, HTML, JSON), and per
/// statistical run its result, input (when exports are allowed) and
/// reproduction script; per query its SQL; a manifest with every file's hash.
pub async fn bundle(
    db: &Db,
    storage: &Storage,
    scope: &TenantScope,
    doc: &Document,
    document_sha256: &str,
    include_inputs: bool,
    blocked_tables: &[String],
) -> Result<Vec<u8>, BundleError> {
    let io = |e: &dyn std::fmt::Display| BundleError::Io(e.to_string());
    let mut files: Vec<(String, Vec<u8>)> = vec![
        (
            "report.md".into(),
            to_markdown(doc, Some(document_sha256)).into_bytes(),
        ),
        (
            "report.html".into(),
            to_html(doc, Some(document_sha256)).into_bytes(),
        ),
        (
            "document.json".into(),
            serde_json::to_vec_pretty(doc).map_err(|e| io(&e))?,
        ),
    ];
    let mut notes = Vec::new();
    for b in &doc.blocks {
        match b {
            DocBlock::Stats {
                evidence, result, ..
            } => {
                let ev = doc.evidence.iter().find(|e| &e.id == evidence);
                let Some(ev) = ev else { continue };
                if files
                    .iter()
                    .any(|(p, _)| p == &format!("stats/{evidence}/result.json"))
                {
                    continue;
                }
                files.push((
                    format!("stats/{evidence}/result.json"),
                    serde_json::to_vec_pretty(result).map_err(|e| io(&e))?,
                ));
                match db.get_stats_run(scope, ev.ref_id).await {
                    Ok(run) => {
                        files.push((format!("stats/{evidence}/reproduce.py"), rdl_stats::reproduction_script(&run).into_bytes()));
                        if include_inputs && blocked_tables.contains(&run.table_alias) {
                            notes.push(format!("{evidence}: the input is withheld: its table's sensitivity label does not allow downloads."));
                        } else if include_inputs {
                            match stats_input_csv(storage, scope, &run).await {
                                Some(csv) => files.push((format!("stats/{evidence}/input.csv"), csv)),
                                None => notes.push(format!("{evidence}: the input is no longer available.")),
                            }
                        }
                    }
                    Err(_) => notes.push(format!("{evidence}: the run is no longer available; result.json is from the report.")),
                }
            }
            DocBlock::Query { evidence, sql, .. }
                if !files
                    .iter()
                    .any(|(p, _)| p == &format!("queries/{evidence}.sql")) =>
            {
                files.push((
                    format!("queries/{evidence}.sql"),
                    format!("{sql}\n").into_bytes(),
                ));
            }
            _ => {}
        }
    }
    if !include_inputs {
        notes.push(
            "Inputs are not included: downloading data is turned off for this workspace.".into(),
        );
    }
    let manifest = serde_json::json!({
        "report_id": doc.report_id,
        "title": doc.title,
        "status": doc.status,
        "document_sha256": document_sha256,
        "generated_at": doc.generated_at,
        "evidence": doc.evidence,
        "files": files.iter().map(|(p, b)| serde_json::json!({ "path": p, "bytes": b.len(), "sha256": rdl_stats::sha256_hex(b) })).collect::<Vec<_>>(),
        "notes": notes,
    });
    files.push((
        "manifest.json".into(),
        serde_json::to_vec_pretty(&manifest).map_err(|e| io(&e))?,
    ));
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (path, bytes) in &files {
        w.start_file(path.as_str(), opts).map_err(|e| io(&e))?;
        w.write_all(bytes).map_err(|e| io(&e))?;
    }
    Ok(w.finish().map_err(|e| io(&e))?.into_inner())
}

async fn stats_input_csv(
    storage: &Storage,
    scope: &TenantScope,
    run: &rdl_db::StatsRun,
) -> Option<Vec<u8>> {
    let key = rdl_stats::input_key(scope, ProjectId(run.project_id), run.id).ok()?;
    if run.input_key.as_deref() != Some(key.as_str()) {
        return None;
    }
    let bytes = storage.get(&key).await.ok()?;
    let f = tempfile::NamedTempFile::new().ok()?;
    std::fs::write(f.path(), &bytes).ok()?;
    let mut out = Vec::new();
    rdl_lake::query::write_result_csv(f.path(), &mut out).ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn blocks_are_validated() {
        let id = Uuid::now_v7();
        let ok =
            json!([{"type": "text", "heading": "H", "body": "B"}, {"type": "stats_run", "id": id}]);
        assert_eq!(parse_blocks(&ok).unwrap().len(), 2);
        assert!(parse_blocks(&json!([{"type": "shell", "cmd": "x"}])).is_err());
        assert!(parse_blocks(&json!([{"type": "text", "body": "x", "script": "y"}])).is_err());
        assert!(parse_blocks(&json!([{"type": "text", "heading": "h".repeat(201)}])).is_err());
        assert!(parse_blocks(&json!({})).is_err());
        assert_eq!(template_blocks("research_report").len(), 5);
        assert!(template_blocks("blank").is_empty());
    }
}
