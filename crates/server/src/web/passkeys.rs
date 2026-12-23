//! Passkeys (WebAuthn): registration, passwordless sign-in and second factor.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::{PgPool, types::Json};
use webauthn_rs::prelude::*;

use super::{Result, User, audit, db_error, flow, session, valid_name};
use crate::App;

const MAX_PASSKEYS: usize = 10;

fn webauthn(app: &App) -> Result<&Webauthn> {
    app.webauthn.as_deref().ok_or(StatusCode::NOT_FOUND)
}

fn rejected(e: WebauthnError) -> StatusCode {
    tracing::warn!("passkey refused: {e}");
    StatusCode::UNAUTHORIZED
}

async fn stored(db: &PgPool, user_id: i64) -> Result<Vec<Passkey>> {
    let rows: Vec<(Json<Passkey>,)> =
        sqlx::query_as("SELECT data FROM passkeys WHERE user_id = $1")
            .bind(user_id)
            .fetch_all(db)
            .await
            .map_err(db_error)?;
    Ok(rows.into_iter().map(|r| r.0.0).collect())
}

pub(super) async fn register_start(app: &App, user: &User, password: String) -> Result {
    let webauthn = webauthn(app)?;
    session::confirm_password(&app.db, user, password).await?;
    let existing = stored(&app.db, user.id).await?;
    if existing.len() >= MAX_PASSKEYS {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let (uuid,): (String,) = sqlx::query_as("SELECT webauthn_id::text FROM users WHERE id = $1")
        .bind(user.id)
        .fetch_one(&app.db)
        .await
        .map_err(db_error)?;
    let uuid = uuid
        .parse()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let exclude = existing.iter().map(|p| p.cred_id().clone()).collect();
    let (options, state) = webauthn
        .start_passkey_registration(uuid, &user.name, &user.name, Some(exclude))
        .map_err(rejected)?;
    let ticket = flow::start(&app.db, "passkey_register", Some(user.id), &state).await?;
    let mut options =
        serde_json::to_value(options).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    // Discoverable, so sign-in works without typing a username first.
    let selection = &mut options["publicKey"]["authenticatorSelection"];
    selection["residentKey"] = json!("required");
    selection["requireResidentKey"] = json!(true);
    Ok(json!({ "ticket": ticket, "options": options }))
}

pub(super) async fn register_finish(
    app: &App,
    user: &User,
    ticket: String,
    name: String,
    credential: RegisterPublicKeyCredential,
) -> Result {
    let webauthn = webauthn(app)?;
    let name = valid_name(&name)?;
    let (owner, state): (_, PasskeyRegistration) =
        flow::take(&app.db, "passkey_register", &ticket).await?;
    if owner != Some(user.id) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    let passkey = webauthn
        .finish_passkey_registration(&credential, &state)
        .map_err(rejected)?;
    // The unique cred_id refuses a credential already bound to any account.
    sqlx::query("INSERT INTO passkeys (user_id, cred_id, name, data) VALUES ($1, $2, $3, $4)")
        .bind(user.id)
        .bind(AsRef::<[u8]>::as_ref(passkey.cred_id()))
        .bind(name)
        .bind(Json(&passkey))
        .execute(&app.db)
        .await
        .map_err(db_error)?;
    session::end_other_sessions(&app.db, user).await?;
    audit(&app.db, &user.name, "passkey_added", name).await?;
    Ok(json!({}))
}

pub(super) async fn delete(app: &App, user: &User, password: String, id: i64) -> Result {
    session::confirm_password(&app.db, user, password).await?;
    let gone = sqlx::query("DELETE FROM passkeys WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user.id)
        .execute(&app.db)
        .await
        .map_err(db_error)?;
    if gone.rows_affected() == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    audit(&app.db, &user.name, "passkey_deleted", "").await?;
    Ok(json!({}))
}

/// Saves the signature counter and backup state the authenticator reported.
async fn remember(db: &PgPool, user_id: i64, result: &AuthenticationResult) -> Result<()> {
    let row: Option<(i64, Json<Passkey>)> =
        sqlx::query_as("SELECT id, data FROM passkeys WHERE user_id = $1 AND cred_id = $2")
            .bind(user_id)
            .bind(AsRef::<[u8]>::as_ref(result.cred_id()))
            .fetch_optional(db)
            .await
            .map_err(db_error)?;
    let (id, Json(mut passkey)) = row.ok_or(StatusCode::UNAUTHORIZED)?;
    passkey.update_credential(result);
    sqlx::query("UPDATE passkeys SET data = $2, last_used_at = now() WHERE id = $1")
        .bind(id)
        .bind(Json(passkey))
        .execute(db)
        .await
        .map_err(db_error)?;
    Ok(())
}

/// Second step of a password sign-in.
pub(super) async fn second_factor_start(app: &App, ticket: String) -> Result {
    let webauthn = webauthn(app)?;
    let (user_id, ()) = flow::attempt(&app.db, "mfa", &ticket).await?;
    let user_id = user_id.ok_or(StatusCode::UNAUTHORIZED)?;
    let passkeys = stored(&app.db, user_id).await?;
    let (options, state) = webauthn
        .start_passkey_authentication(&passkeys)
        .map_err(rejected)?;
    let challenge = flow::start(&app.db, "passkey_mfa", Some(user_id), &state).await?;
    Ok(json!({ "ticket": challenge, "options": options }))
}

pub(super) async fn second_factor_finish(
    app: &App,
    ticket: String,
    credential: PublicKeyCredential,
) -> Result<(Value, Option<String>)> {
    let webauthn = webauthn(app)?;
    let (user_id, state): (_, PasskeyAuthentication) =
        flow::take(&app.db, "passkey_mfa", &ticket).await?;
    let user_id = user_id.ok_or(StatusCode::UNAUTHORIZED)?;
    let result = webauthn
        .finish_passkey_authentication(&credential, &state)
        .map_err(rejected)?;
    remember(&app.db, user_id, &result).await?;
    let account = session::account(&app.db, user_id).await?;
    session::start(app, user_id, &account, "passkey").await
}

/// Passwordless: the authenticator says which account it holds.
pub(super) async fn sign_in_start(app: &App) -> Result {
    let (options, state) = webauthn(app)?
        .start_discoverable_authentication()
        .map_err(rejected)?;
    let ticket = flow::start(&app.db, "passkey_login", None, &state).await?;
    let mut options =
        serde_json::to_value(options).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    // The library asks for autofill mediation; this flow starts from a button.
    options.as_object_mut().map(|o| o.remove("mediation"));
    Ok(json!({ "ticket": ticket, "options": options }))
}

pub(super) async fn sign_in_finish(
    app: &App,
    ticket: String,
    credential: PublicKeyCredential,
) -> Result<(Value, Option<String>)> {
    let webauthn = webauthn(app)?;
    let (_, state): (_, DiscoverableAuthentication) =
        flow::take(&app.db, "passkey_login", &ticket).await?;
    let (uuid, cred_id) = webauthn
        .identify_discoverable_authentication(&credential)
        .map_err(rejected)?;
    let row: Option<(i64, Json<Passkey>)> = sqlx::query_as(
        "SELECT u.id, p.data FROM passkeys p JOIN users u ON u.id = p.user_id
         WHERE u.webauthn_id = $1::uuid AND p.cred_id = $2",
    )
    .bind(uuid.to_string())
    .bind(cred_id)
    .fetch_optional(&app.db)
    .await
    .map_err(db_error)?;
    // 404 lets the browser tell the password manager to drop the passkey.
    let (user_id, Json(passkey)) = row.ok_or(StatusCode::NOT_FOUND)?;
    let result = webauthn
        .finish_discoverable_authentication_v2(&credential, state, &passkey)
        .map_err(rejected)?;
    remember(&app.db, user_id, &result).await?;
    let account = session::account(&app.db, user_id).await?;
    session::start(app, user_id, &account, "passkey").await
}
