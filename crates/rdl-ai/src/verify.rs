//! Deterministic checks on model answers (doc 03 §7): every claim cites
//! evidence that exists, and every number in a result claim appears in the
//! evidence. Unverified claims are kept but flagged, never silently passed.

use serde_json::{Value, json};

/// What the model saw: result columns, the rows shown and the total count.
pub struct Evidence {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Value>>,
    pub row_count: usize,
}

impl Evidence {
    /// A statistics result as evidence: one row per value (`field`, `value`),
    /// so its numbers can be checked like a query result's. `row_count` is
    /// the analysis's number of observations.
    pub fn from_result(result: &Value) -> Self {
        fn walk(path: &str, v: &Value, out: &mut Vec<Vec<Value>>) {
            match v {
                Value::Object(m) => {
                    for (k, x) in m {
                        let p = if path.is_empty() {
                            k.clone()
                        } else {
                            format!("{path}.{k}")
                        };
                        walk(&p, x, out);
                    }
                }
                Value::Array(a) => {
                    for (i, x) in a.iter().enumerate().take(500) {
                        walk(&format!("{path}[{i}]"), x, out);
                    }
                }
                Value::Null => {}
                other => out.push(vec![Value::String(path.to_string()), other.clone()]),
            }
        }
        let mut rows = Vec::new();
        walk("", result, &mut rows);
        Self {
            columns: vec!["field".into(), "value".into()],
            rows,
            row_count: result["n"].as_u64().unwrap_or(0) as usize,
        }
    }
}

/// Numbers written in a text: `1,234.5`, `-3`, `42%`. Returns (value, decimals, percent).
pub fn numbers_in(text: &str) -> Vec<(f64, usize, bool)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let starts = b[i].is_ascii_digit()
            && (i == 0
                || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_' || b[i - 1] == b'.'));
        if !starts {
            i += 1;
            continue;
        }
        let neg = i > 0 && b[i - 1] == b'-' && (i < 2 || !b[i - 2].is_ascii_alphanumeric());
        let mut s = String::new();
        let mut decimals = 0;
        let mut seen_dot = false;
        while i < b.len() {
            let c = b[i];
            if c.is_ascii_digit() {
                s.push(c as char);
                if seen_dot {
                    decimals += 1;
                }
            } else if c == b','
                && i + 3 < b.len() + 1
                && !seen_dot
                && b.get(i + 1..i + 4)
                    .is_some_and(|w| w.iter().all(u8::is_ascii_digit))
                && !b.get(i + 4).is_some_and(u8::is_ascii_digit)
            {
                // thousands separator
            } else if c == b'.' && !seen_dot && b.get(i + 1).is_some_and(u8::is_ascii_digit) {
                seen_dot = true;
                s.push('.');
            } else {
                break;
            }
            i += 1;
        }
        // Skip parts of identifiers like "wave_2" or "E1".
        if b.get(i)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
            && b[i] != b'%'
        {
            continue;
        }
        let pct = b.get(i) == Some(&b'%') || text[i..].trim_start().starts_with("percent");
        if let Ok(v) = s.parse::<f64>() {
            out.push((if neg { -v } else { v }, decimals, pct));
        }
    }
    out
}

fn evidence_numbers(e: &Evidence) -> Vec<f64> {
    let mut v: Vec<f64> = e
        .rows
        .iter()
        .flatten()
        .filter_map(|c| match c {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().parse::<f64>().ok(),
            _ => None,
        })
        .collect();
    v.push(e.row_count as f64);
    v.push(e.columns.len() as f64);
    v
}

/// A written number matches evidence if it is that value rounded to the
/// written precision (or the value ×100 for a percentage of a fraction).
/// A p-value bound in a claim: "p < 0.001", "p ≤ .05", "p-value > 0.05".
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Bound {
    Lt,
    Le,
    Gt,
    Ge,
}

/// The p-value bounds stated in `text`, with the number each bounds (KI-031).
pub fn p_bounds(text: &str) -> Vec<(Bound, f64)> {
    let lower = text.to_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(k) = lower[from..].find('p') {
        let at = from + k;
        from = at + 1;
        // "p" as a word: not inside another word.
        if lower[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric())
        {
            continue;
        }
        let mut rest = &lower[at + 1..];
        for suffix in ["-value", " value", "-val", "value"] {
            if let Some(r) = rest.strip_prefix(suffix) {
                rest = r;
                break;
            }
        }
        let rest = rest.trim_start();
        let (bound, rest) =
            if let Some(r) = rest.strip_prefix("<=").or_else(|| rest.strip_prefix('≤')) {
                (Bound::Le, r)
            } else if let Some(r) = rest.strip_prefix(">=").or_else(|| rest.strip_prefix('≥')) {
                (Bound::Ge, r)
            } else if let Some(r) = rest.strip_prefix('<') {
                (Bound::Lt, r)
            } else if let Some(r) = rest.strip_prefix('>') {
                (Bound::Gt, r)
            } else {
                continue;
            };
        let rest = rest.trim_start();
        // ".05" is written without its leading zero.
        let number = if rest.starts_with('.') {
            format!("0{rest}")
        } else {
            rest.to_string()
        };
        if let Some(&(x, _, _)) = numbers_in(&number).first()
            && number
                .trim_start()
                .starts_with(|c: char| c.is_ascii_digit())
        {
            out.push((bound, x));
        }
    }
    out
}

fn bound_holds(b: Bound, x: f64, p_values: &[f64]) -> bool {
    p_values.iter().any(|&v| match b {
        Bound::Lt => v < x,
        Bound::Le => v <= x,
        Bound::Gt => v > x,
        Bound::Ge => v >= x,
    })
}

/// The p-values in a piece of evidence: `…p_value` fields of a statistics
/// result, or columns named `p`, `p_value` or `pvalue` of a query result.
fn evidence_p_values(e: &Evidence) -> Vec<f64> {
    let num = |c: &Value| match c {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    let is_p = |name: &str| {
        let n = name.to_lowercase();
        let last = n.rsplit(['.', ']']).next().unwrap_or(&n).to_string();
        matches!(last.as_str(), "p" | "p_value" | "pvalue") || last.ends_with("p_value")
    };
    if e.columns == ["field", "value"] {
        return e
            .rows
            .iter()
            .filter(|r| r.first().and_then(Value::as_str).is_some_and(is_p))
            .filter_map(|r| r.get(1).and_then(num))
            .collect();
    }
    let cols: Vec<usize> = e
        .columns
        .iter()
        .enumerate()
        .filter(|(_, c)| is_p(c))
        .map(|(i, _)| i)
        .collect();
    e.rows
        .iter()
        .flat_map(|r| cols.iter().filter_map(|&i| r.get(i).and_then(num)))
        .collect()
}

fn matches(x: f64, decimals: usize, pct: bool, ev: &[f64]) -> bool {
    let tol = 0.5 * 10f64.powi(-(decimals as i32)) + 1e-9;
    ev.iter()
        .any(|&v| (v - x).abs() <= tol || (pct && (v * 100.0 - x).abs() <= tol))
}

/// Turn the model's interpretation into a checked answer. `evidence` lists
/// what the model saw by id (`E1`, `E2`); a result claim's numbers must
/// appear in the evidence it cites.
pub fn verify_answer(interp: &Value, evidence: &[(&str, &Evidence)], question: &str) -> Value {
    let known: Vec<(&str, Vec<f64>)> = evidence
        .iter()
        .map(|(id, e)| (*id, evidence_numbers(e)))
        .collect();
    let known_p: Vec<(&str, Vec<f64>)> = evidence
        .iter()
        .map(|(id, e)| (*id, evidence_p_values(e)))
        .collect();
    let in_question: Vec<f64> = numbers_in(question)
        .into_iter()
        .map(|(v, _, _)| v)
        .collect();
    let mut claims = Vec::new();
    let mut unverified = 0;
    for c in interp["claims"].as_array().into_iter().flatten().take(30) {
        let text: String = c["text"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(1000)
            .collect();
        if text.is_empty() {
            continue;
        }
        let kind = c["kind"]
            .as_str()
            .filter(|k| matches!(*k, "result" | "inference" | "hypothesis"))
            .unwrap_or("inference");
        let cites: Vec<String> = c["evidence"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(String::from))
            .collect();
        let mut problems = Vec::new();
        if !cites.iter().any(|x| known.iter().any(|(id, _)| id == x)) {
            problems.push("cites no evidence".to_string());
        }
        if let Some(bad) = cites.iter().find(|x| !known.iter().any(|(id, _)| id == x)) {
            problems.push(format!("cites unknown evidence {bad}"));
        }
        let ev: Vec<f64> = known
            .iter()
            .filter(|(id, _)| cites.iter().any(|c| c == id))
            .flat_map(|(_, n)| n.iter().copied())
            .collect();
        if kind == "result" {
            // A p-value bound holds against the p-values of the cited evidence (KI-031).
            let pv: Vec<f64> = known_p
                .iter()
                .filter(|(id, _)| cites.iter().any(|c| c == id))
                .flat_map(|(_, n)| n.iter().copied())
                .collect();
            let bounds = p_bounds(&text);
            for (b, x) in &bounds {
                if !bound_holds(*b, *x, &pv) {
                    problems.push(format!(
                        "the p-value bound {x} does not hold for the cited result"
                    ));
                }
            }
            for (x, d, pct) in numbers_in(&text) {
                if bounds.iter().any(|(_, b)| (b - x).abs() < 1e-12) {
                    continue;
                }
                if !matches(x, d, pct, &ev) && !in_question.contains(&x) {
                    problems.push(format!("number {x} is not in the result"));
                }
            }
        }
        let ok = problems.is_empty();
        if !ok {
            unverified += 1;
        }
        claims.push(json!({ "text": text, "kind": kind, "evidence": cites, "verified": ok, "problems": problems }));
    }
    let list = |k: &str| -> Vec<String> {
        interp[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(|s| s.chars().take(500).collect()))
            .take(20)
            .collect()
    };
    json!({
        "summary": interp["summary"].as_str().unwrap_or("").chars().take(3000).collect::<String>(),
        "claims": claims,
        "limitations": list("limitations"),
        "next_steps": list("next_steps"),
        "verified": unverified == 0 && !claims.is_empty(),
        "unverified_claims": unverified,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev() -> Evidence {
        Evidence {
            columns: vec!["school".into(), "n".into(), "mean".into(), "share".into()],
            rows: vec![
                vec![json!("North"), json!("1234"), json!(79.75), json!(0.4167)],
                vec![json!("South"), json!("17"), json!(64.25), json!(0.5833)],
            ],
            row_count: 2,
        }
    }

    #[test]
    fn numbers_are_read_like_people_write_them() {
        let n = numbers_in(
            "North had 1,234 visits (79.8 on average), 41.7% of all; wave_2 and E1 are names; -3 change",
        );
        let vals: Vec<f64> = n.iter().map(|x| x.0).collect();
        assert_eq!(vals, vec![1234.0, 79.8, 41.7, -3.0]);
        assert!(n[2].2, "percent recognised");
        assert_eq!(n[1].1, 1, "decimals recorded");
    }

    #[test]
    fn claims_with_numbers_not_in_the_result_are_flagged() {
        let interp = json!({
            "summary": "s",
            "claims": [
                {"text": "North had 1,234 visits with a mean of 79.8.", "kind": "result", "evidence": ["E1"]},
                {"text": "North is 41.7% of the total.", "kind": "result", "evidence": ["E1"]},
                {"text": "South had 99 visits.", "kind": "result", "evidence": ["E1"]},
                {"text": "There are 2 schools.", "kind": "result", "evidence": ["E1"]},
                {"text": "Attendance may drive scores.", "kind": "hypothesis", "evidence": []},
                {"text": "Mean differs by 15.5 points.", "kind": "inference", "evidence": ["E9"]}
            ],
            "limitations": ["small sample"]
        });
        let a = verify_answer(&interp, &[("E1", &ev())], "How did schools do in 2024?");
        let ok: Vec<bool> = a["claims"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["verified"].as_bool().unwrap())
            .collect();
        assert_eq!(ok, vec![true, true, false, true, false, false]);
        assert_eq!(a["unverified_claims"], 3);
        assert_eq!(a["verified"], false);
        assert!(
            a["claims"][2]["problems"][0]
                .as_str()
                .unwrap()
                .contains("99")
        );
        assert!(
            a["claims"][5]["problems"][0]
                .as_str()
                .unwrap()
                .contains("no evidence")
                || a["claims"][5]["problems"].to_string().contains("E9")
        );
    }

    #[test]
    fn numbers_must_be_in_the_evidence_they_cite() {
        let stats = Evidence::from_result(&json!({
            "n": 40, "p_value": 0.0213,
            "statistic": {"name": "t", "value": 2.41, "df": 37.6},
            "effect_size": {"value": 0.74, "ci": [0.1, 1.38], "level": 0.95}
        }));
        assert_eq!(stats.row_count, 40);
        let interp = json!({"summary": "s", "claims": [
            {"text": "Welch's t = 2.41 with p = 0.0213.", "kind": "result", "evidence": ["E2"]},
            {"text": "The effect size is 0.74 (95% CI 0.1 to 1.38), from 40 observations.", "kind": "result", "evidence": ["E2"]},
            {"text": "North's mean is 79.75 and t is 2.41.", "kind": "result", "evidence": ["E1", "E2"]},
            {"text": "North's mean is 79.75 and t is 2.41.", "kind": "result", "evidence": ["E1"]},
            {"text": "Visits number 1,234.", "kind": "result", "evidence": ["E2"]}
        ]});
        let a = verify_answer(&interp, &[("E1", &ev()), ("E2", &stats)], "q");
        let ok: Vec<bool> = a["claims"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["verified"].as_bool().unwrap())
            .collect();
        // A number from E2 does not verify a claim that cites only E1, and the reverse.
        assert_eq!(ok, vec![true, true, true, false, false]);
    }

    #[test]
    fn p_value_bounds_hold_only_against_p_values() {
        assert_eq!(
            p_bounds("significant (p < 0.001)"),
            vec![(Bound::Lt, 0.001)]
        );
        assert_eq!(
            p_bounds("p≤.05 and p-value >= 0.2"),
            vec![(Bound::Le, 0.05), (Bound::Ge, 0.2)]
        );
        assert!(p_bounds("group < 3 and top 5").is_empty());
        let stats = Evidence::from_result(
            &json!({"n": 40, "p_value": 0.0002, "statistic": {"value": 4.1}}),
        );
        let interp = json!({"summary": "s", "claims": [
            {"text": "The difference is significant (t = 4.1, p < 0.001).", "kind": "result", "evidence": ["E2"]},
            {"text": "The difference is not significant (p > 0.05).", "kind": "result", "evidence": ["E2"]},
            // Small numbers elsewhere in the evidence do not satisfy a bound.
            {"text": "Visits are rare (p < 0.001).", "kind": "result", "evidence": ["E1"]}
        ]});
        let a = verify_answer(&interp, &[("E1", &ev()), ("E2", &stats)], "q");
        let ok: Vec<bool> = a["claims"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["verified"].as_bool().unwrap())
            .collect();
        assert_eq!(ok, vec![true, false, false], "{a}");
    }
}
