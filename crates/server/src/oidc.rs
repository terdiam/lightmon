//! Single sign-on with any OpenID Connect provider (authorization code + PKCE).
//! These two routes are plain redirects, so only TLS protects them.

use std::time::Duration;

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{AppendHeaders, IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use openidconnect::{
    AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, Nonce, PkceCodeChallenge,
    PkceCodeVerifier, RedirectUrl, Scope, TokenResponse,
    core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata},
    reqwest,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use webauthn_rs::prelude::Url;

use crate::{App, web};

const COOKIE: &str = "lightmon_sso";

pub struct OidcConfig {
    pub issuer: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    /// Shown on the button: "Sign in with <name>".
    pub name: String,
    /// The ID token claim holding the groups or roles.
    pub role_claim: String,
    /// Claim values that grant each role, checked in this order.
    pub admin: Option<String>,
    pub operator: Option<String>,
    pub viewer: Option<String>,
    /// For accounts matching none; unset refuses them.
    pub default_role: Option<String>,
}

pub(crate) struct Oidc {
    config: OidcConfig,
    redirect: RedirectUrl,
    issuer: IssuerUrl,
    http: reqwest::Client,
}

/// What must survive the round trip to the provider.
#[derive(Serialize, Deserialize)]
struct Pending {
    nonce: String,
    verifier: String,
}

impl Oidc {
    pub fn new(config: OidcConfig, public_url: &Url) -> anyhow::Result<Self> {
        let redirect = public_url.join("/api/auth/oidc/callback")?;
        if let Some(role) = &config.default_role {
            anyhow::ensure!(
                ["admin", "operator", "viewer"].contains(&role.as_str()),
                "the default role must be admin, operator or viewer"
            );
        }
        Ok(Self {
            issuer: IssuerUrl::new(config.issuer.clone())?,
            redirect: RedirectUrl::new(redirect.into())?,
            // Following redirects would let the provider steer requests elsewhere.
            http: reqwest::ClientBuilder::new()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(10))
                .build()?,
            config,
        })
    }

    pub fn name(&self) -> &str {
        &self.config.name
    }

    // shortcut: discovery runs on every sign-in; cache it if sign-ins get frequent.
    async fn metadata(&self) -> Result<CoreProviderMetadata, &'static str> {
        CoreProviderMetadata::discover_async(self.issuer.clone(), &self.http)
            .await
            .map_err(|e| {
                tracing::error!("OIDC discovery failed: {e}");
                "failed"
            })
    }

    fn role(&self, claims: &Value) -> Option<String> {
        let held: Vec<&str> = match &claims[&self.config.role_claim] {
            Value::String(one) => vec![one],
            Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        [
            (&self.config.admin, "admin"),
            (&self.config.operator, "operator"),
            (&self.config.viewer, "viewer"),
        ]
        .into_iter()
        .find(|(value, _)| value.as_deref().is_some_and(|v| held.contains(&v)))
        .map(|(_, role)| role.to_string())
        .or_else(|| self.config.default_role.clone())
    }
}

fn cookie(app: &App, value: &str, max_age: u32) -> String {
    let secure = if app.secure_cookie { "; Secure" } else { "" };
    // Lax: it must come back on the provider's redirect.
    format!("{COOKIE}={value}; Path=/api/auth; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}")
}

/// Back to the sign-in page with a reason it can explain.
fn refused(app: &App, reason: &str) -> Response {
    let clear = [(header::SET_COOKIE, cookie(app, "", 0))];
    (clear, Redirect::to(&format!("/?sso={reason}"))).into_response()
}

pub(crate) async fn start(State(app): State<App>) -> Response {
    let Some(oidc) = app.oidc.clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Ok(metadata) = oidc.metadata().await else {
        return refused(&app, "failed");
    };
    let client = CoreClient::from_provider_metadata(
        metadata,
        ClientId::new(oidc.config.client_id.clone()),
        oidc.config.client_secret.clone().map(ClientSecret::new),
    )
    .set_redirect_uri(oidc.redirect.clone());
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let nonce = Nonce::new_random();
    let pending = Pending {
        nonce: nonce.secret().clone(),
        verifier: verifier.secret().clone(),
    };
    let Ok(state) = web::flow::start(&app.db, "oidc", None, &pending).await else {
        return refused(&app, "failed");
    };
    let (url, ..) = client
        .authorize_url(
            CoreAuthenticationFlow::AuthorizationCode,
            {
                let state = state.clone();
                move || CsrfToken::new(state)
            },
            || nonce,
        )
        .add_scope(Scope::new("profile".into()))
        .add_scope(Scope::new("email".into()))
        .set_pkce_challenge(challenge)
        .url();
    let set = AppendHeaders([(header::SET_COOKIE, cookie(&app, &state, 600))]);
    (set, Redirect::to(url.as_str())).into_response()
}

#[derive(Deserialize)]
pub(crate) struct Callback {
    code: Option<String>,
    state: Option<String>,
}

pub(crate) async fn callback(
    State(app): State<App>,
    headers: HeaderMap,
    Query(query): Query<Callback>,
) -> Response {
    let Some(oidc) = app.oidc.clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let held = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='));
    // The state must match the cookie of the browser that started the sign-in.
    let (Some(code), Some(state)) = (query.code, query.state) else {
        return refused(&app, "failed");
    };
    if held != Some(state.as_str()) {
        return refused(&app, "failed");
    }
    match sign_in(&app, &oidc, code, &state).await {
        Ok(session) => (
            AppendHeaders([
                (header::SET_COOKIE, session),
                (header::SET_COOKIE, cookie(&app, "", 0)),
            ]),
            Redirect::to("/"),
        )
            .into_response(),
        Err(reason) => refused(&app, reason),
    }
}

/// Exchanges the code, verifies the ID token and returns the session cookie.
async fn sign_in(
    app: &App,
    oidc: &Oidc,
    code: String,
    state: &str,
) -> Result<String, &'static str> {
    let failed = |what: String| {
        tracing::warn!("OIDC sign-in failed: {what}");
        "failed"
    };
    let (_, pending): (_, Pending) = web::flow::take(&app.db, "oidc", state)
        .await
        .map_err(|_| "failed")?;
    let client = CoreClient::from_provider_metadata(
        oidc.metadata().await?,
        ClientId::new(oidc.config.client_id.clone()),
        oidc.config.client_secret.clone().map(ClientSecret::new),
    )
    .set_redirect_uri(oidc.redirect.clone());
    let tokens = client
        .exchange_code(AuthorizationCode::new(code))
        .map_err(|e| failed(e.to_string()))?
        .set_pkce_verifier(PkceCodeVerifier::new(pending.verifier))
        .request_async(&oidc.http)
        .await
        .map_err(|e| failed(e.to_string()))?;
    let id_token = tokens
        .id_token()
        .ok_or_else(|| failed("no ID token".into()))?;
    // Checks signature, issuer, audience, expiry and nonce.
    let claims = id_token
        .claims(&client.id_token_verifier(), &Nonce::new(pending.nonce))
        .map_err(|e| failed(e.to_string()))?;
    // The role claim is provider-specific: read it from the payload just verified.
    let raw = id_token.to_string();
    let payload = raw.split('.').nth(1).unwrap_or_default();
    let all: Value = URL_SAFE_NO_PAD
        .decode(payload)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| failed("unreadable claims".into()))?;

    let subject = format!("{}|{}", claims.issuer().as_str(), claims.subject().as_str());
    let name: String = claims
        .preferred_username()
        .map(|n| n.as_str())
        .or_else(|| claims.email().map(|e| e.as_str()))
        .unwrap_or(claims.subject().as_str())
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    let Some(role) = oidc.role(&all) else {
        let _ = web::audit(&app.db, &name, "sso_denied", "no role").await;
        return Err("denied");
    };
    web::sso_session(app, &subject, name.trim(), &role).await
}
