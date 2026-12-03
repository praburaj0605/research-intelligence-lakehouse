//! Reports (M6: US-9.4, US-9.5).

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, State};
use axum::http::{StatusCode, header};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId, TenantScope};
use rdl_db::{AuditEvent, Report};
use rdl_reports::Document;
use serde::Deserialize;
use utoipa::ToSchema;
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/projects/{project_id}/reports",
            post(create_report).get(list_reports),
        )
        .route(
            "/v1/tenants/{tenant_id}/reports/{report_id}",
            get(get_report).put(update_report),
        )
        .route(
            "/v1/tenants/{tenant_id}/reports/{report_id}/document",
            get(report_document),
        )
        .route(
            "/v1/tenants/{tenant_id}/reports/{report_id}/finalize",
            post(finalize_report),
        )
        .route(
            "/v1/tenants/{tenant_id}/reports/{report_id}/export/{format}",
            get(export_report),
        )
}

/// TD-067: lay the report out as PDF/A, off the request threads (it is CPU work).
pub(crate) async fn pdf(doc: Document, sha: Option<String>) -> ApiResult<Vec<u8>> {
    tokio::task::spawn_blocking(move || rdl_reports::to_pdf(&doc, sha.as_deref()))
        .await
        .map_err(|e| ApiError::Internal(e.into()))?
        .map_err(|e| ApiError::Internal(anyhow::anyhow!("PDF: {e}")))
}

fn title_ok(t: &str) -> ApiResult<&str> {
    let t = t.trim();
    if t.is_empty() || t.chars().count() > 300 {
        return Err(ApiError::Invalid(
            "title must have 1 to 300 characters".into(),
        ));
    }
    Ok(t)
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateReport {
    pub title: String,
    /// `research_report` (default: question, data, results, discussion, conclusion) or `blank`.
    #[serde(default)]
    pub template: Option<String>,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/projects/{project_id}/reports", tag = "reports",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    request_body = CreateReport,
    responses((status = 201, body = Report), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn create_report(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<CreateReport>,
) -> ApiResult<(StatusCode, Json<Report>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    let template = b.template.as_deref().unwrap_or("research_report");
    if !rdl_reports::TEMPLATES.contains(&template) {
        return Err(ApiError::Invalid(
            "template must be research_report or blank".into(),
        ));
    }
    let blocks = serde_json::to_value(rdl_reports::template_blocks(template))
        .map_err(|e| ApiError::Internal(e.into()))?;
    let r =
        s.db.create_report(&scope, project, title_ok(&b.title)?, template, &blocks)
            .await?;
    Ok((StatusCode::CREATED, Json(r)))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/projects/{project_id}/reports", tag = "reports",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("project_id" = Uuid, Path, description = "Project id")),
    responses((status = 200, body = [Report]), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_reports(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, project_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<Report>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    let project = ProjectId(project_id);
    s.db.get_project(&scope, project).await?;
    Ok(Json(s.db.list_reports(&scope, project).await?))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/reports/{report_id}", tag = "reports",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("report_id" = Uuid, Path, description = "Report id")),
    responses((status = 200, body = Report), (status = 404, body = crate::error::ErrorBody)))]
pub async fn get_report(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, report_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Report>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    Ok(Json(s.db.get_report(&scope, report_id).await?))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct UpdateReport {
    pub title: String,
    /// The full ordered block list (replaces the current one).
    #[schema(value_type = Vec<std::collections::HashMap<String, serde_json::Value>>)]
    pub blocks: serde_json::Value,
}

#[utoipa::path(put, path = "/v1/tenants/{tenant_id}/reports/{report_id}", tag = "reports",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("report_id" = Uuid, Path, description = "Report id")),
    request_body = UpdateReport,
    responses((status = 200, body = Report), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "The report is final", body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn update_report(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, report_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<UpdateReport>,
) -> ApiResult<Json<Report>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let blocks = rdl_reports::parse_blocks(&b.blocks).map_err(ApiError::Invalid)?;
    let blocks = serde_json::to_value(blocks).map_err(|e| ApiError::Internal(e.into()))?;
    Ok(Json(
        s.db.update_report(&scope, report_id, title_ok(&b.title)?, &blocks)
            .await?,
    ))
}

/// The document: frozen for a final report, resolved now for a draft.
async fn document(
    s: &AppState,
    scope: &TenantScope,
    r: &Report,
) -> ApiResult<(Document, Option<String>)> {
    if let (Some(frozen), Some(sha)) = (&r.frozen, &r.document_sha256) {
        let doc: Document =
            serde_json::from_value(frozen.clone()).map_err(|e| ApiError::Internal(e.into()))?;
        return Ok((doc, Some(sha.clone())));
    }
    Ok((
        rdl_reports::resolve(&s.db, &s.storage, scope, r).await?,
        None,
    ))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/reports/{report_id}/document", tag = "reports",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("report_id" = Uuid, Path, description = "Report id")),
    responses((status = 200, description = "The resolved document: blocks with their runs inlined, methods, data versions, caveats and numbered evidence", content_type = "application/json"),
              (status = 404, body = crate::error::ErrorBody)))]
pub async fn report_document(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, report_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<serde_json::Value>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    let r = s.db.get_report(&scope, report_id).await?;
    let (doc, sha) = document(&s, &scope, &r).await?;
    let mut v = serde_json::to_value(doc).map_err(|e| ApiError::Internal(e.into()))?;
    v["document_sha256"] = serde_json::json!(sha);
    Ok(Json(v))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/reports/{report_id}/finalize", tag = "reports",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("report_id" = Uuid, Path, description = "Report id")),
    responses((status = 200, description = "Frozen: the document and its SHA-256 no longer change", body = Report),
              (status = 404, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody),
              (status = 422, description = "A block refers to a run that is missing or has no result", body = crate::error::ErrorBody)))]
pub async fn finalize_report(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, report_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Report>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let r = s.db.get_report(&scope, report_id).await?;
    if r.status == "final" {
        return Err(ApiError::Conflict("is already final".into()));
    }
    let mut final_report = r.clone();
    final_report.status = "final".into();
    let doc = rdl_reports::resolve(&s.db, &s.storage, &scope, &final_report).await?;
    if doc
        .blocks
        .iter()
        .any(|b| matches!(b, rdl_reports::DocBlock::Missing { .. }))
    {
        return Err(ApiError::Invalid(
            "Remove or fix the blocks whose runs are missing or have no result before finalizing."
                .into(),
        ));
    }
    let sha = doc.sha256();
    let frozen = serde_json::to_value(&doc).map_err(|e| ApiError::Internal(e.into()))?;
    Ok(Json(
        s.db.finalize_report(&scope, report_id, &frozen, &sha)
            .await?,
    ))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/reports/{report_id}/export/{format}", tag = "reports",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("report_id" = Uuid, Path, description = "Report id"),
           ("format" = String, Path, description = "`report.md`, `report.html`, `report.pdf` (PDF/A-2b) or `bundle.zip` (reproducibility bundle)")),
    responses((status = 200, description = "The export (audited as `report.export`)"), (status = 404, body = crate::error::ErrorBody)))]
pub async fn export_report(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, report_id, format)): Path<(Uuid, Uuid, String)>,
) -> ApiResult<impl IntoResponse> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    let r = s.db.get_report(&scope, report_id).await?;
    let (doc, sha) = document(&s, &scope, &r).await?;
    let stem = format!("report-{report_id}");
    let (ctype, name, body, inputs): (&str, String, Vec<u8>, Option<bool>) = match format.as_str() {
        "report.md" => (
            "text/markdown; charset=utf-8",
            format!("{stem}.md"),
            rdl_reports::to_markdown(&doc, sha.as_deref()).into_bytes(),
            None,
        ),
        "report.html" => (
            "text/html; charset=utf-8",
            format!("{stem}.html"),
            rdl_reports::to_html(&doc, sha.as_deref()).into_bytes(),
            None,
        ),
        "report.pdf" => (
            "application/pdf",
            format!("{stem}.pdf"),
            pdf(doc.clone(), sha.clone()).await?,
            None,
        ),
        "bundle.zip" => {
            let allow = s.db.tenant_quotas(&scope).await?.allow_export;
            let blocked: Vec<String> =
                s.db.list_dataset_tables(&scope, ProjectId(r.project_id))
                    .await?
                    .into_iter()
                    .filter(|t| rdl_db::export_blocked(&t.sensitivity))
                    .map(|t| t.alias)
                    .collect();
            let sha = sha.clone().unwrap_or_else(|| doc.sha256());
            let zip = rdl_reports::bundle(&s.db, &s.storage, &scope, &doc, &sha, allow, &blocked)
                .await
                .map_err(|e| ApiError::Internal(e.into()))?;
            (
                "application/zip",
                format!("{stem}-bundle.zip"),
                zip,
                Some(allow),
            )
        }
        _ => return Err(ApiError::NotFound),
    };
    s.db.record_audit(
        &scope,
        AuditEvent::success("report.export", "report", report_id).with_metadata(serde_json::json!({
            "format": format, "bytes": body.len(), "status": r.status, "inputs_included": inputs,
        })),
    )
    .await?;
    Ok((
        [
            (header::CONTENT_TYPE, ctype.to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{name}\""),
            ),
            // An exported HTML report opened from the API origin runs nothing.
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox".to_string(),
            ),
        ],
        body,
    ))
}
