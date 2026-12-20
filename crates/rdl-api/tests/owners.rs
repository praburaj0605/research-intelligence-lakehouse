//! AM-2 (TD-073): organisation owners, ownership transfer, bulk invitations with
//! their own lifetime, and time-boxed access.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use serde_json::{Value, json};

fn token(sub: &str) -> String {
    let c = json!({ "sub": sub, "iss": "rdl-test", "aud": "rdl-api", "exp": common::now() + 3600,
                    "email": format!("{sub}@example.org"), "email_verified": true });
    encode(
        &Header::default(),
        &c,
        &EncodingKey::from_secret(common::SECRET.as_bytes()).unwrap(),
    )
    .unwrap()
}

fn uid(me: &Value) -> String {
    me["user_id"].as_str().unwrap().to_string()
}

/// bea creates the organisation (so she is its owner); amy joins as a plain admin; rob as a researcher.
async fn setup() -> (
    rdl_api::AppState,
    rdl_db::testing::TestDb,
    String,
    [String; 3],
    [String; 3],
) {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let (bea, amy, rob) = (token("bea"), token("amy"), token("rob"));
    let (_, c) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&bea),
        Some(json!({"name": "Lab"})),
    )
    .await;
    let tid = c["id"].as_str().unwrap().to_string();
    let members = format!("/v1/tenants/{tid}/members");
    for (e, r) in [
        ("amy@example.org", "tenant_admin"),
        ("rob@example.org", "researcher"),
    ] {
        call(
            &s,
            "POST",
            &members,
            Some(&bea),
            Some(json!({"email": e, "role": r})),
        )
        .await;
    }
    let (_, bea_me) = call(&s, "GET", "/v1/me", Some(&bea), None).await;
    let (_, amy_me) = call(&s, "GET", "/v1/me", Some(&amy), None).await;
    let (_, rob_me) = call(&s, "GET", "/v1/me", Some(&rob), None).await;
    (
        s,
        t,
        tid,
        [bea, amy, rob],
        [uid(&bea_me), uid(&amy_me), uid(&rob_me)],
    )
}

#[tokio::test]
async fn only_owners_rewire_sign_in_and_ownership_moves_safely() {
    let (s, _t, tid, [bea, amy, _rob], [bea_id, amy_id, rob_id]) = setup().await;
    let sso = format!("/v1/tenants/{tid}/sso");
    let scim = format!("/v1/tenants/{tid}/scim/tokens");
    // The creator is an owner; a second admin is not.
    for p in [&sso, &scim] {
        let (st, _) = call(&s, "GET", p, Some(&bea), None).await;
        assert_eq!(st, StatusCode::OK, "{p}");
        let (st, e) = call(&s, "GET", p, Some(&amy), None).await;
        assert_eq!(
            (st, e["error"]["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("owner_required")),
            "{p}"
        );
    }
    // Admins can still run the organisation (members list), but not grant ownership.
    let (st, list) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/members"),
        Some(&amy),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let owners: Vec<_> = list["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["is_owner"] == true)
        .collect();
    assert_eq!(owners.len(), 1);
    let own = |who: &str| format!("/v1/tenants/{tid}/members/{who}/owner");
    let (st, _) = call(
        &s,
        "PUT",
        &own(&amy_id),
        Some(&amy),
        Some(json!({"owner": true})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // Only admins can be owners.
    let (st, _) = call(
        &s,
        "PUT",
        &own(&rob_id),
        Some(&bea),
        Some(json!({"owner": true})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    // The last owner cannot give up ownership, be demoted, or be removed.
    let (st, _) = call(
        &s,
        "PUT",
        &own(&bea_id),
        Some(&bea),
        Some(json!({"owner": false})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/members/{bea_id}"),
        Some(&amy),
        Some(json!({"role": "researcher"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = call(
        &s,
        "DELETE",
        &format!("/v1/tenants/{tid}/members/{bea_id}"),
        Some(&amy),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Transfer: grant a second owner, then step down.
    let (st, m) = call(
        &s,
        "PUT",
        &own(&amy_id),
        Some(&bea),
        Some(json!({"owner": true})),
    )
    .await;
    assert_eq!((st, m["is_owner"].as_bool()), (StatusCode::OK, Some(true)));
    let (st, _) = call(&s, "GET", &sso, Some(&amy), None).await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = call(
        &s,
        "PUT",
        &own(&bea_id),
        Some(&amy),
        Some(json!({"owner": false})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, e) = call(&s, "GET", &sso, Some(&bea), None).await;
    assert_eq!(
        (st, e["error"]["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("owner_required"))
    );
    // An owner must give up ownership before being demoted.
    let (st, _) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/members/{amy_id}"),
        Some(&bea),
        Some(json!({"role": "researcher"})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    // Everything is audited, with no emails.
    let (_, log) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&bea),
        None,
    )
    .await;
    assert!(
        log.to_string().contains("membership.owner") && !log.to_string().contains("@example.org")
    );
}

#[tokio::test]
async fn only_owners_request_deletion_and_the_operator_sees_it() {
    let (s, t, tid, [bea, amy, _rob], _) = setup().await;
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/deletion-request"),
        Some(&amy),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    // The database refuses a non-owner admin on its own, whatever the API does.
    let (_, amy_me) = call(&s, "GET", "/v1/me", Some(&amy), None).await;
    let amy_scope =
        t.db.resolve_scope(
            rdl_core::UserId(amy_me["user_id"].as_str().unwrap().parse().unwrap()),
            rdl_core::TenantId(tid.parse().unwrap()),
        )
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        t.db.request_tenant_deletion(&amy_scope).await,
        Err(rdl_db::DbError::Forbidden)
    ));
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/deletion-request"),
        Some(&bea),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    // A platform auditor sees the request in the platform log and the list.
    sqlx::query("INSERT INTO platform_members (user_id, role) SELECT id, 'platform_auditor' FROM users WHERE email = 'amy@example.org'")
        .execute(t.admin.pool()).await.unwrap();
    let (_, list) = call(&s, "GET", "/v1/platform/tenants", Some(&amy), None).await;
    assert!(list[0]["deletion_requested_at"].is_string(), "{list}");
    let (_, log) = call(&s, "GET", "/v1/platform/audit", Some(&amy), None).await;
    assert!(log.to_string().contains("tenant.deletion_requested"));
}

#[tokio::test]
async fn bulk_invitations_and_time_boxed_access() {
    let (s, t, tid, [bea, _amy, rob], [_b, _a, rob_id]) = setup().await;
    // Bulk: valid entries invited, bad ones reported by position.
    let (st, r) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members/bulk"),
        Some(&bea),
        Some(json!({
        "invitations": [
            {"email": "a1@example.org", "role": "researcher"},
            {"email": "not-an-email", "role": "researcher"},
            {"email": "a2@example.org", "role": "wizard"},
            {"email": "a3@example.org", "role": "read_only"}],
        "expires_in_days": 30})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{r}");
    assert_eq!(r["invited"], 2);
    let idx: Vec<_> = r["rejected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["index"].as_u64().unwrap())
        .collect();
    assert_eq!(idx, vec![1, 2]);
    let (st, _) = call(&s, "POST", &format!("/v1/tenants/{tid}/members/bulk"), Some(&bea), Some(json!({"invitations": [{"email": "z@example.org", "role": "researcher"}], "expires_in_days": 365}))).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members/bulk"),
        Some(&bea),
        Some(json!({"invitations": []})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    // A non-admin cannot invite.
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members/bulk"),
        Some(&rob),
        Some(json!({"invitations": [{"email": "q@example.org", "role": "read_only"}]})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);

    // Time-boxed access: past dates are refused; a future date shows on the member.
    let exp = format!("/v1/tenants/{tid}/members/{rob_id}/expiry");
    let past = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    let (st, _) = call(
        &s,
        "PUT",
        &exp,
        Some(&bea),
        Some(json!({"valid_until": past})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let soon = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let (st, m) = call(
        &s,
        "PUT",
        &exp,
        Some(&bea),
        Some(json!({"valid_until": soon})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{m}");
    assert!(m["valid_until"].is_string());
    // Owners do not expire.
    let (_, bea_me) = call(&s, "GET", "/v1/me", Some(&bea), None).await;
    let (st, _) = call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/members/{}/expiry", uid(&bea_me)),
        Some(&bea),
        Some(json!({"valid_until": soon})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // When the end date passes the member is refused at once, and the sweep removes and audits it.
    sqlx::query("UPDATE memberships SET valid_until = now() - interval '1 minute' WHERE user_id = $1::uuid AND tenant_id = $2::uuid")
        .bind(&rob_id).bind(&tid).execute(t.admin.pool()).await.unwrap();
    let (st, _) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/workspaces"),
        Some(&rob),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    let (_, me) = call(&s, "GET", "/v1/me", Some(&rob), None).await;
    assert!(
        me["tenants"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["id"] != tid.as_str())
    );
    assert_eq!(t.worker.expire_memberships().await.unwrap(), 1);
    assert_eq!(t.worker.expire_memberships().await.unwrap(), 0);
    let (_, log) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/audit"),
        Some(&bea),
        None,
    )
    .await;
    assert!(log.to_string().contains("membership.expire"));
}

#[tokio::test]
async fn platform_provisioned_first_admin_is_an_owner() {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let (root, dean) = (token("root"), token("dean"));
    call(&s, "GET", "/v1/me", Some(&root), None).await;
    common::grant_platform_owner(&t.admin, "root@example.org").await;
    let (_, c) = call(
        &s,
        "POST",
        "/v1/platform/tenants",
        Some(&root),
        Some(json!({"name": "U", "owner_email": "dean@example.org"})),
    )
    .await;
    let tid = c["id"].as_str().unwrap();
    call(&s, "GET", "/v1/me", Some(&dean), None).await;
    let (st, _) = call(
        &s,
        "GET",
        &format!("/v1/tenants/{tid}/sso"),
        Some(&dean),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
async fn with_two_owners_a_new_owner_needs_a_second_owner_to_confirm() {
    let (s, t, tid, [bea, amy, rob], [_bea_id, amy_id, rob_id]) = setup().await;
    let own = |who: &str| format!("/v1/tenants/{tid}/members/{who}/owner");
    let reqs = format!("/v1/tenants/{tid}/owner-requests");
    let put = |tok: &str, who: &str, owner: bool| {
        let (s, url, tok) = (s.clone(), own(who), tok.to_string());
        async move { call(&s, "PUT", &url, Some(&tok), Some(json!({"owner": owner}))).await }
    };
    let owner_count = || async {
        let (_, l) = call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/members"),
            Some(&bea),
            None,
        )
        .await;
        l["members"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["is_owner"] == true)
            .count()
    };
    // One owner: the grant is direct. Rob becomes an admin so he can be proposed later.
    assert_eq!(put(&bea, &amy_id, true).await.0, StatusCode::OK);
    call(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/members/{rob_id}"),
        Some(&bea),
        Some(json!({"role": "tenant_admin"})),
    )
    .await;
    assert_eq!(owner_count().await, 2);

    // Two owners: it is only a request, and nothing changes yet.
    let (st, m) = put(&bea, &rob_id, true).await;
    assert_eq!(st, StatusCode::ACCEPTED, "{m}");
    assert_eq!(m["is_owner"], false);
    assert_eq!(owner_count().await, 2);
    let (_, l) = call(&s, "GET", &reqs, Some(&amy), None).await;
    assert_eq!(l.as_array().unwrap().len(), 1);
    assert_eq!(l[0]["proposed_by_email"], "bea@example.org");

    // The proposer cannot confirm; a non-owner admin cannot even see the request.
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("{reqs}/{rob_id}/confirm"),
            Some(&bea),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("{reqs}/{rob_id}/confirm"),
            Some(&rob),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&s, "GET", &reqs, Some(&rob), None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(owner_count().await, 2);

    // The other owner confirms.
    let (st, m) = call(
        &s,
        "POST",
        &format!("{reqs}/{rob_id}/confirm"),
        Some(&amy),
        None,
    )
    .await;
    assert_eq!((st, &m["is_owner"]), (StatusCode::OK, &json!(true)), "{m}");
    assert_eq!(owner_count().await, 3);
    assert!(
        call(&s, "GET", &reqs, Some(&amy), None)
            .await
            .1
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("{reqs}/{rob_id}/confirm"),
            Some(&amy),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );

    // A request can be cancelled, and a stale one (over 7 days) cannot be confirmed.
    assert_eq!(put(&bea, &rob_id, false).await.0, StatusCode::OK);
    assert_eq!(put(&bea, &rob_id, true).await.0, StatusCode::ACCEPTED);
    assert_eq!(
        call(&s, "DELETE", &format!("{reqs}/{rob_id}"), Some(&amy), None)
            .await
            .0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("{reqs}/{rob_id}/confirm"),
            Some(&amy),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&s, "DELETE", &format!("{reqs}/{rob_id}"), Some(&amy), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(put(&bea, &rob_id, true).await.0, StatusCode::ACCEPTED);
    sqlx::query("UPDATE owner_requests SET created_at = now() - interval '8 days'")
        .execute(t.admin.pool())
        .await
        .unwrap();
    assert!(
        call(&s, "GET", &reqs, Some(&amy), None)
            .await
            .1
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        call(
            &s,
            "POST",
            &format!("{reqs}/{rob_id}/confirm"),
            Some(&amy),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(owner_count().await, 2);
}
