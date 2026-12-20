//! SCIM 2.0 user provisioning (EN-5.4, TD-062), RFC 7643/7644, the subset
//! Entra ID and Okta use: Users with `userName eq` filtering, create, replace,
//! patch (`active`, names) and delete. Groups are not provisioned: roles come
//! from the SSO group mapping at sign-in (TD-033).
//!
//! Base URL for the identity provider: `https://<host>/api/scim/v2`, with a
//! bearer token an organisation admin creates on Workspace settings. A token
//! acts as the admin who created it, and stops working when they are no longer
//! an admin.

use crate::AppState;
use crate::auth::AuthUser;
use crate::error::ApiResult;
use crate::routes::scope_owner;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use rdl_core::{Action, TenantId, TenantScope, UserId};
use rdl_db::{DbError, ScimToken, ScimUser, ScimUserInput};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;
use uuid::Uuid;

const USER: &str = "urn:ietf:params:scim:schemas:core:2.0:User";
const GROUP: &str = "urn:ietf:params:scim:schemas:core:2.0:Group";
const LIST: &str = "urn:ietf:params:scim:api:messages:2.0:ListResponse";
const ERROR: &str = "urn:ietf:params:scim:api:messages:2.0:Error";
const PATCH: &str = "urn:ietf:params:scim:api:messages:2.0:PatchOp";

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/tenants/{tenant_id}/scim/tokens",
            get(list_tokens).post(create_token),
        )
        .route(
            "/v1/tenants/{tenant_id}/scim/tokens/{token_id}",
            delete(delete_token),
        )
        .route(
            "/scim/v2/ServiceProviderConfig",
            get(service_provider_config),
        )
        .route("/scim/v2/ResourceTypes", get(resource_types))
        .route("/scim/v2/Users", get(list_users).post(create_user))
        .route("/scim/v2/Groups", get(list_groups).post(create_group))
        .route(
            "/scim/v2/Groups/{id}",
            get(get_group)
                .put(replace_group)
                .patch(patch_group)
                .delete(delete_group),
        )
        .route(
            "/scim/v2/Users/{id}",
            get(get_user)
                .put(replace_user)
                .patch(patch_user)
                .delete(delete_user),
        )
}

// ---- Tokens (admins, normal API) ----

#[derive(Deserialize, ToSchema)]
pub struct NewScimToken {
    /// e.g. "Entra ID provisioning".
    name: String,
}

#[derive(Serialize, ToSchema)]
pub struct CreatedScimToken {
    #[serde(flatten)]
    token: ScimToken,
    /// Shown once; only its hash is stored. Give it to the identity provider.
    secret: String,
}

#[utoipa::path(get, path = "/v1/tenants/{tenant_id}/scim/tokens", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")),
    responses((status = 200, body = Vec<ScimToken>), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn list_tokens(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
) -> ApiResult<Json<Vec<ScimToken>>> {
    let scope = scope_owner(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    Ok(Json(s.db.list_scim_tokens(&scope).await?))
}

#[utoipa::path(post, path = "/v1/tenants/{tenant_id}/scim/tokens", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id")), request_body = NewScimToken,
    responses((status = 201, description = "Created (audited `scim_token.create`); the secret is shown only now", body = CreatedScimToken),
              (status = 403, body = crate::error::ErrorBody), (status = 409, body = crate::error::ErrorBody), (status = 422, body = crate::error::ErrorBody)))]
pub async fn create_token(
    State(s): State<AppState>,
    u: AuthUser,
    Path(tenant_id): Path<Uuid>,
    Json(b): Json<NewScimToken>,
) -> ApiResult<(StatusCode, Json<CreatedScimToken>)> {
    u.require_fresh(&s)?;
    let scope = scope_owner(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    use base64::Engine as _;
    let raw: [u8; 32] = rdl_db::secretbox::random_bytes();
    let secret = format!(
        "rdl_scim_{}",
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw)
    );
    let token = s.db.create_scim_token(&scope, &b.name, &secret).await?;
    Ok((
        StatusCode::CREATED,
        Json(CreatedScimToken { token, secret }),
    ))
}

#[utoipa::path(delete, path = "/v1/tenants/{tenant_id}/scim/tokens/{token_id}", tag = "tenants",
    params(("tenant_id" = Uuid, Path, description = "Tenant id"), ("token_id" = Uuid, Path, description = "Token id")),
    responses((status = 204, description = "Revoked at once (audited `scim_token.delete`)"), (status = 403, body = crate::error::ErrorBody), (status = 404, body = crate::error::ErrorBody)))]
pub async fn delete_token(
    State(s): State<AppState>,
    u: AuthUser,
    Path((tenant_id, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let scope = scope_owner(&s, &u, tenant_id, Action::TenantManageMembers).await?;
    s.db.delete_scim_token(&scope, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- SCIM protocol ----

/// A SCIM error response (RFC 7644 §3.12).
struct ScimError(StatusCode, Option<&'static str>, String);

impl IntoResponse for ScimError {
    fn into_response(self) -> Response {
        let mut body =
            json!({ "schemas": [ERROR], "status": self.0.as_u16().to_string(), "detail": self.2 });
        if let Some(t) = self.1 {
            body["scimType"] = json!(t);
        }
        scim(self.0, body)
    }
}

impl From<DbError> for ScimError {
    fn from(e: DbError) -> Self {
        match e {
            DbError::NotFound => {
                ScimError(StatusCode::NOT_FOUND, None, "Resource not found.".into())
            }
            DbError::Conflict(m) => ScimError(StatusCode::CONFLICT, Some("uniqueness"), m),
            DbError::Invalid(m) => ScimError(StatusCode::BAD_REQUEST, Some("invalidValue"), m),
            other => {
                tracing::error!(error = %other, "scim request failed");
                ScimError(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    None,
                    "Internal error.".into(),
                )
            }
        }
    }
}

type ScimResult<T> = Result<T, ScimError>;

fn scim(status: StatusCode, body: Value) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "application/scim+json")],
        body.to_string(),
    )
        .into_response()
}

fn unauthorized() -> ScimError {
    ScimError(
        StatusCode::UNAUTHORIZED,
        None,
        "A valid provisioning token is required.".into(),
    )
}

/// The organisation a token belongs to, acting as its creator while they are still an admin.
async fn scim_scope(s: &AppState, headers: &HeaderMap) -> ScimResult<TenantScope> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|t| t.starts_with("rdl_scim_") && t.len() < 200)
        .ok_or_else(unauthorized)?;
    let (tenant, _token_id, creator) =
        s.db.scim_token_owner(token)
            .await?
            .ok_or_else(unauthorized)?;
    let scope =
        s.db.resolve_scope(UserId(creator), TenantId(tenant))
            .await?
            .ok_or_else(unauthorized)?;
    rdl_core::authorize(scope.role, Action::TenantManageMembers).map_err(|_| unauthorized())?;
    Ok(scope)
}

fn user_json(u: &ScimUser) -> Value {
    let mut v = json!({
        "schemas": [USER],
        "id": u.id,
        "userName": u.user_name,
        "active": u.active,
        "emails": [{ "value": u.user_name, "primary": true, "type": "work" }],
        "meta": {
            "resourceType": "User",
            "created": u.created_at,
            "lastModified": u.updated_at,
            "location": format!("/scim/v2/Users/{}", u.id),
        },
    });
    if let Some(e) = &u.external_id {
        v["externalId"] = json!(e);
    }
    if let Some(d) = &u.display_name {
        v["displayName"] = json!(d);
    }
    v
}

fn parse_body(body: &Bytes) -> ScimResult<Value> {
    serde_json::from_slice(body).map_err(|_| {
        ScimError(
            StatusCode::BAD_REQUEST,
            Some("invalidSyntax"),
            "The body is not JSON.".into(),
        )
    })
}

/// `true`, `false`, or Entra's `"True"` / `"False"`.
fn as_bool(v: &Value) -> Option<bool> {
    v.as_bool()
        .or_else(|| v.as_str().and_then(|s| s.to_ascii_lowercase().parse().ok()))
}

/// The user fields of a SCIM User body.
fn input(v: &Value) -> ScimResult<(String, Option<String>, Option<String>, bool)> {
    let user_name = v["userName"]
        .as_str()
        .or_else(|| {
            v["emails"]
                .as_array()
                .and_then(|e| e.first())
                .and_then(|e| e["value"].as_str())
        })
        .ok_or_else(|| {
            ScimError(
                StatusCode::BAD_REQUEST,
                Some("invalidValue"),
                "userName is required.".into(),
            )
        })?;
    let display = v["displayName"].as_str().map(String::from).or_else(|| {
        let n = &v["name"];
        let parts: Vec<&str> = [n["givenName"].as_str(), n["familyName"].as_str()]
            .into_iter()
            .flatten()
            .collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    });
    let active = if v["active"].is_null() {
        true
    } else {
        as_bool(&v["active"]).unwrap_or(true)
    };
    Ok((
        user_name.to_string(),
        v["externalId"].as_str().map(String::from),
        display,
        active,
    ))
}

async fn service_provider_config() -> Response {
    scim(
        StatusCode::OK,
        json!({
            "schemas": ["urn:ietf:params:scim:schemas:core:2.0:ServiceProviderConfig"],
            "patch": { "supported": true },
            "bulk": { "supported": false, "maxOperations": 0, "maxPayloadSize": 0 },
            "filter": { "supported": true, "maxResults": 200 },
            "changePassword": { "supported": false },
            "sort": { "supported": false },
            "etag": { "supported": false },
            "authenticationSchemes": [{ "type": "oauthbearertoken", "name": "Bearer token", "description": "A provisioning token from Workspace settings." }],
        }),
    )
}

async fn resource_types() -> Response {
    scim(
        StatusCode::OK,
        json!({
            "schemas": [LIST], "totalResults": 2, "startIndex": 1, "itemsPerPage": 2,
            "Resources": [{ "schemas": ["urn:ietf:params:scim:schemas:core:2.0:ResourceType"], "id": "User", "name": "User", "endpoint": "/Users", "schema": USER },
                          { "schemas": ["urn:ietf:params:scim:schemas:core:2.0:ResourceType"], "id": "Group", "name": "Group", "endpoint": "/Groups", "schema": GROUP }],
        }),
    )
}

#[derive(Deserialize)]
pub struct ListQuery {
    filter: Option<String>,
    #[serde(rename = "startIndex")]
    start_index: Option<i64>,
    count: Option<i64>,
}

/// `userName eq "a@b"` (attribute name case-insensitive). Other filters are refused.
fn user_name_filter(f: &str) -> ScimResult<String> {
    let bad = || {
        ScimError(
            StatusCode::BAD_REQUEST,
            Some("invalidFilter"),
            "Only filters like userName eq \"name@example.org\" are supported.".into(),
        )
    };
    let mut it = f.trim().splitn(3, ' ');
    let (attr, op, value) = (
        it.next().ok_or_else(bad)?,
        it.next().ok_or_else(bad)?,
        it.next().ok_or_else(bad)?,
    );
    if !attr.eq_ignore_ascii_case("userName") || !op.eq_ignore_ascii_case("eq") {
        return Err(bad());
    }
    let v = value
        .trim()
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .ok_or_else(bad)?;
    Ok(v.replace("\\\"", "\""))
}

async fn list_users(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> ScimResult<Response> {
    let scope = scim_scope(&s, &headers).await?;
    let name = q.filter.as_deref().map(user_name_filter).transpose()?;
    let start = q.start_index.unwrap_or(1).max(1);
    let count = q.count.unwrap_or(100).clamp(0, 200);
    let (total, users) =
        s.db.list_scim_users(&scope, name.as_deref(), start - 1, count)
            .await?;
    Ok(scim(
        StatusCode::OK,
        json!({
            "schemas": [LIST], "totalResults": total, "startIndex": start, "itemsPerPage": users.len(),
            "Resources": users.iter().map(user_json).collect::<Vec<_>>(),
        }),
    ))
}

async fn create_user(
    State(s): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ScimResult<Response> {
    let scope = scim_scope(&s, &headers).await?;
    let (user_name, external_id, display, active) = input(&parse_body(&body)?)?;
    let u =
        s.db.put_scim_user(
            &scope,
            None,
            &ScimUserInput {
                user_name: &user_name,
                external_id: external_id.as_deref(),
                display_name: display.as_deref(),
                active,
            },
        )
        .await?;
    Ok(scim(StatusCode::CREATED, user_json(&u)))
}

async fn get_user(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ScimResult<Response> {
    let scope = scim_scope(&s, &headers).await?;
    Ok(scim(
        StatusCode::OK,
        user_json(&s.db.get_scim_user(&scope, id).await?),
    ))
}

async fn replace_user(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> ScimResult<Response> {
    let scope = scim_scope(&s, &headers).await?;
    let (user_name, external_id, display, active) = input(&parse_body(&body)?)?;
    let u =
        s.db.put_scim_user(
            &scope,
            Some(id),
            &ScimUserInput {
                user_name: &user_name,
                external_id: external_id.as_deref(),
                display_name: display.as_deref(),
                active,
            },
        )
        .await?;
    Ok(scim(StatusCode::OK, user_json(&u)))
}

/// PatchOp with `replace`/`add` of `active`, `userName`, `displayName`,
/// `externalId`, either by `path` or as a value object (Entra sends both forms).
async fn patch_user(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> ScimResult<Response> {
    let scope = scim_scope(&s, &headers).await?;
    let v = parse_body(&body)?;
    if !v["schemas"]
        .as_array()
        .is_some_and(|a| a.iter().any(|x| x == PATCH))
    {
        return Err(ScimError(
            StatusCode::BAD_REQUEST,
            Some("invalidSyntax"),
            "A PatchOp body is required.".into(),
        ));
    }
    let cur = s.db.get_scim_user(&scope, id).await?;
    let (mut user_name, mut external_id, mut display, mut active) =
        (cur.user_name, cur.external_id, cur.display_name, cur.active);
    for op in v["Operations"].as_array().into_iter().flatten() {
        let kind = op["op"].as_str().unwrap_or("").to_ascii_lowercase();
        if kind != "replace" && kind != "add" {
            return Err(ScimError(
                StatusCode::BAD_REQUEST,
                Some("invalidSyntax"),
                format!("Unsupported operation {kind}."),
            ));
        }
        let changes: Vec<(String, Value)> = match op["path"].as_str() {
            Some(p) => vec![(p.to_string(), op["value"].clone())],
            None => op["value"]
                .as_object()
                .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
                .unwrap_or_default(),
        };
        for (path, value) in changes {
            match path.to_ascii_lowercase().as_str() {
                "active" => {
                    active = as_bool(&value).ok_or_else(|| {
                        ScimError(
                            StatusCode::BAD_REQUEST,
                            Some("invalidValue"),
                            "active must be true or false.".into(),
                        )
                    })?
                }
                "username" => user_name = value.as_str().unwrap_or(&user_name).to_string(),
                "displayname" => display = value.as_str().map(String::from),
                "externalid" => external_id = value.as_str().map(String::from),
                // Other attributes (name parts, emails, phone numbers) are not kept.
                _ => {}
            }
        }
    }
    let u =
        s.db.put_scim_user(
            &scope,
            Some(id),
            &ScimUserInput {
                user_name: &user_name,
                external_id: external_id.as_deref(),
                display_name: display.as_deref(),
                active,
            },
        )
        .await?;
    Ok(scim(StatusCode::OK, user_json(&u)))
}

async fn delete_user(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ScimResult<StatusCode> {
    let scope = scim_scope(&s, &headers).await?;
    s.db.delete_scim_user(&scope, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---- Groups (AM-3.3): each group is an identity-provider team ----

fn group_json(g: &rdl_db::ScimGroup) -> Value {
    json!({
        "schemas": [GROUP],
        "id": g.id,
        "displayName": g.name,
        "members": g.members.iter().map(|m| json!({ "value": m, "$ref": format!("/scim/v2/Users/{m}") })).collect::<Vec<_>>(),
        "meta": { "resourceType": "Group", "location": format!("/scim/v2/Groups/{}", g.id) },
    })
}

fn invalid(msg: &str) -> ScimError {
    ScimError(StatusCode::BAD_REQUEST, Some("invalidValue"), msg.into())
}

/// `[{"value": "<user id>"}, ...]`, or a single such object.
fn member_ids(v: &Value) -> ScimResult<Vec<Uuid>> {
    let one = |m: &Value| {
        m["value"]
            .as_str()
            .and_then(|x| x.parse::<Uuid>().ok())
            .ok_or_else(|| invalid("a member needs a value that is a user id"))
    };
    match v {
        Value::Null => Ok(vec![]),
        Value::Array(a) => a.iter().map(one).collect(),
        o @ Value::Object(_) => Ok(vec![one(o)?]),
        _ => Err(invalid("members must be a list")),
    }
}

fn group_name(v: &Value) -> ScimResult<String> {
    v["displayName"]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| invalid("displayName is required"))
}

async fn list_groups(
    State(s): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<ListQuery>,
) -> ScimResult<Response> {
    let scope = scim_scope(&s, &headers).await?;
    let name = q
        .filter
        .as_deref()
        .map(|f| {
            let mut it = f.trim().splitn(3, ' ');
            match (it.next(), it.next(), it.next()) {
                (Some(a), Some(o), Some(v))
                    if a.eq_ignore_ascii_case("displayName") && o.eq_ignore_ascii_case("eq") =>
                {
                    v.trim()
                        .strip_prefix('"')
                        .and_then(|v| v.strip_suffix('"'))
                        .map(|v| v.replace("\\\"", "\""))
                        .ok_or_else(|| invalid("quote the value"))
                }
                _ => Err(ScimError(
                    StatusCode::BAD_REQUEST,
                    Some("invalidFilter"),
                    "Only filters like displayName eq \"Group\" are supported.".into(),
                )),
            }
        })
        .transpose()?;
    let start = q.start_index.unwrap_or(1).max(1);
    let count = q.count.unwrap_or(100).clamp(0, 200);
    let (total, groups) =
        s.db.scim_list_groups(&scope, name.as_deref(), start - 1, count)
            .await?;
    Ok(scim(
        StatusCode::OK,
        json!({
            "schemas": [LIST], "totalResults": total, "startIndex": start, "itemsPerPage": groups.len(),
            "Resources": groups.iter().map(group_json).collect::<Vec<_>>(),
        }),
    ))
}

async fn get_group(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ScimResult<Response> {
    let scope = scim_scope(&s, &headers).await?;
    Ok(scim(
        StatusCode::OK,
        group_json(&s.db.scim_get_group(&scope, id).await?),
    ))
}

async fn create_group(
    State(s): State<AppState>,
    headers: HeaderMap,
    body: Bytes,
) -> ScimResult<Response> {
    let scope = scim_scope(&s, &headers).await?;
    let v = parse_body(&body)?;
    let g =
        s.db.scim_create_group(&scope, &group_name(&v)?, &member_ids(&v["members"])?)
            .await?;
    Ok(scim(StatusCode::CREATED, group_json(&g)))
}

async fn replace_group(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> ScimResult<Response> {
    let scope = scim_scope(&s, &headers).await?;
    let v = parse_body(&body)?;
    let g =
        s.db.scim_replace_group(&scope, id, &group_name(&v)?, &member_ids(&v["members"])?)
            .await?;
    Ok(scim(StatusCode::OK, group_json(&g)))
}

async fn delete_group(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
) -> ScimResult<Response> {
    let scope = scim_scope(&s, &headers).await?;
    s.db.scim_delete_group(&scope, id).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// PatchOp: `add`/`remove`/`replace` of `members` and `displayName`. A remove
/// names its members either in `value` or as `members[value eq "<id>"]`.
async fn patch_group(
    State(s): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> ScimResult<Response> {
    let scope = scim_scope(&s, &headers).await?;
    let v = parse_body(&body)?;
    if !v["schemas"]
        .as_array()
        .is_some_and(|a| a.iter().any(|x| x == PATCH))
    {
        return Err(ScimError(
            StatusCode::BAD_REQUEST,
            Some("invalidSyntax"),
            "A PatchOp body is required.".into(),
        ));
    }
    let (mut name, mut adds, mut removes, mut replace): (
        Option<String>,
        Vec<Uuid>,
        Vec<Uuid>,
        Option<Vec<Uuid>>,
    ) = (None, vec![], vec![], None);
    for op in v["Operations"].as_array().into_iter().flatten() {
        let kind = op["op"].as_str().unwrap_or("").to_ascii_lowercase();
        let path = op["path"].as_str().unwrap_or("");
        let lower = path.to_ascii_lowercase();
        if lower == "displayname" || (path.is_empty() && op["value"]["displayName"].is_string()) {
            let n = op["value"]
                .as_str()
                .or_else(|| op["value"]["displayName"].as_str());
            name = Some(
                n.ok_or_else(|| invalid("displayName must be text"))?
                    .to_string(),
            );
            if path.is_empty() && !op["value"]["members"].is_null() {
                return Err(invalid("send members as a separate operation"));
            }
            continue;
        }
        if lower == "members" || (path.is_empty() && op["value"]["members"].is_array()) {
            let list = if path.is_empty() {
                &op["value"]["members"]
            } else {
                &op["value"]
            };
            match kind.as_str() {
                "add" => adds.extend(member_ids(list)?),
                "remove" => removes.extend(member_ids(list)?),
                "replace" => replace = Some(member_ids(list)?),
                _ => return Err(invalid("unsupported operation")),
            }
        } else if lower.starts_with("members[") && kind == "remove" {
            let id = lower
                .split('"')
                .nth(1)
                .and_then(|x| x.parse::<Uuid>().ok())
                .ok_or_else(|| {
                    invalid("a members filter must be members[value eq \"<user id>\"]")
                })?;
            removes.push(id);
        } else {
            return Err(invalid("only displayName and members can be changed"));
        }
    }
    let g = if let Some(members) = replace {
        let cur = s.db.scim_get_group(&scope, id).await?;
        let mut m = members;
        m.extend(adds);
        m.retain(|u| !removes.contains(u));
        s.db.scim_replace_group(&scope, id, name.as_deref().unwrap_or(&cur.name), &m)
            .await?
    } else {
        s.db.scim_patch_group(&scope, id, name.as_deref(), &adds, &removes)
            .await?
    };
    Ok(scim(StatusCode::OK, group_json(&g)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters() {
        assert_eq!(
            user_name_filter("userName eq \"ana@uni.edu\"")
                .ok()
                .as_deref(),
            Some("ana@uni.edu")
        );
        assert_eq!(
            user_name_filter("USERNAME EQ \"a b@x.org\"")
                .ok()
                .as_deref(),
            Some("a b@x.org")
        );
        for bad in [
            "userName co \"a\"",
            "emails eq \"a\"",
            "userName eq a",
            "userName",
            "",
        ] {
            assert!(user_name_filter(bad).is_err(), "{bad}");
        }
        assert_eq!(
            (
                as_bool(&json!("False")),
                as_bool(&json!(true)),
                as_bool(&json!("x"))
            ),
            (Some(false), Some(true), None)
        );
    }
}
