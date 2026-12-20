//! US-1.1: the committed OpenAPI contract matches the code.
//! Regenerate with `UPDATE_OPENAPI=1 cargo test -p rdl-api --test openapi`.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use utoipa::OpenApi;

fn spec_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/api/openapi.json")
}

#[test]
fn committed_contract_matches_code() {
    let generated = rdl_api::ApiDoc::openapi().to_pretty_json().unwrap() + "\n";
    if std::env::var("UPDATE_OPENAPI").is_ok() {
        std::fs::write(spec_path(), &generated).unwrap();
    }
    let committed = std::fs::read_to_string(spec_path()).unwrap_or_default();
    assert!(
        committed == generated,
        "docs/api/openapi.json is out of date. Run: UPDATE_OPENAPI=1 cargo test -p rdl-api --test openapi"
    );
}

#[test]
fn every_api_route_is_documented_and_secured() {
    let doc = rdl_api::ApiDoc::openapi();
    let paths: Vec<&String> = doc.paths.paths.keys().collect();
    for p in [
        "/readyz",
        "/v1/me",
        "/v1/tenants",
        "/v1/tenants/{tenant_id}/members",
        "/v1/tenants/{tenant_id}/workspaces",
        "/v1/tenants/{tenant_id}/workspaces/{workspace_id}/projects",
        "/v1/tenants/{tenant_id}/projects/{project_id}",
        "/v1/tenants/{tenant_id}/audit",
        "/v1/tenants/{tenant_id}/files/{file_id}/table",
        "/v1/tenants/{tenant_id}/projects/{project_id}/tables",
        "/v1/tenants/{tenant_id}/projects/{project_id}/query",
        "/v1/tenants/{tenant_id}/tables/{table_id}/versions",
        "/v1/tenants/{tenant_id}/projects/{project_id}/query-runs",
        "/v1/tenants/{tenant_id}/query-runs/{run_id}/results",
        "/v1/tenants/{tenant_id}/tables/{table_id}/preview",
        "/v1/tenants/{tenant_id}/datasets/search",
        "/v1/tenants/{tenant_id}/projects/{project_id}/copilot",
        "/v1/tenants/{tenant_id}/copilot/{run_id}/approve",
        "/v1/ai/providers",
        "/v1/tenants/{tenant_id}/ai/policy",
        "/v1/tenants/{tenant_id}/projects/{project_id}/stats-runs",
        "/v1/tenants/{tenant_id}/stats-runs/{run_id}/rerun",
        "/v1/tenants/{tenant_id}/reports/{report_id}/finalize",
        "/v1/tenants/{tenant_id}/projects/{project_id}/members",
        "/v1/tenants/{tenant_id}/projects/{project_id}/visibility",
        "/v1/tenants/{tenant_id}/tables/{table_id}/classification",
        "/v1/tenants/{tenant_id}/projects/{project_id}/archive",
        "/v1/tenants/{tenant_id}/projects/{project_id}/deletion",
        "/v1/tenants/{tenant_id}/projects/{project_id}/exports",
        "/v1/tenants/{tenant_id}/projects/{project_id}/design",
        "/v1/tenants/{tenant_id}/projects/{project_id}/activity",
        "/v1/tenants/{tenant_id}/files/{file_id}/download",
        "/v1/tenants/{tenant_id}/design/{item_id}",
        "/v1/tenants/{tenant_id}/projects/{project_id}/suggestions",
        "/v1/tenants/{tenant_id}/projects/{project_id}/suggestions/refresh",
        "/v1/tenants/{tenant_id}/suggestions/{suggestion_id}",
        "/v1/tenants/{tenant_id}/projects/{project_id}/exports/{export_id}/download",
        "/v1/tenants/{tenant_id}/sso",
        "/v1/features",
        "/v1/tenants/{tenant_id}/reports/{report_id}/export/{format}",
        "/v1/tenants/{tenant_id}/tables/{table_id}",
    ] {
        assert!(
            paths.iter().any(|x| x.as_str() == p),
            "{p} missing from OpenAPI"
        );
    }
    let json = serde_json::to_value(&doc).unwrap();
    assert_eq!(
        json["components"]["securitySchemes"]["bearer"]["scheme"],
        "bearer"
    );
    assert_eq!(json["security"][0]["bearer"], serde_json::json!([]));
}

#[tokio::test]
async fn openapi_json_is_served_without_auth() {
    let s = common::state_with(common::dev_auth()).await;
    let (st, body) = common::call(&s, "GET", "/openapi.json", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["info"]["title"], "Research Intelligence Lakehouse API");
}

/// Generated clients are named after operation ids, so two operations sharing one id
/// would silently overwrite each other (S10).
#[test]
fn operation_ids_are_unique_and_present() {
    let json = serde_json::to_value(rdl_api::ApiDoc::openapi()).unwrap();
    let mut seen = std::collections::BTreeMap::<String, String>::new();
    for (path, item) in json["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            let id = op["operationId"]
                .as_str()
                .unwrap_or_else(|| panic!("{method} {path} has no operationId"));
            let here = format!("{method} {path}");
            if let Some(prev) = seen.insert(id.to_string(), here.clone()) {
                panic!("operationId `{id}` used by both `{prev}` and `{here}`");
            }
        }
    }
    assert!(
        seen.len() > 100,
        "suspiciously few operations: {}",
        seen.len()
    );
}
