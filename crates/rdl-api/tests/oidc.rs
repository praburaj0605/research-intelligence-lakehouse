//! ID-004: OIDC/JWKS authentication against an in-process mock identity
//! provider. Signing keys are generated per run with the `openssl` CLI, so
//! no private key is ever committed.

#![allow(clippy::unwrap_used)]

mod common;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use common::{call, dev_auth, now, state_with};
use jsonwebtoken::jwk::{Jwk, JwkSet};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use rdl_api::AppState;
use rdl_api::config::AuthMode;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

const AUD: &str = "rdl-api";

struct Key {
    kid: String,
    alg: Algorithm,
    enc: EncodingKey,
    pem: Vec<u8>,
}

fn genkey(kid: &str, alg: Algorithm) -> Key {
    let dir = std::env::temp_dir().join(format!("rdl-oidc-{}-{}", std::process::id(), kid));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("key.pem");
    let args: &[&str] = match alg {
        Algorithm::ES256 => &["-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-256"],
        _ => &["-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"],
    };
    let ok = std::process::Command::new("openssl")
        .arg("genpkey")
        .args(args)
        .arg("-out")
        .arg(&path)
        .status()
        .expect("openssl must be installed to run OIDC tests");
    assert!(ok.success());
    let pem = std::fs::read(&path).unwrap();
    std::fs::remove_dir_all(&dir).ok();
    let enc = match alg {
        Algorithm::ES256 => EncodingKey::from_ec_pem(&pem).unwrap(),
        _ => EncodingKey::from_rsa_pem(&pem).unwrap(),
    };
    Key {
        kid: kid.into(),
        alg,
        enc,
        pem,
    }
}

/// Keys are expensive to generate (RSA), so share them across tests.
fn keys() -> &'static (Key, Key, Key) {
    static K: OnceLock<(Key, Key, Key)> = OnceLock::new();
    K.get_or_init(|| {
        (
            genkey("rsa1", Algorithm::RS256),
            genkey("rsa2", Algorithm::RS256),
            genkey("ec1", Algorithm::ES256),
        )
    })
}

fn jwk(k: &Key, include_alg: bool) -> Jwk {
    let mut j = Jwk::from_encoding_key(&k.enc, k.alg).unwrap();
    j.common.key_id = Some(k.kid.clone());
    if !include_alg {
        j.common.key_algorithm = None; // exercise algorithm inference
    }
    j
}

struct Idp {
    issuer: String,
    jwks: RwLock<JwkSet>,
    down: AtomicBool,
}

async fn start_idp(initial: Vec<Jwk>) -> Arc<Idp> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}/realms/rdl", listener.local_addr().unwrap());
    let idp = Arc::new(Idp {
        issuer,
        jwks: RwLock::new(JwkSet { keys: initial }),
        down: AtomicBool::new(false),
    });
    async fn discovery(State(i): State<Arc<Idp>>) -> Json<Value> {
        Json(
            json!({ "issuer": i.issuer, "jwks_uri": format!("{}/protocol/openid-connect/certs", i.issuer) }),
        )
    }
    async fn certs(State(i): State<Arc<Idp>>) -> Result<Json<Value>, StatusCode> {
        if i.down.load(Ordering::SeqCst) {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        Ok(Json(
            serde_json::to_value(&*i.jwks.read().unwrap()).unwrap(),
        ))
    }
    let router = axum::Router::new()
        .route(
            "/realms/rdl/.well-known/openid-configuration",
            get(discovery),
        )
        .route("/realms/rdl/protocol/openid-connect/certs", get(certs))
        .with_state(idp.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    idp
}

async fn oidc_state(idp: &Idp, tweak: impl FnOnce(&mut rdl_api::config::AuthSettings)) -> AppState {
    let mut a = dev_auth();
    a.mode = AuthMode::Oidc;
    a.hs256_secret = None;
    a.issuer = idp.issuer.clone();
    a.audience = AUD.into();
    a.algorithms = vec!["RS256".into(), "ES256".into()];
    tweak(&mut a);
    state_with(a).await
}

fn sign(k: &Key, alg: Algorithm, claims: Value) -> String {
    let mut h = Header::new(alg);
    h.kid = Some(k.kid.clone());
    encode(&h, &claims, &k.enc).unwrap()
}

fn claims(idp: &Idp, sub: &str) -> Value {
    json!({ "sub": sub, "iss": idp.issuer, "aud": AUD, "exp": now() + 600, "iat": now(), "email": format!("{sub}@uni.example") })
}

#[tokio::test]
async fn valid_rs256_token_via_discovery_and_cached_keys() {
    let (r1, _, _) = keys();
    let idp = start_idp(vec![jwk(r1, true)]).await;
    let s = oidc_state(&idp, |_| {}).await;
    let tok = sign(r1, Algorithm::RS256, claims(&idp, "oidc|alice"));
    let (st, me) = call(&s, "GET", "/v1/me", Some(&tok), None).await;
    assert_eq!(st, StatusCode::OK, "{me}");
    assert_eq!(me["subject"], "oidc|alice");
    for _ in 0..5 {
        assert_eq!(
            call(&s, "GET", "/v1/tenants", Some(&tok), None).await.0,
            StatusCode::OK
        );
    }
    assert_eq!(s.auth.jwks_fetch_count(), 1, "keys must be cached");
}

#[tokio::test]
async fn es256_key_without_alg_field_is_inferred() {
    let (_, _, e1) = keys();
    let idp = start_idp(vec![jwk(e1, false)]).await;
    let s = oidc_state(&idp, |_| {}).await;
    let tok = sign(e1, Algorithm::ES256, claims(&idp, "oidc|ec"));
    assert_eq!(
        call(&s, "GET", "/v1/me", Some(&tok), None).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn key_rotation_is_picked_up_on_unknown_kid() {
    let (r1, r2, _) = keys();
    let idp = start_idp(vec![jwk(r1, true)]).await;
    let s = oidc_state(&idp, |a| a.jwks_min_refresh_secs = 0).await;
    assert_eq!(
        call(
            &s,
            "GET",
            "/v1/me",
            Some(&sign(r1, Algorithm::RS256, claims(&idp, "u"))),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    *idp.jwks.write().unwrap() = JwkSet {
        keys: vec![jwk(r2, true)],
    };
    let (st, _) = call(
        &s,
        "GET",
        "/v1/me",
        Some(&sign(r2, Algorithm::RS256, claims(&idp, "u"))),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(s.auth.jwks_fetch_count(), 2);
}

#[tokio::test]
async fn unknown_kid_spam_is_rate_limited() {
    let (r1, _, _) = keys();
    let idp = start_idp(vec![jwk(r1, true)]).await;
    let s = oidc_state(&idp, |_| {}).await; // 30 s minimum refresh interval
    assert_eq!(
        call(
            &s,
            "GET",
            "/v1/me",
            Some(&sign(r1, Algorithm::RS256, claims(&idp, "u"))),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    for i in 0..10 {
        let mut h = Header::new(Algorithm::RS256);
        h.kid = Some(format!("random-{i}"));
        let tok = encode(&h, &claims(&idp, "u"), &r1.enc).unwrap();
        assert_eq!(
            call(&s, "GET", "/v1/me", Some(&tok), None).await.0,
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        s.auth.jwks_fetch_count(),
        1,
        "unknown kids must not trigger a fetch storm"
    );
}

#[tokio::test]
async fn algorithm_confusion_and_bad_claims_are_rejected() {
    let (r1, _, _) = keys();
    let idp = start_idp(vec![jwk(r1, true)]).await;
    let s = oidc_state(&idp, |_| {}).await;
    let good = claims(&idp, "u");

    // HS256 signed with the RSA key material as an HMAC secret.
    let mut h = Header::new(Algorithm::HS256);
    h.kid = Some("rsa1".into());
    let hs = encode(&h, &good, &EncodingKey::from_secret(&r1.pem).unwrap()).unwrap();
    // RS384 with a key published for RS256.
    let rs384 = sign(r1, Algorithm::RS384, good.clone());
    // No kid.
    let no_kid = encode(&Header::new(Algorithm::RS256), &good, &r1.enc).unwrap();

    let mut bad_iss = good.clone();
    bad_iss["iss"] = json!("https://evil.example");
    let mut bad_aud = good.clone();
    bad_aud["aud"] = json!("other-api");
    let mut expired = good.clone();
    expired["exp"] = json!(now() - 120);
    let mut future_nbf = good.clone();
    future_nbf["nbf"] = json!(now() + 3600);
    let mut no_sub = good.clone();
    no_sub.as_object_mut().unwrap().remove("sub");

    for (name, tok) in [
        ("hs256 confusion", hs),
        ("alg mismatch", rs384),
        ("missing kid", no_kid),
        ("wrong issuer", sign(r1, Algorithm::RS256, bad_iss)),
        ("wrong audience", sign(r1, Algorithm::RS256, bad_aud)),
        ("expired", sign(r1, Algorithm::RS256, expired)),
        ("not yet valid", sign(r1, Algorithm::RS256, future_nbf)),
        ("missing sub", sign(r1, Algorithm::RS256, no_sub)),
    ] {
        assert_eq!(
            call(&s, "GET", "/v1/me", Some(&tok), None).await.0,
            StatusCode::UNAUTHORIZED,
            "{name}"
        );
    }

    // Audience as an array (common with real IdPs) is accepted.
    let mut arr = good.clone();
    arr["aud"] = json!(["account", AUD]);
    assert_eq!(
        call(
            &s,
            "GET",
            "/v1/me",
            Some(&sign(r1, Algorithm::RS256, arr)),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn mfa_can_be_required() {
    let (r1, _, _) = keys();
    let idp = start_idp(vec![jwk(r1, true)]).await;
    let s = oidc_state(&idp, |a| a.require_mfa = true).await;
    let (st, body) = call(
        &s,
        "GET",
        "/v1/me",
        Some(&sign(r1, Algorithm::RS256, claims(&idp, "u"))),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "mfa_required");
    let mut c = claims(&idp, "u");
    c["amr"] = json!(["pwd", "mfa"]);
    assert_eq!(
        call(
            &s,
            "GET",
            "/v1/me",
            Some(&sign(r1, Algorithm::RS256, c)),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn known_keys_keep_working_while_the_idp_is_down() {
    let (r1, _, _) = keys();
    let idp = start_idp(vec![jwk(r1, true)]).await;
    // TTL 0: every request sees a stale cache and tries to refresh.
    let s = oidc_state(&idp, |a| {
        a.jwks_ttl_secs = 0;
        a.jwks_min_refresh_secs = 0;
    })
    .await;
    let tok = sign(r1, Algorithm::RS256, claims(&idp, "u"));
    assert_eq!(
        call(&s, "GET", "/v1/me", Some(&tok), None).await.0,
        StatusCode::OK
    );
    idp.down.store(true, Ordering::SeqCst);
    assert_eq!(
        call(&s, "GET", "/v1/me", Some(&tok), None).await.0,
        StatusCode::OK,
        "graceful degradation"
    );
}

#[tokio::test]
async fn dev_tokens_are_rejected_in_oidc_mode() {
    let (r1, _, _) = keys();
    let idp = start_idp(vec![jwk(r1, true)]).await;
    let s = oidc_state(&idp, |_| {}).await;
    let dev = rdl_api::auth::mint_dev_token(
        common::SECRET,
        &rdl_api::auth::DevClaims {
            sub: "u",
            iss: &idp.issuer,
            aud: AUD,
            exp: (now() + 600) as u64,
            email: None,
        },
    )
    .unwrap();
    assert_eq!(
        call(&s, "GET", "/v1/me", Some(&dev), None).await.0,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn invitations_need_a_verified_email_from_the_identity_provider() {
    let (r1, _, _) = keys();
    let idp = start_idp(vec![jwk(r1, true)]).await;
    let s = oidc_state(&idp, |_| {}).await;
    let mut admin = claims(&idp, "oidc|alice");
    admin["email_verified"] = json!(true);
    let at = sign(r1, Algorithm::RS256, admin);
    let (_, t) = call(
        &s,
        "POST",
        "/v1/tenants",
        Some(&at),
        Some(json!({"name":"Lab"})),
    )
    .await;
    let tid = t["id"].as_str().unwrap().to_string();
    let (st, _) = call(
        &s,
        "POST",
        &format!("/v1/tenants/{tid}/members"),
        Some(&at),
        Some(json!({"email":"bob@uni.example","role":"researcher"})),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);

    // An account claiming bob's address without verification gets nothing.
    let unverified = sign(r1, Algorithm::RS256, claims(&idp, "oidc|mallory"));
    let mut c = claims(&idp, "oidc|mallory");
    c["email"] = json!("bob@uni.example");
    let mallory = sign(r1, Algorithm::RS256, c);
    let (_, me) = call(&s, "GET", "/v1/me", Some(&mallory), None).await;
    assert!(
        me["tenants"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["id"] != tid.as_str()),
        "{me}"
    );
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/workspaces"),
            Some(&mallory),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let _ = unverified;

    // The real bob, verified by the IdP, joins.
    let mut b = claims(&idp, "oidc|bob");
    b["email"] = json!("Bob@Uni.Example");
    b["email_verified"] = json!(true);
    let bob = sign(r1, Algorithm::RS256, b);
    assert_eq!(
        call(
            &s,
            "GET",
            &format!("/v1/tenants/{tid}/workspaces"),
            Some(&bob),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
}
