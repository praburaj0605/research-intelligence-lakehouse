//! EN-5.4: SCIM 2.0 provisioning (TD-062), as Entra ID and Okta send it.

#![allow(clippy::unwrap_used)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{call, dev_auth};
use http_body_util::BodyExt;
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
use serde_json::{Value, json};
use tower::ServiceExt;

fn token(sub: &str) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600, "email": format!("{sub}@example.org") });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

/// A SCIM request as an identity provider sends it.
async fn scim(
    s: &AppState,
    method: &str,
    uri: &str,
    tok: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/scim+json");
    if let Some(t) = tok {
        b = b.header("authorization", format!("Bearer {t}"));
    }
    let req = b
        .body(
            body.map(|v| Body::from(v.to_string()))
                .unwrap_or_else(Body::empty),
        )
        .unwrap();
    let res = rdl_api::app(s.clone()).oneshot(req).await.unwrap();
    let status = res.status();
    if status != StatusCode::NO_CONTENT {
        assert_eq!(
            res.headers()["content-type"],
            "application/scim+json",
            "{method} {uri}"
        );
    }
    let bytes = res.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        },
    )
}

#[tokio::test]
async fn an_identity_provider_provisions_and_deprovisions_people() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let admin = token("scim-admin");
    let (_, org) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&admin),
        Some(json!({"name": "Uni"})),
    )
    .await;
    let oid = org["id"].as_str().unwrap().to_string();
    let tokens = format!("/v1/tenants/{oid}/scim/tokens");

    // Only admins make tokens; the secret is shown once and never listed.
    let reader = token("scim-reader");
    call(&s, "GET", "/v1/me", Some(&reader), None).await;
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{oid}/members"),
        Some(&admin),
        Some(json!({"email": "scim-reader@example.org", "role": "read_only"})),
    )
    .await;
    call(&s, "GET", "/v1/me", Some(&reader), None).await;
    assert_eq!(
        call(
            &s,
            "POST",
            &tokens,
            Some(&reader),
            Some(json!({"name": "x"}))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (st, created) = call(
        &s,
        "POST",
        &tokens,
        Some(&admin),
        Some(json!({"name": "Entra ID"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let secret = created["secret"].as_str().unwrap().to_string();
    assert!(secret.starts_with("rdl_scim_") && secret.len() > 40);
    let (_, list) = call(&s, "GET", &tokens, Some(&admin), None).await;
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert!(!list.to_string().contains(&secret));

    // No token, a wrong token, or a normal sign-in token: 401 in SCIM form.
    for bad in [None, Some("rdl_scim_wrong"), Some(admin.as_str())] {
        let (st, e) = scim(&s, "GET", "/scim/v2/Users", bad, None).await;
        assert_eq!(
            (st, e["schemas"][0].as_str()),
            (
                StatusCode::UNAUTHORIZED,
                Some("urn:ietf:params:scim:api:messages:2.0:Error")
            )
        );
    }
    let (st, cfg) = scim(
        &s,
        "GET",
        "/scim/v2/ServiceProviderConfig",
        Some(&secret),
        None,
    )
    .await;
    assert_eq!(
        (st, cfg["patch"]["supported"].as_bool()),
        (StatusCode::OK, Some(true))
    );

    // Create: the person is invited and joins on first sign-in.
    let user = json!({"schemas": ["urn:ietf:params:scim:schemas:core:2.0:User"], "userName": "Nina@Example.org", "externalId": "e-1",
                      "name": {"givenName": "Nina", "familyName": "Ode"}, "active": true});
    let (st, u) = scim(
        &s,
        "POST",
        "/scim/v2/Users",
        Some(&secret),
        Some(user.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{u}");
    assert_eq!(
        (
            u["userName"].as_str(),
            u["displayName"].as_str(),
            u["active"].as_bool()
        ),
        (Some("nina@example.org"), Some("Nina Ode"), Some(true))
    );
    let uid = u["id"].as_str().unwrap().to_string();
    let (st, dup) = scim(&s, "POST", "/scim/v2/Users", Some(&secret), Some(user)).await;
    assert_eq!(
        (st, dup["scimType"].as_str()),
        (StatusCode::CONFLICT, Some("uniqueness"))
    );
    let (_, found) = scim(
        &s,
        "GET",
        "/scim/v2/Users?filter=userName%20eq%20%22nina%40example.org%22",
        Some(&secret),
        None,
    )
    .await;
    assert_eq!(
        (
            found["totalResults"].as_i64(),
            found["Resources"][0]["id"].as_str()
        ),
        (Some(1), Some(uid.as_str()))
    );
    let (_, none) = scim(
        &s,
        "GET",
        "/scim/v2/Users?filter=userName%20eq%20%22nobody%40example.org%22",
        Some(&secret),
        None,
    )
    .await;
    assert_eq!(none["totalResults"], 0);
    assert_eq!(
        scim(
            &s,
            "GET",
            "/scim/v2/Users?filter=emails%20co%20%22x%22",
            Some(&secret),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    let nina = token("nina");
    let (_, me) = call(&s, "GET", "/v1/me", Some(&nina), None).await;
    assert!(
        me["tenants"].to_string().contains(&oid),
        "joined by invitation: {me}"
    );
    let members = format!("/v1/tenants/{oid}/members");
    let role_of = |v: &Value| {
        v["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["email"] == "nina@example.org")
            .map(|m| m["role"].clone())
    };
    assert_eq!(
        role_of(&call(&s, "GET", &members, Some(&admin), None).await.1),
        Some(json!("read_only"))
    );

    // Deactivate (Entra's form, with a string boolean): access ends at once.
    let patch = |ops: Value| json!({"schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"], "Operations": ops});
    let (st, u) = scim(
        &s,
        "PATCH",
        &format!("/scim/v2/Users/{uid}"),
        Some(&secret),
        Some(patch(
            json!([{"op": "Replace", "path": "active", "value": "False"}]),
        )),
    )
    .await;
    assert_eq!(
        (st, u["active"].as_bool()),
        (StatusCode::OK, Some(false)),
        "{u}"
    );
    assert_eq!(
        role_of(&call(&s, "GET", &members, Some(&admin), None).await.1),
        None
    );
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{oid}/workspaces"),
            Some(&nina),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND,
        "the next request is refused"
    );

    // Reactivate (Okta's value-object form): invited again, joins on sign-in.
    let (_, u) = scim(
        &s,
        "PATCH",
        &format!("/scim/v2/Users/{uid}"),
        Some(&secret),
        Some(patch(json!([{"op": "replace", "value": {"active": true}}]))),
    )
    .await;
    assert_eq!(u["active"], true);
    call(&s, "GET", "/v1/me", Some(&nina), None).await;
    assert_eq!(
        role_of(&call(&s, "GET", &members, Some(&admin), None).await.1),
        Some(json!("read_only"))
    );

    // Delete: gone, and so is the membership.
    assert_eq!(
        scim(
            &s,
            "DELETE",
            &format!("/scim/v2/Users/{uid}"),
            Some(&secret),
            None
        )
        .await
        .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        scim(
            &s,
            "GET",
            &format!("/scim/v2/Users/{uid}"),
            Some(&secret),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        role_of(&call(&s, "GET", &members, Some(&admin), None).await.1),
        None
    );

    // A revoked token stops working at once.
    let tid = list[0]["id"].as_str().unwrap();
    assert_eq!(
        call(&s, "DELETE", &format!("{tokens}/{tid}"), Some(&admin), None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        scim(&s, "GET", "/scim/v2/Users", Some(&secret), None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    // Audited, without the person's email.
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT action, metadata::text FROM audit_events WHERE action LIKE 'scim%' ORDER BY occurred_at")
        .fetch_all(t.admin.pool())
        .await
        .unwrap();
    let actions: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(
        actions,
        [
            "scim_token.create",
            "scim_user.create",
            "scim_user.update",
            "scim_user.update",
            "scim_user.delete",
            "scim_token.delete"
        ]
    );
    assert!(rows.iter().all(|r| !r.1.contains("nina")));
}

#[tokio::test]
async fn scim_groups_provision_idp_teams_without_fighting_the_sign_in_sync() {
    let (s, _t) = common::state_and_db(dev_auth()).await;
    let admin = token("sg-admin");
    let (_, org) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&admin),
        Some(json!({"name": "Uni"})),
    )
    .await;
    let oid = org["id"].as_str().unwrap().to_string();
    let (_, created) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{oid}/scim/tokens"),
        Some(&admin),
        Some(json!({"name": "Entra"})),
    )
    .await;
    let tok = created["secret"].as_str().unwrap().to_string();
    let t = Some(tok.as_str());

    // Two people provisioned by SCIM, one outsider the organisation has never seen.
    let mut ids = vec![];
    for n in ["ann", "bo"] {
        let (st, u) = scim(
            &s,
            "POST",
            "/scim/v2/Users",
            t,
            Some(json!({"userName": format!("sg-{n}@example.org"), "active": true})),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{u}");
        ids.push(u["id"].as_str().unwrap().to_string());
    }
    let (ann, bo) = (ids[0].clone(), ids[1].clone());
    let stranger = uuid::Uuid::new_v4().to_string();

    // The organisation must allow idp teams first (default is both).
    let (st, g) = scim(
        &s,
        "POST",
        "/scim/v2/Groups",
        t,
        Some(json!({"displayName": "Lab A", "members": [{"value": &ann}]})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{g}");
    let gid = g["id"].as_str().unwrap().to_string();
    assert_eq!(g["members"].as_array().unwrap().len(), 1);
    // Rules: unknown people are refused, names are unique, no token no access.
    let (st, _) = scim(
        &s,
        "POST",
        "/scim/v2/Groups",
        t,
        Some(json!({"displayName": "Lab B", "members": [{"value": stranger}]})),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    let (st, _) = scim(
        &s,
        "POST",
        "/scim/v2/Groups",
        t,
        Some(json!({"displayName": "lab a"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = scim(&s, "GET", "/scim/v2/Groups", None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // It is an idp team in the normal API, and its membership is read-only there.
    let (_, teams) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{oid}/teams"),
        Some(&admin),
        None,
    )
    .await;
    let team = teams
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "Lab A")
        .unwrap();
    assert_eq!(
        (team["source"].clone(), team["member_count"].clone()),
        (json!("idp"), json!(0))
    );
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{oid}/teams/{gid}/members"),
        Some(&admin),
        Some(json!({"user_id": bo})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // PATCH: add, remove by filter, rename; replace with a list.
    let patch = |ops: Value| json!({"schemas": ["urn:ietf:params:scim:api:messages:2.0:PatchOp"], "Operations": ops});
    let (st, g) = scim(
        &s,
        "PATCH",
        &format!("/scim/v2/Groups/{gid}"),
        t,
        Some(patch(
            json!([{"op": "add", "path": "members", "value": [{"value": &bo}]}]),
        )),
    )
    .await;
    assert_eq!(
        (st, g["members"].as_array().unwrap().len()),
        (StatusCode::OK, 2),
        "{g}"
    );
    let (_, g) = scim(
        &s,
        "PATCH",
        &format!("/scim/v2/Groups/{gid}"),
        t,
        Some(patch(
            json!([{"op": "remove", "path": format!("members[value eq \"{ann}\"]")}]),
        )),
    )
    .await;
    assert_eq!(g["members"][0]["value"], json!(bo));
    let (_, g) = scim(
        &s,
        "PATCH",
        &format!("/scim/v2/Groups/{gid}"),
        t,
        Some(patch(
            json!([{"op": "replace", "path": "displayName", "value": "Lab Alpha"}]),
        )),
    )
    .await;
    assert_eq!(g["displayName"], "Lab Alpha");
    let (_, g) = scim(
        &s,
        "PATCH",
        &format!("/scim/v2/Groups/{gid}"),
        t,
        Some(patch(
            json!([{"op": "replace", "path": "members", "value": [{"value": &ann}]}]),
        )),
    )
    .await;
    assert_eq!(
        (
            g["members"].as_array().unwrap().len(),
            g["members"][0]["value"].clone()
        ),
        (1, json!(ann))
    );

    // PUT replaces; list and filter.
    let (st, g) = scim(
        &s,
        "PUT",
        &format!("/scim/v2/Groups/{gid}"),
        t,
        Some(json!({"displayName": "Lab Alpha", "members": [{"value": &ann}, {"value": &bo}]})),
    )
    .await;
    assert_eq!(
        (st, g["members"].as_array().unwrap().len()),
        (StatusCode::OK, 2)
    );
    let (_, l) = scim(
        &s,
        "GET",
        "/scim/v2/Groups?filter=displayName%20eq%20%22lab%20alpha%22",
        t,
        None,
    )
    .await;
    assert_eq!(l["totalResults"], 1);
    let (_, l) = scim(
        &s,
        "GET",
        "/scim/v2/Groups?filter=displayName%20eq%20%22nope%22",
        t,
        None,
    )
    .await;
    assert_eq!(l["totalResults"], 0);

    // Nobody has signed in yet, so nobody is on the team; the group still lists both.
    let n = |q: &'static str| {
        let pool = _t.admin.pool().clone();
        async move {
            sqlx::query_scalar::<_, i64>(q)
                .fetch_one(&pool)
                .await
                .unwrap()
        }
    };
    assert_eq!(
        n("SELECT count(*) FROM team_members WHERE source = 'scim'").await,
        0
    );
    // Ann is invited and signs in: she joins the team. Bo has not, so he does not.
    call(
        &s,
        "POST",
        &format!("/v1/tenants/{oid}/members"),
        Some(&admin),
        Some(json!({"email": "sg-ann@example.org", "role": "researcher"})),
    )
    .await;
    let ann_tok = token("sg-ann");
    call(&s, "GET", "/v1/me", Some(&ann_tok), None).await;
    call(
        &s,
        "GET",
        &format!("/v1/tenants/{oid}/workspaces"),
        Some(&ann_tok),
        None,
    )
    .await;
    let (_, teams) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{oid}/teams"),
        Some(&admin),
        None,
    )
    .await;
    let team = teams
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "Lab Alpha")
        .unwrap();
    assert_eq!(team["member_count"], 1, "{teams}");
    // Removing her from the group takes her off the team.
    scim(
        &s,
        "PATCH",
        &format!("/scim/v2/Groups/{gid}"),
        t,
        Some(patch(
            json!([{"op": "remove", "path": format!("members[value eq \"{ann}\"]")}]),
        )),
    )
    .await;
    assert_eq!(
        n("SELECT count(*) FROM team_members WHERE source = 'scim'").await,
        0
    );
    scim(
        &s,
        "PATCH",
        &format!("/scim/v2/Groups/{gid}"),
        t,
        Some(patch(
            json!([{"op": "add", "path": "members", "value": [{"value": &ann}]}]),
        )),
    )
    .await;
    assert_eq!(
        n("SELECT count(*) FROM team_members WHERE source = 'scim'").await,
        1
    );

    // Deactivating a person in SCIM removes their membership, so they leave the team too.
    scim(
        &s,
        "PATCH",
        &format!("/scim/v2/Users/{ann}"),
        t,
        Some(patch(
            json!([{"op": "replace", "path": "active", "value": false}]),
        )),
    )
    .await;
    assert_eq!(
        n("SELECT count(*) FROM team_members WHERE source = 'scim'").await,
        0
    );

    // Delete.
    let (st, _) = scim(&s, "DELETE", &format!("/scim/v2/Groups/{gid}"), t, None).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, _) = scim(&s, "GET", &format!("/scim/v2/Groups/{gid}"), t, None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    // A local team is not a SCIM group.
    let (_, lt) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{oid}/teams"),
        Some(&admin),
        Some(json!({"name": "Local", "source": "local"})),
    )
    .await;
    let (st, _) = scim(
        &s,
        "GET",
        &format!("/scim/v2/Groups/{}", lt["id"].as_str().unwrap()),
        t,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}
