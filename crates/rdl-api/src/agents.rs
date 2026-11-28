//! On-premises connector agents (EN-1.4, TD-064). Admins create an agent and
//! get its token once. The agent, inside the institution's network, calls out
//! with that token: it reports each source's tables, claims export tasks,
//! uploads each export in parts and says when it is done (or why it failed).
//! The platform never connects to the database or to the agent.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::scope_for;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use rdl_core::{Action, ProjectId, TenantId, TenantScope, UserId};
use rdl_db::{AgentOwner, AgentTask, ConnectionAgent, NewJob};
use rdl_ingest::connectors::SourceTable;
use rdl_ingest::connectors::job::{AGENT_FINISH_KIND, AGENT_PART_BYTES, agent_part_key};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

const TOKEN_PREFIX: &str = "rdl_agent_";
/// Sources one agent may report at once.
const MAX_SOURCES: usize = 50;
/// Parts of one export (16 MiB each: up to 160 GiB, above any import limit).
const MAX_PARTS: u32 = 10_000;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/agents",
            get(list_agents).post(create_agent),
        )
        .route(
            "/v1/tenants/{tenant_id}/agents/{agent_id}",
            delete(delete_agent),
        )
        .route("/agent/v1/tasks/claim", post(claim_task))
        .route("/agent/v1/tasks/{task_id}/complete", post(complete_task))
        .route("/agent/v1/tasks/{task_id}/fail", post(fail_task))
}

/// Export parts, and source reports (every column of every table): their own body limit.
pub fn large_router() -> Router<AppState> {
    Router::new()
        .route("/agent/v1/sources", put(report_sources))
        .route(
            "/agent/v1/tasks/{task_id}/parts/{part}",
            put(put_agent_part),
        )
        .layer(axum::extract::DefaultBodyLimit::disable())
}

pub const LARGE_BODY_BYTES: usize = AGENT_PART_BYTES + 64 * 1024;

// ── Administration ───────────────────────────────────────────────────────

#[derive(Deserialize, ToSchema)]
pub struct NewAgent {
    /// e.g. "Hospital data centre".
    name: String,
}

#[derive(Serialize, ToSchema)]
pub struct CreatedAgent {
    #[serde(flatten)]
    agent: ConnectionAgent,
    /// Shown once; only its hash is stored. Put it in the agent's configuration.
    token: String,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/agents", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = Vec<ConnectionAgent>), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_agents(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<Vec<ConnectionAgent>>> {
    let scope = scope_for(&s, &u, tenant_id, Action::ProjectUpdate).await?;
    Ok(Json(s.db.list_agents(&scope).await?))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/agents", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = NewAgent,
    responses((status = 201, description = "Created (audited `agent.create`); the token is shown only now", body = CreatedAgent),
              (status = 403, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn create_agent(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<NewAgent>,
) -> ApiResult<(StatusCode, Json<CreatedAgent>)> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    use base64::Engine as _;
    let raw: [u8; 32] = rdl_db::secretbox::random_bytes();
    let token = format!(
        "{TOKEN_PREFIX}{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw)
    );
    let agent = s.db.create_agent(&scope, &b.name, &token).await?;
    Ok((StatusCode::CREATED, Json(CreatedAgent { agent, token })))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/agents/{agent_id}", tag = "connectors",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("agent_id" = Uuid, Path, description = "Agent id")),
    responses((status = 204, description = "Deleted; its token stops working at once (audited `agent.delete`)"),
              (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, description = "Connections still go through it", body = crate::error::ErrorBody)))]
pub async fn delete_agent(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_for(&s, &u, tenant_id, Action::TenantManageSettings).await?;
    s.db.delete_agent(&scope, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ── The agent's side ─────────────────────────────────────────────────────

struct Agent {
    owner: AgentOwner,
    /// Acting as the admin who created the agent, while they still are one.
    scope: TenantScope,
}

/// The agent a request's token belongs to.
async fn agent(s: &AppState, headers: &HeaderMap) -> ApiResult<Agent> {
    if s.connectors.is_none() {
        return Err(ApiError::Status(
            StatusCode::SERVICE_UNAVAILABLE,
            "connectors_unavailable",
            "Database connections are not enabled on this deployment.".into(),
        ));
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| t.starts_with(TOKEN_PREFIX) && t.len() < 200)
        .ok_or(ApiError::Unauthorized)?;
    let version: String = headers
        .get("x-rdl-agent-version")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .chars()
        .filter(|c| c.is_ascii_graphic())
        .take(40)
        .collect();
    let owner =
        s.db.agent_token_owner(token, &version)
            .await?
            .ok_or(ApiError::Unauthorized)?;
    let gone = || {
        ApiError::Status(
            StatusCode::UNAUTHORIZED,
            "agent_owner_gone",
            "The admin who created this agent can no longer manage the organisation's settings. Create a new agent.".into(),
        )
    };
    let scope =
        s.db.resolve_scope(UserId(owner.created_by), TenantId(owner.tenant_id))
            .await?
            .ok_or_else(gone)?;
    rdl_core::authorize(scope.role, Action::TenantManageSettings).map_err(|_| gone())?;
    Ok(Agent { owner, scope })
}

#[derive(Deserialize, ToSchema)]
pub struct SourceReport {
    /// The connection's name in the platform.
    name: String,
    tables: Vec<SourceTable>,
}

#[derive(Deserialize, ToSchema)]
pub struct SourcesReport {
    sources: Vec<SourceReport>,
}

#[derive(Serialize, ToSchema)]
pub struct SourcesAccepted {
    /// Sources that match one of this agent's connections.
    matched: Vec<String>,
    /// Sources with no connection of that name through this agent (ignored).
    unknown: Vec<String>,
}

#[utoipa::path(put, path = "/agent/v1/sources", tag = "agents",
    request_body = SourcesReport, security(("agent_token" = [])),
    responses((status = 200, description = "Stored as each matching connection's tables", body = SourcesAccepted),
              (status = 401, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn report_sources(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(b): Json<SourcesReport>,
) -> ApiResult<Json<SourcesAccepted>> {
    let a = agent(&s, &headers).await?;
    if b.sources.len() > MAX_SOURCES {
        return Err(ApiError::Invalid(format!("at most {MAX_SOURCES} sources")));
    }
    let sources = b
        .sources
        .iter()
        .map(|r| serde_json::to_value(&r.tables).map(|v| (r.name.clone(), v)))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| ApiError::Internal(e.into()))?;
    let matched =
        s.db.publish_agent_tables(&a.scope, a.owner.agent_id, &sources)
            .await?;
    let unknown = b
        .sources
        .into_iter()
        .map(|r| r.name)
        .filter(|n| !matched.contains(n))
        .collect();
    Ok(Json(SourcesAccepted { matched, unknown }))
}

#[derive(Serialize, ToSchema)]
pub struct AgentTaskOut {
    id: Uuid,
    /// The source (connection name) to read.
    source: String,
    kind: String,
    schema: String,
    table: String,
    /// Incremental imports: export rows whose `cursor_column` is greater than `after`, in its order.
    cursor_column: Option<String>,
    after: Option<String>,
    max_rows: u64,
    max_bytes: u64,
    timeout_secs: u64,
    /// Upload the Parquet file in parts of at most this many bytes.
    part_bytes: usize,
}

#[utoipa::path(post, path = "/agent/v1/tasks/claim", tag = "agents", security(("agent_token" = [])),
    responses((status = 200, description = "The oldest waiting export, now this agent's", body = AgentTaskOut),
              (status = 204, description = "Nothing to do"), (status = 401, body = crate::error::ErrorBody)))]
pub async fn claim_task(State(s): State<AppState>, headers: HeaderMap) -> ApiResult<Response> {
    let a = agent(&s, &headers).await?;
    let Some((t, source, kind)) = s.db.claim_agent_task(&a.scope, a.owner.agent_id).await? else {
        return Ok(StatusCode::NO_CONTENT.into_response());
    };
    let r = &t.request;
    let text = |k: &str| r[k].as_str().map(String::from);
    let num = |k: &str| r[k].as_u64().unwrap_or(0);
    Ok(Json(AgentTaskOut {
        id: t.id,
        source,
        kind,
        schema: text("schema").unwrap_or_default(),
        table: text("table").unwrap_or_default(),
        cursor_column: text("cursor_column"),
        after: text("after"),
        max_rows: num("max_rows"),
        max_bytes: num("max_bytes"),
        timeout_secs: num("timeout_secs"),
        part_bytes: AGENT_PART_BYTES,
    })
    .into_response())
}

/// A task this agent is running, and the scope of the import's runner.
async fn running(s: &AppState, a: &Agent, id: Uuid) -> ApiResult<(AgentTask, TenantScope)> {
    let task =
        s.db.running_agent_task(&a.scope, a.owner.agent_id, id)
            .await?;
    match s
        .db
        .resolve_scope(UserId(task.actor), TenantId(task.tenant_id))
        .await?
    {
        Some(runner) => Ok((task, runner)),
        None => {
            let msg = "The person who started this import has left the organisation.";
            s.db.close_agent_task(&a.scope, id, Some(msg)).await?;
            Err(ApiError::Conflict(msg.into()))
        }
    }
}

#[utoipa::path(put, path = "/agent/v1/tasks/{task_id}/parts/{part}", tag = "agents", security(("agent_token" = [])),
    params(("task_id" = Uuid, Path, description = "Task id"), ("part" = u32, Path, description = "Part number, from 1")),
    request_body(content = Vec<u8>, content_type = "application/octet-stream", description = "Up to 16 MiB of the Parquet file"),
    responses((status = 204, description = "Stored (a part sent again replaces the earlier one)"),
              (status = 401, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn put_agent_part(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path((id, part)): Path<(Uuid, u32)>,
    body: Bytes,
) -> ApiResult<StatusCode> {
    let a = agent(&s, &headers).await?;
    if !(1..=MAX_PARTS).contains(&part) {
        return Err(ApiError::Invalid("part number".into()));
    }
    if body.is_empty() || body.len() > AGENT_PART_BYTES {
        return Err(ApiError::Invalid(format!(
            "a part has 1 to {AGENT_PART_BYTES} bytes"
        )));
    }
    let (task, runner) = running(&s, &a, id).await?;
    let imp = s.db.get_import(&runner, task.import_id).await?;
    let key = agent_part_key(&runner, ProjectId(imp.project_id), id, part)
        .ok_or_else(|| ApiError::Invalid("storage key".into()))?;
    s.storage
        .put(&key, body)
        .await
        .map_err(|e| ApiError::Internal(anyhow::anyhow!(e)))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct TaskDone {
    /// Parts uploaded (0 when there are no rows).
    parts: u32,
    /// Bytes of the whole Parquet file.
    size: u64,
    /// Rows exported.
    rows: u64,
    /// Greatest cursor value exported (incremental imports).
    max_cursor: Option<String>,
}

#[utoipa::path(post, path = "/agent/v1/tasks/{task_id}/complete", tag = "agents", security(("agent_token" = [])),
    params(("task_id" = Uuid, Path, description = "Task id")), request_body = TaskDone,
    responses((status = 202, description = "The parts are assembled and ingested as the import's run"),
              (status = 401, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody),
              (status = 409, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn complete_task(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(b): Json<TaskDone>,
) -> ApiResult<StatusCode> {
    let a = agent(&s, &headers).await?;
    let (task, runner) = running(&s, &a, id).await?;
    let max_bytes = task.request["max_bytes"].as_u64().unwrap_or(0);
    let max_rows = task.request["max_rows"].as_u64().unwrap_or(0);
    let parts_needed = b.size.div_ceil(AGENT_PART_BYTES as u64);
    if (b.rows == 0) != (b.parts == 0) || u64::from(b.parts) != parts_needed || b.parts > MAX_PARTS
    {
        return Err(ApiError::Invalid(format!(
            "{} bytes are {parts_needed} parts",
            b.size
        )));
    }
    // The Parquet file is a little larger than the data it holds.
    if b.rows > max_rows || b.size > max_bytes.saturating_add(max_bytes / 4 + (1 << 20)) {
        return Err(ApiError::Invalid(
            "the export is larger than this import allows".into(),
        ));
    }
    if b.max_cursor
        .as_ref()
        .is_some_and(|c| c.chars().count() > 200)
    {
        return Err(ApiError::Invalid("max_cursor".into()));
    }
    let job = NewJob {
        kind: AGENT_FINISH_KIND.into(),
        idempotency_key: format!("agent-task:{id}"),
        project_id: s
            .db
            .get_import(&runner, task.import_id)
            .await
            .ok()
            .map(|i| ProjectId(i.project_id)),
        payload: serde_json::json!({ "task_id": id, "parts": b.parts, "size": b.size, "rows": b.rows, "max_cursor": b.max_cursor }),
        max_attempts: 3,
    };
    s.db.enqueue_job(&runner, job).await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize, ToSchema)]
pub struct TaskFailed {
    /// Why, in plain words (shown on the import; no secrets).
    message: String,
}

#[utoipa::path(post, path = "/agent/v1/tasks/{task_id}/fail", tag = "agents", security(("agent_token" = [])),
    params(("task_id" = Uuid, Path, description = "Task id")), request_body = TaskFailed,
    responses((status = 204, description = "Recorded on the import (audited `import.run` failure)"),
              (status = 401, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn fail_task(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    Json(b): Json<TaskFailed>,
) -> ApiResult<StatusCode> {
    let a = agent(&s, &headers).await?;
    let (task, runner) = running(&s, &a, id).await?;
    let msg: String = b.message.trim().chars().take(900).collect();
    let msg = format!(
        "On-premises agent: {}",
        if msg.is_empty() {
            "the export failed"
        } else {
            &msg
        }
    );
    s.db.close_agent_task(&a.scope, id, Some(&msg)).await?;
    s.db.fail_import_run(&runner, task.import_id, &msg).await?;
    Ok(StatusCode::NO_CONTENT)
}
