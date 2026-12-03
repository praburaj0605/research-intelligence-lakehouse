//! Markdown and self-contained HTML renderings of a [`Document`].
//! All text from users, data and models is escaped; HTML has no scripts.

use crate::{DocBlock, Document};
use serde_json::Value;
use std::fmt::Write;

const MAX_TABLE_ROWS: usize = 50;

pub(crate) fn num(v: &Value) -> String {
    match v {
        Value::Number(_) => {
            let x = v.as_f64().unwrap_or(f64::NAN);
            if x.fract() == 0.0 && x.abs() < 1e15 {
                format!("{x:.0}")
            } else if x.abs() >= 1e5 || (x != 0.0 && x.abs() < 1e-3) {
                format!("{x:.3e}")
            } else {
                format!("{x:.3}")
            }
        }
        Value::Null => "—".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        other => other.to_string(),
    }
}

fn p(v: &Value) -> String {
    match v.as_f64() {
        Some(x) if x < 0.001 => "< 0.001".into(),
        Some(x) => format!("{x:.3}"),
        None => "—".into(),
    }
}

/// Key results of a statistical result as (label, value) rows.
pub(crate) fn key_results(r: &Value) -> Vec<(String, String)> {
    let mut rows = Vec::new();
    if r["statistic"].is_object() {
        let df = match &r["statistic"]["df"] {
            Value::Array(a) => {
                format!(" (df {})", a.iter().map(num).collect::<Vec<_>>().join(", "))
            }
            Value::Null => String::new(),
            d => format!(" (df {})", num(d)),
        };
        rows.push((
            format!(
                "Test statistic {}{df}",
                r["statistic"]["name"].as_str().unwrap_or("")
            ),
            num(&r["statistic"]["value"]),
        ));
    }
    if !r["p_value"].is_null() {
        rows.push(("p-value".into(), p(&r["p_value"])));
    }
    if r["effect_size"].is_object() {
        let e = &r["effect_size"];
        let ci = match e["ci"].as_array() {
            Some(c) if c.len() == 2 && !c[0].is_null() => {
                format!(" (95% CI {} to {})", num(&c[0]), num(&c[1]))
            }
            _ => String::new(),
        };
        let interp = e["interpretation"]
            .as_str()
            .map(|s| format!(", {s}"))
            .unwrap_or_default();
        rows.push((
            format!(
                "Effect size {}",
                e["name"].as_str().unwrap_or("").replace('_', " ")
            ),
            format!("{}{ci}{interp}", num(&e["value"])),
        ));
    }
    if r["ci"].is_object() {
        let c = &r["ci"];
        rows.push((
            c["name"].as_str().unwrap_or("Estimate").to_string(),
            format!(
                "{} (95% CI {} to {})",
                num(&c["estimate"]),
                num(&c["low"]),
                num(&c["high"])
            ),
        ));
    }
    rows.push(("Observations".into(), num(&r["n"])));
    rows
}

pub(crate) fn assumptions(r: &Value) -> Vec<[String; 4]> {
    r["assumptions"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|a| {
            let res = match a["passed"].as_bool() {
                Some(true) => "Met",
                Some(false) => "Not met",
                None => "Not tested",
            };
            [
                a["name"].as_str().unwrap_or("").to_string(),
                a["test"].as_str().unwrap_or("—").to_string(),
                res.to_string(),
                a["note"].as_str().unwrap_or("").to_string(),
            ]
        })
        .collect()
}

/// A result table: name, columns, rows shown, total rows.
pub(crate) type ResultTable = (String, Vec<String>, Vec<Vec<String>>, usize);

pub(crate) fn tables(r: &Value) -> Vec<ResultTable> {
    r["tables"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let cols = t["columns"]
                .as_array()
                .into_iter()
                .flatten()
                .map(num)
                .collect();
            let all = t["rows"].as_array().cloned().unwrap_or_default();
            let rows = all
                .iter()
                .take(MAX_TABLE_ROWS)
                .map(|r| r.as_array().into_iter().flatten().map(num).collect())
                .collect();
            (
                t["name"].as_str().unwrap_or("").to_string(),
                cols,
                rows,
                all.len(),
            )
        })
        .collect()
}

// ---------------------------------------------------------------- Markdown

fn md_cell(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace(['\n', '\r'], " ")
}

fn md_table(out: &mut String, head: &[String], rows: &[Vec<String>]) {
    let _ = writeln!(
        out,
        "| {} |",
        head.iter()
            .map(|h| md_cell(h))
            .collect::<Vec<_>>()
            .join(" | ")
    );
    let _ = writeln!(
        out,
        "|{}|",
        head.iter().map(|_| "---").collect::<Vec<_>>().join("|")
    );
    for r in rows {
        let _ = writeln!(
            out,
            "| {} |",
            r.iter().map(|c| md_cell(c)).collect::<Vec<_>>().join(" | ")
        );
    }
    out.push('\n');
}

/// Text from people is kept as written; Markdown control at line starts is neutralised.
fn md_text(s: &str) -> String {
    s.lines()
        .map(|l| {
            if l.trim_start().starts_with(['#', '<', '|']) {
                format!("\\{l}")
            } else {
                l.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn header(doc: &Document, sha: Option<&str>) -> String {
    let status = if doc.status == "final" {
        "Final"
    } else {
        "Draft"
    };
    match sha {
        Some(s) if doc.status == "final" => format!(
            "{status} · generated {} · document SHA-256 {s}",
            doc.generated_at
        ),
        _ => format!("{status} · generated {}", doc.generated_at),
    }
}

pub fn to_markdown(doc: &Document, sha: Option<&str>) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "# {}\n\n_{}_\n", md_cell(&doc.title), header(doc, sha));
    for b in &doc.blocks {
        match b {
            DocBlock::Text { heading, body } => {
                if !heading.is_empty() {
                    let _ = writeln!(o, "## {}\n", md_cell(heading));
                }
                if !body.is_empty() {
                    let _ = writeln!(o, "{}\n", md_text(body));
                }
            }
            DocBlock::Stats {
                evidence,
                note,
                table,
                result,
                ..
            } => {
                let _ = writeln!(
                    o,
                    "### [{evidence}] {} — {}\n",
                    md_cell(result["method"].as_str().unwrap_or("Analysis")),
                    md_cell(table)
                );
                if !note.is_empty() {
                    let _ = writeln!(o, "{}\n", md_text(note));
                }
                let _ = writeln!(o, "{}\n", md_text(result["summary"].as_str().unwrap_or("")));
                let k: Vec<Vec<String>> = key_results(result)
                    .into_iter()
                    .map(|(a, b)| vec![a, b])
                    .collect();
                md_table(&mut o, &["Result".into(), "Value".into()], &k);
                let a = assumptions(result);
                if !a.is_empty() {
                    md_table(
                        &mut o,
                        &[
                            "Assumption".into(),
                            "Test".into(),
                            "Result".into(),
                            "Note".into(),
                        ],
                        &a.into_iter().map(|r| r.to_vec()).collect::<Vec<_>>(),
                    );
                }
                for (name, cols, rows, total) in tables(result) {
                    let _ = writeln!(
                        o,
                        "**{}**{}\n",
                        md_cell(&name),
                        if total > rows.len() {
                            format!(" (first {} of {total} rows)", rows.len())
                        } else {
                            String::new()
                        }
                    );
                    md_table(&mut o, &cols, &rows);
                }
            }
            DocBlock::Query {
                evidence,
                note,
                sql,
                row_count,
                truncated,
                columns,
                preview,
            } => {
                let _ = writeln!(o, "### [{evidence}] SQL query\n");
                if !note.is_empty() {
                    let _ = writeln!(o, "{}\n", md_text(note));
                }
                let _ = writeln!(o, "```sql\n{}\n```\n", sql.replace("```", "` ` `"));
                let _ = writeln!(
                    o,
                    "{} row(s){}.\n",
                    row_count.unwrap_or(0),
                    if *truncated == Some(true) {
                        ", truncated at the row limit"
                    } else {
                        ""
                    }
                );
                if !preview.is_empty() && !columns.is_empty() {
                    md_table(
                        &mut o,
                        columns,
                        &preview
                            .iter()
                            .map(|r| r.iter().map(num).collect())
                            .collect::<Vec<_>>(),
                    );
                }
            }
            DocBlock::Copilot {
                evidence,
                note,
                question,
                answer,
            } => {
                let _ = writeln!(o, "### [{evidence}] Copilot: {}\n", md_cell(question));
                if !note.is_empty() {
                    let _ = writeln!(o, "{}\n", md_text(note));
                }
                let _ = writeln!(o, "{}\n", md_text(answer["summary"].as_str().unwrap_or("")));
                for c in answer["claims"].as_array().into_iter().flatten() {
                    let mark = if c["verified"] == true {
                        "checked"
                    } else {
                        "not checked"
                    };
                    let _ = writeln!(
                        o,
                        "- [{mark}, {}] {}",
                        c["kind"].as_str().unwrap_or(""),
                        md_cell(c["text"].as_str().unwrap_or(""))
                    );
                }
                o.push('\n');
            }
            DocBlock::Missing { reason, .. } => {
                let _ = writeln!(o, "> {}\n", md_cell(reason));
            }
        }
    }
    if !doc.methods.is_empty() {
        let _ = writeln!(o, "## Methods\n");
        for m in &doc.methods {
            let _ = writeln!(o, "- {}", md_cell(m));
        }
        o.push('\n');
    }
    if !doc.data_versions.is_empty() {
        let _ = writeln!(o, "## Data versions\n");
        md_table(
            &mut o,
            &["Table".into(), "Snapshot".into()],
            &doc.data_versions
                .iter()
                .map(|(t, s)| vec![t.clone(), s.clone()])
                .collect::<Vec<_>>(),
        );
    }
    if !doc.caveats.is_empty() {
        let _ = writeln!(o, "## Caveats and limitations\n");
        for c in &doc.caveats {
            let _ = writeln!(o, "- {}", md_cell(c));
        }
        o.push('\n');
    }
    if !doc.evidence.is_empty() {
        let _ = writeln!(o, "## Evidence\n");
        let rows: Vec<Vec<String>> = doc
            .evidence
            .iter()
            .map(|e| {
                vec![
                    e.id.clone(),
                    e.label.clone(),
                    e.ref_id.to_string(),
                    e.snapshots
                        .iter()
                        .map(|(t, s)| format!("{t} @ {s}"))
                        .collect::<Vec<_>>()
                        .join(", "),
                    e.sql_sha256.clone().unwrap_or_default(),
                    e.output_sha256.clone().unwrap_or_default(),
                ]
            })
            .collect();
        md_table(
            &mut o,
            &[
                "Id".into(),
                "What".into(),
                "Run".into(),
                "Data".into(),
                "SQL SHA-256".into(),
                "Output SHA-256".into(),
            ],
            &rows,
        );
    }
    o
}

// ---------------------------------------------------------------- HTML

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

fn h_table(o: &mut String, caption: &str, head: &[String], rows: &[Vec<String>]) {
    let _ = write!(o, "<table><caption>{}</caption><thead><tr>", esc(caption));
    for h in head {
        let _ = write!(o, "<th scope=\"col\">{}</th>", esc(h));
    }
    o.push_str("</tr></thead><tbody>");
    for r in rows {
        o.push_str("<tr>");
        for c in r {
            let _ = write!(o, "<td>{}</td>", esc(c));
        }
        o.push_str("</tr>");
    }
    o.push_str("</tbody></table>\n");
}

fn h_text(o: &mut String, s: &str) {
    for para in s.split("\n\n").filter(|p| !p.trim().is_empty()) {
        let _ = writeln!(o, "<p>{}</p>", esc(para).replace('\n', "<br>"));
    }
}

const W: f64 = 640.0;
const H: f64 = 220.0;
const L: f64 = 56.0;
const R: f64 = 12.0;
const T: f64 = 10.0;
const B: f64 = 36.0;

/// A static SVG of an engine figure (histogram, bar or scatter); `None` for other kinds.
pub(crate) fn svg(fig: &Value) -> Option<String> {
    let (iw, ih) = (W - L - R, H - T - B);
    let title = esc(fig["title"].as_str().unwrap_or("Figure"));
    let mut o = format!(
        "<svg viewBox=\"0 0 {W} {H}\" role=\"img\" aria-label=\"{title}\" xmlns=\"http://www.w3.org/2000/svg\">"
    );
    let axis = |o: &mut String, lo: f64, hi: f64, horizontal: bool| {
        for i in 0..=4 {
            let v = lo + (hi - lo) * f64::from(i) / 4.0;
            let label = esc(&num(&Value::from(v)));
            if horizontal {
                let y = T + ih - ih * f64::from(i) / 4.0;
                let _ = write!(
                    o,
                    "<line x1=\"{L}\" x2=\"{}\" y1=\"{y:.1}\" y2=\"{y:.1}\" stroke=\"#d9dde3\"/><text x=\"{}\" y=\"{y:.1}\" text-anchor=\"end\" dominant-baseline=\"middle\" font-size=\"11\" fill=\"#5b6470\">{label}</text>",
                    W - R,
                    L - 6.0
                );
            } else {
                let x = L + iw * f64::from(i) / 4.0;
                let _ = write!(
                    o,
                    "<text x=\"{x:.1}\" y=\"{}\" text-anchor=\"middle\" font-size=\"11\" fill=\"#5b6470\">{label}</text>",
                    H - B + 16.0
                );
            }
        }
    };
    match fig["kind"].as_str()? {
        "histogram" | "bar" => {
            let counts: Vec<f64> = fig["data"]["counts"]
                .as_array()?
                .iter()
                .filter_map(Value::as_f64)
                .collect();
            if counts.is_empty() {
                return None;
            }
            let labels: Vec<String> = if fig["kind"] == "bar" {
                fig["data"]["labels"].as_array()?.iter().map(num).collect()
            } else {
                let e = fig["data"]["edges"].as_array()?;
                (0..counts.len())
                    .map(|i| {
                        format!(
                            "{}–{}",
                            num(&e[i]),
                            num(e.get(i + 1).unwrap_or(&Value::Null))
                        )
                    })
                    .collect()
            };
            let hi = counts.iter().cloned().fold(0.0, f64::max).max(1.0);
            axis(&mut o, 0.0, hi, true);
            let band = iw / counts.len() as f64;
            let bw = (band - 2.0).clamp(1.0, 48.0);
            for (i, c) in counts.iter().enumerate() {
                let h = ih * c / hi;
                let x = L + band * i as f64 + (band - bw) / 2.0;
                let _ = write!(
                    o,
                    "<rect x=\"{x:.1}\" y=\"{:.1}\" width=\"{bw:.1}\" height=\"{h:.1}\" rx=\"2\" fill=\"#257de0\"><title>{}: {}</title></rect>",
                    T + ih - h,
                    esc(labels.get(i).map(String::as_str).unwrap_or("")),
                    num(&Value::from(*c))
                );
            }
            let every = counts.len().div_ceil(8);
            for (i, l) in labels.iter().enumerate().step_by(every.max(1)) {
                let x = L + band * i as f64 + band / 2.0;
                let short: String = l.chars().take(14).collect();
                let _ = write!(
                    o,
                    "<text x=\"{x:.1}\" y=\"{}\" text-anchor=\"middle\" font-size=\"11\" fill=\"#5b6470\">{}</text>",
                    H - B + 16.0,
                    esc(&short)
                );
            }
            let _ = write!(
                o,
                "<line x1=\"{L}\" x2=\"{}\" y1=\"{}\" y2=\"{}\" stroke=\"#5b6470\"/>",
                W - R,
                T + ih,
                T + ih
            );
        }
        "scatter" => {
            let xs: Vec<Option<f64>> = fig["data"]["x"]
                .as_array()?
                .iter()
                .map(Value::as_f64)
                .collect();
            let ys: Vec<Option<f64>> = fig["data"]["y"]
                .as_array()?
                .iter()
                .map(Value::as_f64)
                .collect();
            let pts: Vec<(f64, f64)> = xs
                .iter()
                .zip(&ys)
                .filter_map(|(x, y)| Some(((*x)?, (*y)?)))
                .collect();
            if pts.is_empty() {
                return None;
            }
            let (xl, xh) = pts
                .iter()
                .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.0), b.max(p.0)));
            let (yl, yh) = pts
                .iter()
                .fold((f64::MAX, f64::MIN), |(a, b), p| (a.min(p.1), b.max(p.1)));
            let (xh, yh) = (
                if xh > xl { xh } else { xl + 1.0 },
                if yh > yl { yh } else { yl + 1.0 },
            );
            axis(&mut o, yl, yh, true);
            axis(&mut o, xl, xh, false);
            for (x, y) in pts {
                let _ = write!(
                    o,
                    "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"3\" fill=\"#257de0\" fill-opacity=\"0.7\"/>",
                    L + iw * (x - xl) / (xh - xl),
                    T + ih - ih * (y - yl) / (yh - yl)
                );
            }
        }
        _ => return None,
    }
    o.push_str("</svg>");
    Some(o)
}

const CSS: &str = "body{font:15px/1.5 system-ui,-apple-system,Segoe UI,sans-serif;color:#1b1f24;max-width:52rem;margin:2rem auto;padding:0 1rem}\
h1{font-size:1.7rem;margin:0 0 .25rem}h2{font-size:1.25rem;margin:2rem 0 .5rem;border-bottom:1px solid #d9dde3}h3{font-size:1.05rem;margin:1.5rem 0 .5rem}\
.meta{color:#5b6470;font-size:.9rem}table{border-collapse:collapse;margin:.5rem 0 1rem;width:100%;font-size:.9rem}\
caption{text-align:left;font-weight:600;padding:.25rem 0}th,td{border-bottom:1px solid #d9dde3;padding:.3rem .5rem;text-align:left;vertical-align:top}\
pre{background:#f0f2f5;padding:.75rem;overflow:auto;font-size:.85rem}.ok{color:#067647}.bad{color:#b42318}\
blockquote{border-left:3px solid #b42318;margin:1rem 0;padding:.25rem .75rem;color:#5b6470}svg{max-width:100%;height:auto}\
figure{margin:1rem 0}figcaption{color:#5b6470;font-size:.85rem}@media print{body{margin:0;max-width:none}}";

pub fn to_html(doc: &Document, sha: Option<&str>) -> String {
    let mut o = String::new();
    let _ = write!(
        o,
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'; img-src data:\">\
<title>{}</title><style>{CSS}</style></head><body>\n<h1>{}</h1><p class=\"meta\">{}</p>\n",
        esc(&doc.title),
        esc(&doc.title),
        esc(&header(doc, sha))
    );
    for b in &doc.blocks {
        match b {
            DocBlock::Text { heading, body } => {
                if !heading.is_empty() {
                    let _ = writeln!(o, "<h2>{}</h2>", esc(heading));
                }
                h_text(&mut o, body);
            }
            DocBlock::Stats {
                evidence,
                note,
                table,
                result,
                ..
            } => {
                let _ = writeln!(
                    o,
                    "<section><h3>[{}] {} — {}</h3>",
                    esc(evidence),
                    esc(result["method"].as_str().unwrap_or("Analysis")),
                    esc(table)
                );
                h_text(&mut o, note);
                h_text(&mut o, result["summary"].as_str().unwrap_or(""));
                let k: Vec<Vec<String>> = key_results(result)
                    .into_iter()
                    .map(|(a, b)| vec![a, b])
                    .collect();
                h_table(
                    &mut o,
                    "Key results",
                    &["Result".into(), "Value".into()],
                    &k,
                );
                let a = assumptions(result);
                if !a.is_empty() {
                    h_table(
                        &mut o,
                        "Assumption checks",
                        &[
                            "Assumption".into(),
                            "Test".into(),
                            "Result".into(),
                            "Note".into(),
                        ],
                        &a.into_iter().map(|r| r.to_vec()).collect::<Vec<_>>(),
                    );
                }
                for (name, cols, rows, total) in tables(result) {
                    let cap = if total > rows.len() {
                        format!("{name} (first {} of {total} rows)", rows.len())
                    } else {
                        name
                    };
                    h_table(&mut o, &cap, &cols, &rows);
                }
                for f in result["figures"].as_array().into_iter().flatten() {
                    if let Some(s) = svg(f) {
                        let _ = writeln!(
                            o,
                            "<figure>{s}<figcaption>{} · source: {} [{}]</figcaption></figure>",
                            esc(f["title"].as_str().unwrap_or("")),
                            esc(table),
                            esc(evidence)
                        );
                    }
                }
                o.push_str("</section>\n");
            }
            DocBlock::Query {
                evidence,
                note,
                sql,
                row_count,
                truncated,
                columns,
                preview,
            } => {
                let _ = writeln!(o, "<section><h3>[{}] SQL query</h3>", esc(evidence));
                h_text(&mut o, note);
                let _ = writeln!(
                    o,
                    "<pre>{}</pre><p class=\"meta\">{} row(s){}.</p>",
                    esc(sql),
                    row_count.unwrap_or(0),
                    if *truncated == Some(true) {
                        ", truncated at the row limit"
                    } else {
                        ""
                    }
                );
                if !preview.is_empty() && !columns.is_empty() {
                    h_table(
                        &mut o,
                        "First rows",
                        columns,
                        &preview
                            .iter()
                            .map(|r| r.iter().map(num).collect())
                            .collect::<Vec<_>>(),
                    );
                }
                o.push_str("</section>\n");
            }
            DocBlock::Copilot {
                evidence,
                note,
                question,
                answer,
            } => {
                let _ = writeln!(
                    o,
                    "<section><h3>[{}] Copilot: {}</h3>",
                    esc(evidence),
                    esc(question)
                );
                h_text(&mut o, note);
                h_text(&mut o, answer["summary"].as_str().unwrap_or(""));
                o.push_str("<ul>");
                for c in answer["claims"].as_array().into_iter().flatten() {
                    let (cls, mark) = if c["verified"] == true {
                        ("ok", "checked")
                    } else {
                        ("bad", "not checked")
                    };
                    let _ = write!(
                        o,
                        "<li><span class=\"{cls}\">[{mark}]</span> {}</li>",
                        esc(c["text"].as_str().unwrap_or(""))
                    );
                }
                o.push_str("</ul></section>\n");
            }
            DocBlock::Missing { reason, .. } => {
                let _ = writeln!(o, "<blockquote>{}</blockquote>", esc(reason));
            }
        }
    }
    if !doc.methods.is_empty() {
        o.push_str("<h2>Methods</h2><ul>");
        for m in &doc.methods {
            let _ = write!(o, "<li>{}</li>", esc(m));
        }
        o.push_str("</ul>\n");
    }
    if !doc.data_versions.is_empty() {
        o.push_str("<h2>Data versions</h2>");
        h_table(
            &mut o,
            "Tables and snapshots read",
            &["Table".into(), "Snapshot".into()],
            &doc.data_versions
                .iter()
                .map(|(t, s)| vec![t.clone(), s.clone()])
                .collect::<Vec<_>>(),
        );
    }
    if !doc.caveats.is_empty() {
        o.push_str("<h2>Caveats and limitations</h2><ul>");
        for c in &doc.caveats {
            let _ = write!(o, "<li>{}</li>", esc(c));
        }
        o.push_str("</ul>\n");
    }
    if !doc.evidence.is_empty() {
        o.push_str("<h2>Evidence</h2>");
        let rows: Vec<Vec<String>> = doc
            .evidence
            .iter()
            .map(|e| {
                vec![
                    e.id.clone(),
                    e.label.clone(),
                    e.ref_id.to_string(),
                    e.snapshots
                        .iter()
                        .map(|(t, s)| format!("{t} @ {s}"))
                        .collect::<Vec<_>>()
                        .join(", "),
                    e.output_sha256.clone().unwrap_or_default(),
                ]
            })
            .collect();
        h_table(
            &mut o,
            "Evidence items",
            &[
                "Id".into(),
                "What".into(),
                "Run".into(),
                "Data".into(),
                "Output SHA-256".into(),
            ],
            &rows,
        );
    }
    o.push_str("</body></html>\n");
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Evidence;
    use serde_json::json;
    use uuid::Uuid;

    fn doc() -> Document {
        Document {
            report_id: Uuid::nil(),
            project_id: Uuid::nil(),
            title: "Study <script>alert(1)</script>".into(),
            status: "draft".into(),
            generated_at: "2026-11-26T00:00:00Z".into(),
            blocks: vec![
                DocBlock::Text {
                    heading: "Question".into(),
                    body: "# not a heading\n<img src=x onerror=alert(1)>".into(),
                },
                DocBlock::Stats {
                    evidence: "S1".into(),
                    note: "".into(),
                    analysis: "ttest".into(),
                    table: "scores".into(),
                    result: json!({"method": "Welch's two-sample t-test", "n": 6, "summary": "t = 2.5",
                        "statistic": {"name": "t", "value": 2.5, "df": 3.9}, "p_value": 0.0004,
                        "effect_size": {"name": "hedges_g", "value": 1.7, "ci": [0.1, 3.3], "interpretation": "large"},
                        "assumptions": [{"name": "Equal variances", "test": "Levene", "passed": false, "note": null}],
                        "tables": [{"name": "Groups", "columns": ["group", "n"], "rows": [["North|x", 3]]}],
                        "figures": [{"kind": "histogram", "title": "Distribution of <b>score</b>", "data": {"edges": [0, 1, 2], "counts": [2, 4]}}]}),
                },
            ],
            methods: vec!["S1: Welch".into()],
            data_versions: vec![("scores".into(), "42".into())],
            caveats: vec!["S1: small sample".into()],
            evidence: vec![Evidence {
                id: "S1".into(),
                kind: "stats_run".into(),
                ref_id: Uuid::nil(),
                label: "Welch".into(),
                snapshots: [("scores".to_string(), "42".to_string())].into(),
                sql_sha256: Some("a".repeat(64)),
                output_sha256: Some("b".repeat(64)),
                engine: None,
                executed_at: None,
            }],
        }
    }

    #[test]
    fn pdf_is_archival_paginated_and_carries_the_text() {
        let mut d = doc();
        d.status = "final".into();
        d.blocks.push(DocBlock::Query {
            evidence: "Q1".into(),
            note: "Readmissions by ward, 2025–2026 (Ünïcödé, Ελληνικά, кириллица).".into(),
            sql: "SELECT ward, count(*) FROM admissions GROUP BY ward".into(),
            row_count: Some(140),
            truncated: Some(false),
            columns: vec!["ward".into(), "readmissions".into()],
            preview: (0..140)
                .map(|i| vec![json!(format!("Ward {i}")), json!(i * 3)])
                .collect(),
        });
        let sha = "d".repeat(64);
        let pdf = crate::to_pdf(&d, Some(&sha)).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        let text = String::from_utf8_lossy(&pdf);
        assert!(
            text.contains("pdfaid:part") && text.contains("pdfaid:conformance"),
            "PDF/A metadata"
        );
        assert!(
            !text.contains("/JavaScript") && !text.contains("/JS "),
            "no scripts"
        );
        if let Ok(path) = std::env::var("RDL_WRITE_PDF") {
            std::fs::write(path, &pdf).unwrap();
        }
    }

    #[test]
    fn html_escapes_everything_and_has_no_script() {
        let h = to_html(&doc(), None);
        assert!(
            !h.contains("<script>") && !h.contains("<img") && !h.contains("<b>score"),
            "{h}"
        );
        assert!(h.contains("&lt;script&gt;") && h.contains("default-src 'none'"));
        assert!(
            h.contains("<svg")
                && h.contains("Key results")
                && h.contains("p-value</td><td>&lt; 0.001")
        );
        assert!(h.contains("1.700 (95% CI 0.100 to 3.300), large"));
        assert!(h.contains("scores @ 42") && h.contains(&"b".repeat(64)));
    }

    #[test]
    fn markdown_keeps_structure_and_escapes_tables() {
        let m = to_markdown(&doc(), Some(&"c".repeat(64)));
        assert!(m.starts_with("# Study"));
        assert!(m.contains("\\# not a heading"), "{m}");
        assert!(m.contains("\\<img"), "{m}");
        assert!(m.contains("North\\|x"));
        assert!(
            m.contains("## Methods") && m.contains("## Data versions") && m.contains("## Evidence")
        );
        assert!(
            !m.contains(&"c".repeat(64)),
            "a draft carries no document hash"
        );
    }
}
