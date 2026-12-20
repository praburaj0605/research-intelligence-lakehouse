//! AM-3 (TD-074): teams grant project access together, never above the member's
//! organisation role; identity-provider teams mirror the group claim and are
//! read-only; the organisation decides which kinds may exist.

#![allow(clippy::unwrap_used)]

mod common;

use axum::http::StatusCode;
use common::{call, dev_auth};
use jsonwebtoken::{EncodingKey, Header, encode};
use rdl_api::AppState;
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

async fn ok(s: &AppState, method: &str, path: &str, tok: &str, body: Option<Value>) -> Value {
    let (st, v) = call(s, method, path, Some(tok), body).await;
    assert!(st.is_success(), "{method} {path}: {st} {v}");
    v
}

struct Org {
    s: AppState,
    _t: rdl_db::testing::TestDb,
    tid: String,
    project: String,
    alice: String,
    ids: std::collections::HashMap<&'static str, String>,
    toks: std::collections::HashMap<&'static str, String>,
}

/// alice owns the organisation; bob and carol are researchers, dave is read-only.
/// A restricted project that only alice can see.
async fn setup() -> Org {
    let (s, t) = common::state_and_db(dev_auth()).await;
    let alice = token("tm-alice");
    let tid = ok(
        &s,
        "POST",
        "/v1/tenants",
        &alice,
        Some(json!({"name": "Lab"})),
    )
    .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut ids = std::collections::HashMap::new();
    let mut toks = std::collections::HashMap::new();
    for (who, role) in [
        ("tm-bob", "researcher"),
        ("tm-carol", "researcher"),
        ("tm-dave", "read_only"),
    ] {
        let (st, _) = call(
            &s,
            "POST",
            &format!("/v1/tenants/{tid}/members"),
            Some(&alice),
            Some(json!({"email": format!("{who}@example.org"), "role": role})),
        )
        .await;
        assert_eq!(st, StatusCode::ACCEPTED);
        let tok = token(who);
        let me = ok(&s, "GET", "/v1/me", &tok, None).await;
        ids.insert(who, me["user_id"].as_str().unwrap().to_string());
        toks.insert(who, tok);
    }
    let w = ok(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/workspaces"),
        &alice,
        Some(json!({"name": "Main"})),
    )
    .await;
    let p = ok(
        &s,
        "POST",
        &format!(
            "/v1/tenants/{tid}/workspaces/{}/projects",
            w["id"].as_str().unwrap()
        ),
        &alice,
        Some(json!({"title": "Cohort"})),
    )
    .await;
    let project = p["id"].as_str().unwrap().to_string();
    ok(
        &s,
        "PUT",
        &format!("/v1/tenants/{tid}/projects/{project}/visibility"),
        &alice,
        Some(json!({"visibility": "members"})),
    )
    .await;
    Org {
        s,
        _t: t,
        tid,
        project,
        alice,
        ids,
        toks,
    }
}

impl Org {
    fn url(&self, tail: &str) -> String {
        format!("/v1/tenants/{}/{tail}", self.tid)
    }
    async fn report(&self, who: &str) -> StatusCode {
        call(
            &self.s,
            "POST",
            &self.url(&format!("projects/{}/reports", self.project)),
            Some(&self.toks[who]),
            Some(json!({"title": "R"})),
        )
        .await
        .0
    }
    async fn read(&self, who: &str) -> StatusCode {
        call(
            &self.s,
            "GET",
            &self.url(&format!("projects/{}", self.project)),
            Some(&self.toks[who]),
            None,
        )
        .await
        .0
    }
}

#[tokio::test]
async fn team_grants_give_access_capped_by_the_organisation_role() {
    let o = setup().await;
    let team = ok(
        &o.s,
        "POST",
        &o.url("teams"),
        &o.alice,
        Some(json!({"name": "Genomics"})),
    )
    .await;
    let team_id = team["id"].as_str().unwrap().to_string();
    for who in ["tm-bob", "tm-dave"] {
        let (st, _) = call(
            &o.s,
            "POST",
            &o.url(&format!("teams/{team_id}/members")),
            Some(&o.alice),
            Some(json!({"user_id": o.ids[who]})),
        )
        .await;
        assert_eq!(st, StatusCode::NO_CONTENT);
    }
    // Before any grant the restricted project does not exist for them.
    assert_eq!(o.read("tm-bob").await, StatusCode::NOT_FOUND);

    let grant = o.url(&format!("projects/{}/teams/{team_id}", o.project));
    // Members cannot grant; the project owner can.
    let (st, _) = call(
        &o.s,
        "PUT",
        &grant,
        Some(&o.toks["tm-bob"]),
        Some(json!({"role": "researcher"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::NOT_FOUND,
        "an invisible project reads as missing"
    );
    let (st, _) = call(
        &o.s,
        "PUT",
        &grant,
        Some(&o.alice),
        Some(json!({"role": "owner"})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::UNPROCESSABLE_ENTITY,
        "teams never grant ownership"
    );
    let (st, _) = call(
        &o.s,
        "PUT",
        &grant,
        Some(&o.alice),
        Some(json!({"role": "researcher"})),
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);

    assert_eq!(o.read("tm-bob").await, StatusCode::OK);
    assert_eq!(
        o.report("tm-bob").await,
        StatusCode::CREATED,
        "researcher grant writes"
    );
    assert_eq!(
        o.read("tm-dave").await,
        StatusCode::OK,
        "a read-only member sees it"
    );
    assert_eq!(
        o.report("tm-dave").await,
        StatusCode::FORBIDDEN,
        "the grant is capped by the organisation role"
    );
    assert_eq!(
        o.read("tm-carol").await,
        StatusCode::NOT_FOUND,
        "not in the team"
    );

    // The cap is enforced in the database too, not only by the API gate.
    let writable = |who: &'static str, role: rdl_core::Role| {
        let o = &o;
        let team_id = team_id.clone();
        async move {
            let _ = team_id;
            let scope = rdl_core::TenantScope {
                tenant_id: rdl_core::TenantId(o.tid.parse().unwrap()),
                actor: rdl_core::UserId(o.ids[who].parse().unwrap()),
                role,
            };
            let mut tx = o._t.db.tenant_tx(&scope).await.unwrap();
            let w: bool = sqlx::query_scalar("SELECT app_project_writable($1)")
                .bind(o.project.parse::<uuid::Uuid>().unwrap())
                .fetch_one(&mut *tx)
                .await
                .unwrap();
            w
        }
    };
    assert!(writable("tm-bob", rdl_core::Role::Researcher).await);
    assert!(
        !writable("tm-dave", rdl_core::Role::ReadOnly).await,
        "read-only members never write through a team"
    );

    // A read_only grant lets bob read but not write.
    ok(
        &o.s,
        "PUT",
        &grant,
        &o.alice,
        Some(json!({"role": "read_only"})),
    )
    .await;
    assert_eq!(o.read("tm-bob").await, StatusCode::OK);
    assert_eq!(o.report("tm-bob").await, StatusCode::FORBIDDEN);
    let listed = ok(
        &o.s,
        "GET",
        &o.url(&format!("projects/{}/teams", o.project)),
        &o.alice,
        None,
    )
    .await;
    assert_eq!(listed[0]["role"], "read_only");

    // Revoking the grant, or leaving the team, ends access.
    let (st, _) = call(&o.s, "DELETE", &grant, Some(&o.alice), None).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(o.read("tm-bob").await, StatusCode::NOT_FOUND);
    ok(
        &o.s,
        "PUT",
        &grant,
        &o.alice,
        Some(json!({"role": "researcher"})),
    )
    .await;
    let (st, _) = call(
        &o.s,
        "DELETE",
        &o.url(&format!("teams/{team_id}/members/{}", o.ids["tm-bob"])),
        Some(&o.alice),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    assert_eq!(o.read("tm-bob").await, StatusCode::NOT_FOUND);

    // Only admins manage teams.
    let (st, _) = call(
        &o.s,
        "POST",
        &o.url("teams"),
        Some(&o.toks["tm-bob"]),
        Some(json!({"name": "X"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn idp_teams_follow_the_group_claim_and_the_organisation_decides_the_kinds() {
    let o = setup().await;
    // Owner-only team source.
    let (st, _) = call(
        &o.s,
        "PUT",
        &o.url("team-source"),
        Some(&o.toks["tm-bob"]),
        Some(json!({"team_source": "idp"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, _) = call(
        &o.s,
        "PUT",
        &o.url("team-source"),
        Some(&o.alice),
        Some(json!({"team_source": "sometimes"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);

    // An idp team needs a group; a local team has none.
    let (st, _) = call(
        &o.s,
        "POST",
        &o.url("teams"),
        Some(&o.alice),
        Some(json!({"name": "A", "source": "idp"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let (st, _) = call(
        &o.s,
        "POST",
        &o.url("teams"),
        Some(&o.alice),
        Some(json!({"name": "A", "external_group": "g"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let team = ok(
        &o.s,
        "POST",
        &o.url("teams"),
        &o.alice,
        Some(json!({"name": "Lab X", "source": "idp", "external_group": "lab-x"})),
    )
    .await;
    let team_id = team["id"].as_str().unwrap().to_string();
    ok(
        &o.s,
        "PUT",
        &o.url("sso"),
        &o.alice,
        Some(json!({"enabled": true, "group_claim": "groups", "group_roles": [], "email_domains": [], "domain_role": null, "deprovision": false})),
    )
    .await;

    let bob = rdl_core::UserId(o.ids["tm-bob"].parse().unwrap());
    let members = o.url(&format!("teams/{team_id}/members"));
    o._t.db
        .sso_sync(
            bob,
            &json!({"groups": ["lab-x", "other"]}),
            Some("tm-bob@example.org"),
        )
        .await
        .unwrap();
    let m = ok(&o.s, "GET", &members, &o.alice, None).await;
    assert_eq!(m.as_array().unwrap().len(), 1);
    assert_eq!(m[0]["source"], "idp");
    // Identity-provider teams are read-only here.
    let (st, _) = call(
        &o.s,
        "POST",
        &members,
        Some(&o.alice),
        Some(json!({"user_id": o.ids["tm-carol"]})),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = call(
        &o.s,
        "DELETE",
        &format!("{members}/{}", o.ids["tm-bob"]),
        Some(&o.alice),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);

    // Leaving the group removes the membership at the next sign-in.
    o._t.db
        .sso_sync(
            bob,
            &json!({"groups": ["other"]}),
            Some("tm-bob@example.org"),
        )
        .await
        .unwrap();
    assert!(
        ok(&o.s, "GET", &members, &o.alice, None)
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );

    // With local-only teams, groups are ignored and idp teams cannot be created.
    ok(
        &o.s,
        "PUT",
        &o.url("team-source"),
        &o.alice,
        Some(json!({"team_source": "local"})),
    )
    .await;
    o._t.db
        .sso_sync(
            bob,
            &json!({"groups": ["lab-x"]}),
            Some("tm-bob@example.org"),
        )
        .await
        .unwrap();
    assert!(
        ok(&o.s, "GET", &members, &o.alice, None)
            .await
            .as_array()
            .unwrap()
            .is_empty()
    );
    let (st, _) = call(
        &o.s,
        "POST",
        &o.url("teams"),
        Some(&o.alice),
        Some(json!({"name": "Y", "source": "idp", "external_group": "y"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    // And with idp-only teams, local ones cannot.
    ok(
        &o.s,
        "PUT",
        &o.url("team-source"),
        &o.alice,
        Some(json!({"team_source": "idp"})),
    )
    .await;
    let (st, _) = call(
        &o.s,
        "POST",
        &o.url("teams"),
        Some(&o.alice),
        Some(json!({"name": "Z"})),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
}
