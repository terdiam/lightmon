//! Second factors and single sign-on. Needs TimescaleDB, like `web.rs`.
//! Passkey ceremonies need an authenticator and are checked in a real browser.

mod common;

use std::sync::{Arc, Mutex};

use axum::{Form, Json, Router, extract::State, routing::get, routing::post};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use common::{Browser, PASSWORD, database, run_id, serve};
use lightmon_server::{Config, OidcConfig};
use openidconnect::{
    JsonWebKeyId, PrivateSigningKey,
    core::{CoreJwsSigningAlgorithm, CoreRsaPrivateSigningKey},
};
use rsa::{RsaPrivateKey, pkcs1::EncodeRsaPrivateKey, rand_core::OsRng};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use totp_rs::{Builder, Secret};

fn code(secret: &str, offset: i64) -> String {
    let totp = Builder::new()
        .with_secret(Secret::try_from_base32(secret).unwrap())
        .build()
        .unwrap();
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64;
    totp.generate((now + offset) as u64).to_string()
}

async fn create(admin: &mut Browser, name: &str, role: &str) -> i64 {
    let op = json!({"op": "create_user", "username": name, "password": PASSWORD,
        "role": role, "groups": []});
    let (status, created) = admin.call(op).await;
    assert_eq!(status, 200);
    created["id"].as_i64().unwrap()
}

/// Password step of a user with a second factor: returns the ticket.
async fn ticket(browser: &mut Browser, name: &str) -> String {
    let op = json!({"op": "login", "username": name, "password": PASSWORD});
    let (status, value) = browser.call(op).await;
    assert_eq!(status, 200);
    assert_eq!(value["mfa"]["totp"], true);
    value["mfa"]["ticket"].as_str().unwrap().to_string()
}

async fn mfa(browser: &mut Browser, ticket: &str, code: &str) -> u16 {
    let op = json!({"op": "mfa_code", "ticket": ticket, "code": code});
    browser.call(op).await.0
}

#[tokio::test]
#[ignore = "needs DATABASE_URL"]
async fn totp_recovery_policy_and_reset() {
    let db = database().await;
    let run = run_id();
    let [admin_name, name] = ["mfa-admin", "mfa-user"].map(|p| format!("{p}-{run}"));
    lightmon_server::upsert_admin(&db, &admin_name, PASSWORD.into())
        .await
        .unwrap();
    let browser = serve(db.clone(), |_| Default::default()).await;
    let mut admin = browser();
    assert_eq!(admin.login(&admin_name, PASSWORD).await, 200);
    // Operator: the other test uses viewers, and the policy is global.
    let id = create(&mut admin, &name, "operator").await;

    let mut user = browser();
    assert_eq!(user.login(&name, PASSWORD).await, 200);
    let mut elsewhere = browser();
    assert_eq!(elsewhere.login(&name, PASSWORD).await, 200);

    // A required second factor blocks everything but setting it up.
    let policy = json!({"op": "set_mfa_policy", "roles": ["operator"]});
    assert_eq!(admin.call(policy).await.0, 200);
    assert_eq!(user.call(json!({"op": "me"})).await.1["must_enroll"], true);
    assert_eq!(user.call(json!({"op": "hosts"})).await.0, 403);

    let wrong = json!({"op": "totp_setup", "password": "not the password"});
    assert_eq!(user.call(wrong).await.0, 403);
    let (status, setup) = user
        .call(json!({"op": "totp_setup", "password": PASSWORD}))
        .await;
    assert_eq!(status, 200);
    let secret = setup["secret"].as_str().unwrap().to_string();
    assert!(setup["qr_svg"].as_str().unwrap().contains("<svg"));
    let (stored,): (Vec<u8>,) = sqlx::query_as("SELECT totp_secret FROM users WHERE id = $1")
        .bind(id)
        .fetch_one(&db)
        .await
        .unwrap();
    assert_ne!(
        stored,
        Secret::try_from_base32(&secret).unwrap().as_ref(),
        "encrypted at rest"
    );

    let enable = |c: &str| json!({"op": "totp_enable", "code": c});
    assert_eq!(user.call(enable("000000x")).await.0, 403);
    let (status, enabled) = user.call(enable(&code(&secret, 0))).await;
    assert_eq!(status, 200);
    let recovery: Vec<String> = serde_json::from_value(enabled["recovery_codes"].clone()).unwrap();
    assert_eq!(recovery.len(), 10);
    assert_eq!(user.call(json!({"op": "hosts"})).await.0, 200);
    assert_eq!(
        user.call(enable(&code(&secret, 30))).await.0,
        403,
        "no new recovery codes without the password"
    );
    assert_eq!(
        elsewhere.call(json!({"op": "me"})).await.0,
        401,
        "enrolling ends other sessions"
    );

    // The password alone no longer opens a session.
    let mut again = browser();
    let t = ticket(&mut again, &name).await;
    assert!(again.cookie.is_empty());
    assert_eq!(again.call(json!({"op": "me"})).await.0, 401);
    assert_eq!(mfa(&mut again, &t, "000000").await, 401);
    let next = code(&secret, 30);
    assert_eq!(mfa(&mut again, &t, &next).await, 200);
    assert_eq!(mfa(&mut again, &t, &next).await, 401, "ticket used up");
    let t = ticket(&mut again, &name).await;
    assert_eq!(mfa(&mut again, &t, &next).await, 401, "code used up");

    // A recovery code works once.
    assert_eq!(mfa(&mut again, &t, &recovery[0]).await, 200);
    let t = ticket(&mut again, &name).await;
    assert_eq!(mfa(&mut again, &t, &recovery[0]).await, 401);

    // New tickets do not buy more guesses: five failures lock the account.
    for _ in 0..5 {
        mfa(&mut again, &t, "000000").await;
    }
    let op = json!({"op": "login", "username": name, "password": PASSWORD});
    assert_eq!(again.call(op).await.0, 401);

    // Lost device: an admin removes the factors, and the lock with them on save.
    let reset = json!({"op": "reset_mfa", "id": id});
    assert_eq!(admin.call(reset).await.0, 200);
    let unlock = json!({"op": "update_user", "id": id, "role": "operator",
        "disabled": false, "groups": [], "password": null});
    assert_eq!(admin.call(unlock).await.0, 200);
    let none = json!({"op": "set_mfa_policy", "roles": []});
    assert_eq!(admin.call(none).await.0, 200);
    assert_eq!(again.login(&name, PASSWORD).await, 200);
    assert_eq!(again.call(json!({"op": "me"})).await.0, 200);
}

/// A provider that signs whatever claims the test sets.
#[derive(Clone)]
struct Provider {
    issuer: String,
    key: Arc<String>,
    claims: Arc<Mutex<Value>>,
    challenge: Arc<Mutex<String>>,
}

fn signing_key(pem: &str) -> CoreRsaPrivateSigningKey {
    CoreRsaPrivateSigningKey::from_pem(pem, Some(JsonWebKeyId::new("k1".into()))).unwrap()
}

async fn discovery(State(p): State<Provider>) -> Json<Value> {
    Json(json!({
        "issuer": p.issuer,
        "authorization_endpoint": format!("{}/authorize", p.issuer),
        "token_endpoint": format!("{}/token", p.issuer),
        "jwks_uri": format!("{}/jwks", p.issuer),
        "response_types_supported": ["code"],
        "subject_types_supported": ["public"],
        "id_token_signing_alg_values_supported": ["RS256"],
    }))
}

async fn jwks(State(p): State<Provider>) -> Json<Value> {
    Json(json!({ "keys": [signing_key(&p.key).as_verification_key()] }))
}

async fn token(
    State(p): State<Provider>,
    Form(form): Form<std::collections::HashMap<String, String>>,
) -> Json<Value> {
    let proof = URL_SAFE_NO_PAD.encode(Sha256::digest(form["code_verifier"].as_bytes()));
    assert_eq!(proof, *p.challenge.lock().unwrap(), "PKCE");
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256","kid":"k1"}"#);
    let payload = URL_SAFE_NO_PAD.encode(p.claims.lock().unwrap().to_string());
    let body = format!("{header}.{payload}");
    let signature = signing_key(&p.key)
        .sign(
            &CoreJwsSigningAlgorithm::RsaSsaPkcs1V15Sha256,
            body.as_bytes(),
        )
        .unwrap();
    Json(json!({
        "access_token": "unused",
        "token_type": "Bearer",
        "id_token": format!("{body}.{}", URL_SAFE_NO_PAD.encode(signature)),
    }))
}

fn http() -> reqwest::Client {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
}

/// What the test changes about an otherwise good sign-in.
#[derive(Default)]
struct Twist {
    nonce: Option<&'static str>,
    without_cookie: bool,
}

/// Runs the whole redirect dance; returns where it ended and the callback URL.
async fn sso(
    browser: &mut Browser,
    provider: &Provider,
    who: Value,
    twist: Twist,
) -> (String, String) {
    let start = http()
        .get(format!("{}/api/auth/oidc/start", browser.base))
        .send()
        .await
        .unwrap();
    let cookie = start.headers()["set-cookie"].to_str().unwrap().to_string();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Lax"));
    let to = reqwest::Url::parse(start.headers()["location"].to_str().unwrap()).unwrap();
    let param = |name: &str| {
        to.query_pairs()
            .find(|(k, _)| k == name)
            .unwrap()
            .1
            .into_owned()
    };
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
    let mut claims = json!({"iss": provider.issuer, "aud": "lightmon", "iat": now,
        "exp": now + 300, "nonce": twist.nonce.map_or_else(|| param("nonce"), String::from)});
    claims
        .as_object_mut()
        .unwrap()
        .extend(who.as_object().unwrap().clone());
    *provider.claims.lock().unwrap() = claims;
    *provider.challenge.lock().unwrap() = param("code_challenge");

    let callback = format!(
        "{}/api/auth/oidc/callback?code=abc&state={}",
        browser.base,
        param("state")
    );
    let mut request = http().get(&callback);
    if !twist.without_cookie {
        request = request.header("cookie", cookie.split(';').next().unwrap());
    }
    let done = request.send().await.unwrap();
    let session = done
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find(|v| v.starts_with("lightmon_session="));
    browser.cookie = session.map_or_else(String::new, |v| v.split(';').next().unwrap().into());
    (
        done.headers()["location"].to_str().unwrap().to_string(),
        callback,
    )
}

#[tokio::test]
#[ignore = "needs DATABASE_URL"]
async fn single_sign_on() {
    let db = database().await;
    let run = run_id();
    let local = format!("local-{run}");
    lightmon_server::upsert_admin(&db, &local, PASSWORD.into())
        .await
        .unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let pem = RsaPrivateKey::new(&mut OsRng, 2048)
        .unwrap()
        .to_pkcs1_pem(Default::default())
        .unwrap();
    let provider = Provider {
        issuer: format!("http://{}", listener.local_addr().unwrap()),
        key: Arc::new(pem.to_string()),
        claims: Arc::default(),
        challenge: Arc::default(),
    };
    let app = Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/jwks", get(jwks))
        .route("/token", post(token))
        .with_state(provider.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let issuer = provider.issuer.clone();
    let browser = serve(db.clone(), |base| Config {
        public_url: Some(base.replace("127.0.0.1", "localhost").parse().unwrap()),
        oidc: Some(OidcConfig {
            issuer,
            client_id: "lightmon".into(),
            client_secret: Some("secret".into()),
            name: "Test".into(),
            role_claim: "groups".into(),
            admin: Some("ops-admins".into()),
            operator: None,
            viewer: Some("staff".into()),
            default_role: None,
        }),
        ..Config::default()
    })
    .await;

    let person = |name: &str, groups: &[&str]| json!({"sub": format!("sub-{name}-{run}"), "preferred_username": name, "groups": groups});
    let name = format!("sso-{run}");
    let mut user = browser();
    let (to, callback) = sso(
        &mut user,
        &provider,
        person(&name, &["staff"]),
        Twist::default(),
    )
    .await;
    assert_eq!(to, "/");
    let (status, me) = user.call(json!({"op": "me"})).await;
    assert_eq!((status, me["role"].as_str()), (200, Some("viewer")));

    // The role follows the provider on the next sign-in.
    sso(
        &mut user,
        &provider,
        person(&name, &["ops-admins"]),
        Twist::default(),
    )
    .await;
    assert_eq!(user.call(json!({"op": "me"})).await.1["role"], "admin");

    // No local password to sign in with.
    assert_eq!(browser().login(&name, PASSWORD).await, 401);

    let replay = http().get(&callback).send().await.unwrap();
    assert_eq!(replay.headers()["location"], "/?sso=failed");

    for (who, twist, ends) in [
        (person(&name, &["guests"]), Twist::default(), "/?sso=denied"),
        (
            person(&local, &["staff"]),
            Twist::default(),
            "/?sso=conflict",
        ),
        (
            person(&name, &["staff"]),
            Twist {
                nonce: Some("forged"),
                ..Twist::default()
            },
            "/?sso=failed",
        ),
        (
            person(&name, &["staff"]),
            Twist {
                without_cookie: true,
                ..Twist::default()
            },
            "/?sso=failed",
        ),
    ] {
        let mut other = browser();
        assert_eq!(sso(&mut other, &provider, who, twist).await.0, ends);
        assert!(other.cookie.is_empty(), "no session for {ends}");
    }
}
