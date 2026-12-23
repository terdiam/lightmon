//! Passwords, sign-in and the session cookie.

use std::sync::LazyLock;

use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use axum::http::{HeaderMap, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::sync::Semaphore;

use super::{Result, User, audit, db_error, flow};
use crate::{App, token_hash};

const SESSION_HOURS: i32 = 12;
const COOKIE: &str = "lightmon_session";
const MIN_PASSWORD: usize = 12;

// Argon2 costs ~19 MiB and real CPU per call; bound how many run at once.
static HASHING: Semaphore = Semaphore::const_new(4);
static DUMMY_HASH: LazyLock<String> = LazyLock::new(|| hash_blocking("not a real password"));

fn hash_blocking(password: &str) -> String {
    Argon2::default()
        .hash_password(password.as_bytes())
        .expect("default argon2 parameters")
        .to_string()
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    let _permit = HASHING.acquire().await.expect("never closed");
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

pub(super) async fn hash_new(password: String) -> Result<String> {
    if password.chars().count() < MIN_PASSWORD || password.len() > 1024 {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    blocking(move || hash_blocking(&password)).await
}

pub(super) async fn verify(password: String, hash: String) -> Result<bool> {
    blocking(move || {
        Argon2::default()
            .verify_password(password.as_bytes(), hash.as_str())
            .is_ok()
    })
    .await
}

pub(super) fn session_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(COOKIE)?.strip_prefix('='))
}

pub(super) async fn current_user(db: &PgPool, headers: &HeaderMap) -> Result<User> {
    let token = session_token(headers).ok_or(StatusCode::UNAUTHORIZED)?;
    // Single sign-on sessions rely on the provider's own second factor.
    let row: Option<(i64, String, String, bool)> = sqlx::query_as(
        "SELECT u.id, u.username, u.role,
                s.method = 'password' AND NOT u.totp_enabled
                AND EXISTS (SELECT 1 FROM mfa_required m WHERE m.role = u.role)
                AND NOT EXISTS (SELECT 1 FROM passkeys p WHERE p.user_id = u.id)
         FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1 AND s.expires_at > now() AND NOT u.disabled",
    )
    .bind(token_hash(token))
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    let (id, name, role, must_enroll) = row.ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(User {
        id,
        name,
        role,
        must_enroll,
        token_hash: token_hash(token),
    })
}

pub(super) fn set_cookie(app: &App, token: &str, max_age: i32) -> String {
    let secure = if app.secure_cookie { "; Secure" } else { "" };
    format!("{COOKIE}={token}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}{secure}")
}

pub(super) struct Account {
    pub name: String,
    pub role: String,
}

/// An account that may still sign in; used between the two steps of a sign-in.
pub(super) async fn account(db: &PgPool, user_id: i64) -> Result<Account> {
    let row: Option<(String, String)> = sqlx::query_as(
        "SELECT username, role FROM users
         WHERE id = $1 AND NOT disabled AND NOT coalesce(locked_until > now(), false)",
    )
    .bind(user_id)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    let (name, role) = row.ok_or(StatusCode::UNAUTHORIZED)?;
    Ok(Account { name, role })
}

/// Five wrong passwords or codes lock the account for 15 minutes.
pub(super) async fn record_failure(
    db: &PgPool,
    user_id: i64,
    name: &str,
    action: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE users SET
            locked_until = CASE WHEN failed_logins >= 4 THEN now() + interval '15 minutes' END,
            failed_logins = CASE WHEN failed_logins >= 4 THEN 0 ELSE failed_logins + 1 END
         WHERE id = $1",
    )
    .bind(user_id)
    .execute(db)
    .await
    .map_err(db_error)?;
    audit(db, name, action, "").await
}

/// Opens a session once every factor is proven. `method` is how it was proven.
pub(crate) async fn create(app: &App, user_id: i64, name: &str, method: &str) -> Result<String> {
    let token = hex::encode(rand::random::<[u8; 32]>());
    sqlx::query("UPDATE users SET failed_logins = 0, locked_until = NULL WHERE id = $1")
        .bind(user_id)
        .execute(&app.db)
        .await
        .map_err(db_error)?;
    sqlx::query("DELETE FROM sessions WHERE expires_at < now()")
        .execute(&app.db)
        .await
        .map_err(db_error)?;
    sqlx::query(
        "INSERT INTO sessions (token_hash, user_id, expires_at, method)
         VALUES ($1, $2, now() + make_interval(hours => $3), $4)",
    )
    .bind(token_hash(&token))
    .bind(user_id)
    .bind(SESSION_HOURS)
    .bind(method)
    .execute(&app.db)
    .await
    .map_err(db_error)?;
    audit(&app.db, name, "login", method).await?;
    Ok(set_cookie(app, &token, SESSION_HOURS * 3600))
}

pub(super) async fn start(
    app: &App,
    user_id: i64,
    account: &Account,
    method: &str,
) -> Result<(Value, Option<String>)> {
    let cookie = create(app, user_id, &account.name, method).await?;
    Ok((
        json!({ "username": account.name, "role": account.role }),
        Some(cookie),
    ))
}

/// The password step. With a second factor set up it returns a ticket, not a session.
pub(super) async fn login(
    app: &App,
    username: String,
    password: String,
) -> Result<(Value, Option<String>)> {
    let row: Option<(i64, Option<String>, String, bool, bool, bool)> = sqlx::query_as(
        "SELECT id, password_hash, role,
                disabled OR coalesce(locked_until > now(), false),
                totp_enabled,
                EXISTS (SELECT 1 FROM passkeys p WHERE p.user_id = users.id)
         FROM users WHERE username = $1",
    )
    .bind(&username)
    .fetch_optional(&app.db)
    .await
    .map_err(db_error)?;
    let shown: String = username.chars().take(64).collect();
    // Unknown, locked, passwordless and wrong password look and cost the same.
    let hash = row
        .as_ref()
        .and_then(|r| r.1.clone())
        .unwrap_or_else(|| DUMMY_HASH.clone());
    let matches = verify(password, hash).await?;
    let Some((id, Some(_), role, false, totp, passkey)) = row else {
        audit(&app.db, &shown, "login_refused", "").await?;
        return Err(StatusCode::UNAUTHORIZED);
    };
    if !matches {
        record_failure(&app.db, id, &shown, "login_failed").await?;
        return Err(StatusCode::UNAUTHORIZED);
    }
    if totp || passkey {
        // Failures are not reset here, or each new ticket would allow fresh guesses.
        let ticket = flow::start(&app.db, "mfa", Some(id), &()).await?;
        let mfa = json!({ "ticket": ticket, "totp": totp,
            "passkey": passkey && app.webauthn.is_some() });
        return Ok((json!({ "mfa": mfa }), None));
    }
    start(app, id, &Account { name: shown, role }, "password").await
}

/// Asks for the password again before a change to how the account signs in.
pub(super) async fn confirm_password(db: &PgPool, user: &User, password: String) -> Result<()> {
    let row: Option<(String,)> = sqlx::query_as(
        "SELECT password_hash FROM users
         WHERE id = $1 AND password_hash IS NOT NULL
           AND NOT coalesce(locked_until > now(), false)",
    )
    .bind(user.id)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    // 403, not 401: the session itself is fine.
    let (hash,) = row.ok_or(StatusCode::FORBIDDEN)?;
    if !verify(password, hash).await? {
        record_failure(db, user.id, &user.name, "password_confirm_failed").await?;
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(())
}

pub(super) async fn end_other_sessions(db: &PgPool, user: &User) -> Result<()> {
    sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND token_hash <> $2")
        .bind(user.id)
        .bind(&user.token_hash)
        .execute(db)
        .await
        .map_err(db_error)?;
    Ok(())
}

/// Also drops half-finished sign-ins.
pub(super) async fn end_sessions(db: &PgPool, user_id: i64) -> Result<()> {
    sqlx::query("DELETE FROM auth_flows WHERE user_id = $1")
        .bind(user_id)
        .execute(db)
        .await
        .map_err(db_error)?;
    sqlx::query("DELETE FROM sessions WHERE user_id = $1")
        .bind(user_id)
        .execute(db)
        .await
        .map_err(db_error)?;
    Ok(())
}

/// Ends the current session and returns the cookie that removes it.
pub(super) async fn logout(app: &App, headers: &HeaderMap) -> Result<String> {
    let token = session_token(headers).unwrap_or_default();
    sqlx::query("DELETE FROM sessions WHERE token_hash = $1")
        .bind(token_hash(token))
        .execute(&app.db)
        .await
        .map_err(db_error)?;
    Ok(set_cookie(app, "", 0))
}
