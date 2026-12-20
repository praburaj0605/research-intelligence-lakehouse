//! R5: the alert rules and dashboard are only useful if they point at metrics the API
//! really emits and at runbook sections that exist. Metric names are translated from
//! the OpenTelemetry instruments (`a.b.c` -> `a_b_c_seconds`).

#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;

fn root(p: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(p);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn emitted() -> BTreeSet<String> {
    let src = root("crates/rdl-api/src/telemetry.rs");
    src.lines()
        .filter_map(|l| l.split("f64_histogram(\"").nth(1))
        .map(|rest| {
            format!(
                "{}_seconds",
                rest.split('"').next().unwrap().replace('.', "_")
            )
        })
        .collect()
}

/// Prometheus metric names in an expression: `name_(count|bucket|sum)`.
fn used(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        for suffix in ["_count", "_bucket", "_sum"] {
            if let Some(base) = word.strip_suffix(suffix)
                && base.ends_with("_seconds")
            {
                out.insert(base.to_string());
            }
        }
    }
    out
}

#[test]
fn alerts_and_dashboard_use_real_metrics_and_runbook_sections_exist() {
    let have = emitted();
    assert!(
        have.contains("http_server_request_duration_seconds"),
        "{have:?}"
    );
    assert!(have.contains("rdl_query_duration_seconds"), "{have:?}");
    let alerts = root("deploy/observability/alerts.yaml");
    let dash = root("deploy/observability/dashboard.json");
    for (name, text) in [("alerts", &alerts), ("dashboard", &dash)] {
        let want = used(text);
        assert!(!want.is_empty(), "{name} uses no metrics");
        for m in &want {
            assert!(
                have.contains(m),
                "{name} uses `{m}`, which the API does not emit ({have:?})"
            );
        }
    }
    // Every alert has a severity, a summary and a runbook link that lands on a real heading.
    let runbook = root("docs/runbooks/operations.md");
    let heading_anchors: BTreeSet<String> = runbook
        .lines()
        .filter_map(|l| l.strip_prefix("## "))
        .map(|h| h.trim().to_lowercase().replace(' ', "-"))
        .collect();
    let alert_count = alerts.matches("- alert: ").count();
    assert!(alert_count >= 6, "only {alert_count} alerts");
    assert_eq!(alerts.matches("severity: ").count(), alert_count);
    assert_eq!(alerts.matches("summary: ").count(), alert_count);
    let links: Vec<&str> = alerts
        .lines()
        .filter_map(|l| l.split("operations.md#").nth(1))
        .map(|a| a.trim_end_matches('"'))
        .collect();
    assert_eq!(links.len(), alert_count, "every alert needs a runbook link");
    for a in links {
        assert!(
            heading_anchors.contains(a),
            "runbook has no section `{a}`: {heading_anchors:?}"
        );
    }
    serde_json::from_str::<serde_json::Value>(&dash).unwrap();
}
