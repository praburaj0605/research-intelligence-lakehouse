//! Sharing final reports beyond their project (TD-067). A share opens the
//! report's frozen document only, as HTML or PDF, never the live data.
//!
//! - `organisation`: any signed-in member of the organisation, including
//!   people outside a members-only project. Each view is audited.
//! - `link`: anyone with the link, no sign-in. Only where the deployment
//!   allows it (`reports.public_links`), only created by tenant admins and data
//!   stewards, and never for a report that read sensitive or restricted tables.
//!
//! Links expire (1–365 days), can be revoked, and are stored as SHA-256 only.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId, Role, TenantId, UserId};
use rdl_db::{AuditEvent, ReportShare};
use rdl_reports::Document;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/reports/{report_id}/shares",
            get(list_shares).post(create_share),
        )
        .route(
            "/v1/tenants/{tenant_id}/reports/{report_id}/shares/{share_id}",
            delete(revoke_share),
        )
        .route("/v1/shared/reports/{token}", get(open_shared))
        .route("/public/reports/{token}", get(open_public))
}

#[derive(Deserialize, ToSchema)]
pub struct NewShare {
    /// `organisation` or `link`.
    audience: String,
    /// Default 30, at most 365.
    #[serde(default = "thirty")]
    expires_in_days: i64,
}

fn thirty() -> i64 {
    30
}

#[derive(Serialize, ToSchema)]
pub struct CreatedShare {
    #[serde(flatten)]
    share: ReportShare,
    /// Shown once: the secret part of the link.
    token: String,
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/reports/{report_id}/shares", tag = "reports",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("report_id" = Uuid, Path, description = "Report id")),
    request_body = NewShare,
    responses((status = 201, description = "Shared (audited `report.share`); the token is shown only now", body = CreatedShare),
              (status = 403, description = "Not allowed: public links off, or not an admin or data steward", body = crate::error::ErrorBody),
              (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "The report is a draft, or read sensitive or restricted tables", body = crate::error::ErrorBody),
              (status = 422, body = crate::error::ErrorBody)))]
pub async fn create_share(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, report_id)): Path<(Uuid, Uuid)>,
    Json(b): Json<NewShare>,
) -> ApiResult<(StatusCode, Json<CreatedShare>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    let report = s.db.get_report(&scope, report_id).await?;
    if b.audience == "link" {
        if !s.settings.reports.public_links {
            return Err(ApiError::Status(
                StatusCode::FORBIDDEN,
                "public_links_off",
                "Links that need no sign-in are turned off on this deployment.".into(),
            ));
        }
        if !matches!(scope.role, Role::TenantAdmin | Role::DataSteward) {
            return Err(ApiError::Status(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Only organisation admins and data stewards can share a report with anyone outside the organisation.".into(),
            ));
        }
        // A public report never carries data from sensitive or restricted tables.
        // Drafts are refused by the database; a frozen document that does not
        // read back is an error, never "no tables".
        let read: Vec<String> = match &report.frozen {
            Some(f) => serde_json::from_value::<Document>(f.clone())
                .map_err(|e| ApiError::Internal(e.into()))?
                .data_versions
                .into_iter()
                .map(|(t, _)| t)
                .collect(),
            None => Vec::new(),
        };
        let blocked =
            s.db.list_dataset_tables(&scope, ProjectId(report.project_id))
                .await?
                .into_iter()
                .any(|t| rdl_db::export_blocked(&t.sensitivity) && read.contains(&t.alias));
        if blocked {
            return Err(ApiError::Conflict(
                "This report reads sensitive or restricted tables, so it can only be shared within the organisation.".into(),
            ));
        }
    }
    use base64::Engine as _;
    let raw: [u8; 32] = rdl_db::secretbox::random_bytes();
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw);
    let share =
        s.db.create_report_share(&scope, report_id, &b.audience, b.expires_in_days, &token)
            .await?;
    Ok((StatusCode::CREATED, Json(CreatedShare { share, token })))
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/reports/{report_id}/shares", tag = "reports",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("report_id" = Uuid, Path, description = "Report id")),
    responses((status = 200, body = Vec<ReportShare>), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_shares(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, report_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<Vec<ReportShare>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectRead).await?;
    Ok(Json(s.db.list_report_shares(&scope, report_id).await?))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/reports/{report_id}/shares/{share_id}", tag = "reports",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("report_id" = Uuid, Path, description = "Report id"),
           ("share_id" = Uuid, Path, description = "Share id")),
    responses((status = 204, description = "Revoked at once (audited `report.unshare`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn revoke_share(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, report_id, share_id)): Path<(Uuid, Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    s.db.revoke_report_share(&scope, report_id, share_id)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, IntoParams)]
pub struct ShareFormat {
    /// `html` (default) or `pdf`.
    format: Option<String>,
}

impl ShareFormat {
    /// Checked before the link is opened, so a bad request is neither counted nor audited.
    fn checked(&self) -> ApiResult<&str> {
        match self.format.as_deref().unwrap_or("html") {
            f @ ("html" | "pdf") => Ok(f),
            _ => Err(ApiError::Invalid("format must be html or pdf".into())),
        }
    }
}

/// The document as HTML or PDF, with the headers of an export: nothing runs,
/// nothing is cached or indexed, no referrer leaves the page.
async fn render(doc_json: serde_json::Value, sha: String, format: &str) -> ApiResult<Response> {
    let doc: Document =
        serde_json::from_value(doc_json).map_err(|e| ApiError::Internal(e.into()))?;
    let (ctype, body) = match format {
        "html" => (
            "text/html; charset=utf-8",
            rdl_reports::to_html(&doc, Some(&sha)).into_bytes(),
        ),
        "pdf" => (
            "application/pdf",
            crate::reports::pdf(doc, Some(sha)).await?,
        ),
        _ => return Err(ApiError::Invalid("format must be html or pdf".into())),
    };
    let mut h = HeaderMap::new();
    h.insert(header::CONTENT_TYPE, ctype.parse().expect("static"));
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'none'; style-src 'unsafe-inline'; img-src data:; sandbox"
            .parse()
            .expect("static"),
    );
    h.insert(header::CACHE_CONTROL, "no-store".parse().expect("static"));
    h.insert(
        header::REFERRER_POLICY,
        "no-referrer".parse().expect("static"),
    );
    h.insert("x-robots-tag", "noindex, nofollow".parse().expect("static"));
    if ctype == "application/pdf" {
        h.insert(
            header::CONTENT_DISPOSITION,
            "inline; filename=\"report.pdf\"".parse().expect("static"),
        );
    }
    Ok((h, body).into_response())
}

fn token_ok(t: &str) -> bool {
    t.len() == 43
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

#[utoipa::path(get, path = "/v1/shared/reports/{token}", tag = "reports",
    params(("token" = String, Path, description = "The share token"), ShareFormat),
    responses((status = 200, description = "The frozen report (any signed-in member of its organisation; audited `report.view_shared`)"),
              (status = 404, description = "Unknown, expired or revoked, or not a member", body = crate::error::ErrorBody)))]
pub async fn open_shared(
    State(s): State<AppState>,
    u: AuthUser,
    Path(token): Path<String>,
    Query(q): Query<ShareFormat>,
) -> ApiResult<Response> {
    let format = q.checked()?;
    if !token_ok(&token) {
        return Err(ApiError::NotFound);
    }
    let shared =
        s.db.open_report_share(&token)
            .await?
            .ok_or(ApiError::NotFound)?;
    // Members of the report's organisation only; to anyone else the link does not exist.
    let scope =
        s.db.resolve_scope(UserId(u.user_id.as_uuid()), TenantId(shared.tenant_id))
            .await?
            .ok_or(ApiError::NotFound)?;
    s.db.record_audit(
        &scope,
        AuditEvent::success("report.view_shared", "report", shared.report_id)
            .with_metadata(serde_json::json!({ "audience": shared.audience, "format": format })),
    )
    .await?;
    render(shared.frozen, shared.document_sha256, format).await
}

#[utoipa::path(get, path = "/public/reports/{token}", tag = "reports",
    params(("token" = String, Path, description = "The share token"), ShareFormat),
    responses((status = 200, description = "The frozen report, for anyone with a live link (where the deployment allows such links)"),
              (status = 404, description = "Unknown, expired, revoked, not public, or public links are off", body = crate::error::ErrorBody)))]
pub async fn open_public(
    State(s): State<AppState>,
    Path(token): Path<String>,
    Query(q): Query<ShareFormat>,
) -> ApiResult<Response> {
    let format = q.checked()?;
    if !s.settings.reports.public_links || !token_ok(&token) {
        return Err(ApiError::NotFound);
    }
    let shared =
        s.db.open_report_share(&token)
            .await?
            .ok_or(ApiError::NotFound)?;
    if shared.audience != "link" || shared.public_blocked {
        return Err(ApiError::NotFound);
    }
    render(shared.frozen, shared.document_sha256, format).await
}
