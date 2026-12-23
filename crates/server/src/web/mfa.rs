//! Second factors: authenticator codes, recovery codes and the per-role rule.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use totp_rs::{Builder, Secret, Totp};

use super::{Result, Role, User, audit, db_error, fetch_json, flow, session};
use crate::{App, token_hash, unix_us};

const RECOVERY_CODES: usize = 10;

/// The defaults are what authenticator apps expect: SHA-1, 6 digits, 30 s, ±1 step.
fn totp(secret: Vec<u8>, account: &str) -> Result<Totp> {
    Builder::new()
        .with_secret(secret)
        .with_issuer(Some("lightmon"))
        .with_account_name(account.replace(':', "_"))
        .build()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// What the Settings page shows about the signed-in account.
pub(super) async fn status(db: &PgPool, user: &User) -> Result {
    let query = sqlx::query_scalar(
        "SELECT json_build_object(
            'totp', totp_enabled,
            'has_password', password_hash IS NOT NULL,
            'recovery_left', (SELECT count(*) FROM recovery_codes WHERE user_id = u.id),
            'passkeys', (SELECT coalesce(json_agg(p ORDER BY p.id), '[]') FROM (
                SELECT id, name, extract(epoch FROM created_at)::int8 AS created,
                       extract(epoch FROM last_used_at)::int8 AS used
                FROM passkeys WHERE user_id = u.id) p))
         FROM users u WHERE id = $1",
    )
    .bind(user.id);
    fetch_json(db, query).await
}

/// Makes a new secret. It takes effect only after `enable` proves a code from it.
pub(super) async fn setup(app: &App, user: &User, password: String) -> Result {
    session::confirm_password(&app.db, user, password).await?;
    let secret = Secret::generate();
    let generator = totp(secret.as_ref().to_vec(), &user.name)?;
    let stored = sqlx::query(
        "UPDATE users SET totp_secret = $2, totp_last_step = 0
         WHERE id = $1 AND NOT totp_enabled",
    )
    .bind(user.id)
    .bind(app.vault.seal(user.id, secret.as_ref()))
    .execute(&app.db)
    .await
    .map_err(db_error)?;
    if stored.rows_affected() == 0 {
        return Err(StatusCode::CONFLICT);
    }
    let url = generator
        .to_url()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let qr = qrcode::QrCode::new(url.as_bytes())
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(200, 200)
        .build();
    Ok(json!({ "secret": secret.to_base32(), "qr_svg": qr }))
}

/// Accepts a code once: the step it belongs to must be newer than the last used.
/// `enabled` says whether a secret in use or a pending one is expected.
async fn check_totp(
    app: &App,
    user_id: i64,
    name: &str,
    code: &str,
    enabled: bool,
) -> Result<bool> {
    let row: Option<(Vec<u8>,)> = sqlx::query_as(
        "SELECT totp_secret FROM users
         WHERE id = $1 AND totp_enabled = $2 AND totp_secret IS NOT NULL",
    )
    .bind(user_id)
    .bind(enabled)
    .fetch_optional(&app.db)
    .await
    .map_err(db_error)?;
    let Some((sealed,)) = row else {
        return Ok(false);
    };
    let secret = app.vault.open(user_id, &sealed).ok_or_else(|| {
        tracing::error!(user_id, "TOTP secret does not open: wrong server key?");
        StatusCode::INTERNAL_SERVER_ERROR
    })?;
    let now = (unix_us() / 1_000_000) as u64;
    let Some(step) = totp(secret, name)?.check(code, now) else {
        return Ok(false);
    };
    let used =
        sqlx::query("UPDATE users SET totp_last_step = $2 WHERE id = $1 AND totp_last_step < $2")
            .bind(user_id)
            .bind(step as i64)
            .execute(&app.db)
            .await
            .map_err(db_error)?;
    Ok(used.rows_affected() == 1)
}

async fn use_recovery_code(db: &PgPool, user_id: i64, code: &str) -> Result<bool> {
    let code = code.trim().to_ascii_lowercase();
    let used = sqlx::query("DELETE FROM recovery_codes WHERE user_id = $1 AND code_hash = $2")
        .bind(user_id)
        .bind(token_hash(&code))
        .execute(db)
        .await
        .map_err(db_error)?;
    Ok(used.rows_affected() == 1)
}

/// Replaces the recovery codes and returns the new ones, shown only this once.
async fn new_recovery_codes(db: &PgPool, user_id: i64) -> Result<Vec<String>> {
    let codes: Vec<String> = (0..RECOVERY_CODES)
        .map(|_| {
            // 64 bits: too many to guess from the stored hash.
            let hex = hex::encode(rand::random::<[u8; 8]>());
            format!(
                "{}-{}-{}-{}",
                &hex[..4],
                &hex[4..8],
                &hex[8..12],
                &hex[12..]
            )
        })
        .collect();
    let hashes: Vec<Vec<u8>> = codes.iter().map(|c| token_hash(c)).collect();
    let mut tx = db.begin().await.map_err(db_error)?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query("INSERT INTO recovery_codes SELECT $1, * FROM UNNEST($2::bytea[])")
        .bind(user_id)
        .bind(hashes)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(codes)
}

pub(super) async fn enable(app: &App, user: &User, code: String) -> Result {
    if !check_totp(app, user.id, &user.name, &code, false).await? {
        return Err(StatusCode::FORBIDDEN);
    }
    sqlx::query("UPDATE users SET totp_enabled = true WHERE id = $1")
        .bind(user.id)
        .execute(&app.db)
        .await
        .map_err(db_error)?;
    session::end_other_sessions(&app.db, user).await?;
    audit(&app.db, &user.name, "totp_enabled", "").await?;
    Ok(json!({ "recovery_codes": new_recovery_codes(&app.db, user.id).await? }))
}

pub(super) async fn disable(app: &App, user: &User, password: String) -> Result {
    session::confirm_password(&app.db, user, password).await?;
    let db = &app.db;
    sqlx::query(
        "UPDATE users SET totp_enabled = false, totp_secret = NULL, totp_last_step = 0
         WHERE id = $1",
    )
    .bind(user.id)
    .execute(db)
    .await
    .map_err(db_error)?;
    sqlx::query("DELETE FROM recovery_codes WHERE user_id = $1")
        .bind(user.id)
        .execute(db)
        .await
        .map_err(db_error)?;
    audit(db, &user.name, "totp_disabled", "").await?;
    Ok(json!({}))
}

pub(super) async fn regenerate_recovery(app: &App, user: &User, password: String) -> Result {
    session::confirm_password(&app.db, user, password).await?;
    audit(&app.db, &user.name, "recovery_codes_replaced", "").await?;
    Ok(json!({ "recovery_codes": new_recovery_codes(&app.db, user.id).await? }))
}

/// Second step of a password sign-in: an authenticator or recovery code.
pub(super) async fn sign_in(
    app: &App,
    ticket: String,
    code: String,
) -> Result<(Value, Option<String>)> {
    let (user_id, ()) = flow::attempt(&app.db, "mfa", &ticket).await?;
    let user_id = user_id.ok_or(StatusCode::UNAUTHORIZED)?;
    let account = session::account(&app.db, user_id).await?;
    let code = code.replace(' ', "");
    let ok = if code.len() == 6 {
        check_totp(app, user_id, &account.name, &code, true).await?
    } else {
        use_recovery_code(&app.db, user_id, &code).await?
    };
    if !ok {
        session::record_failure(&app.db, user_id, &account.name, "mfa_failed").await?;
        return Err(StatusCode::UNAUTHORIZED);
    }
    flow::finish(&app.db, &ticket).await?;
    session::start(app, user_id, &account, "password").await
}

pub(super) async fn policy(db: &PgPool) -> Result {
    let query = sqlx::query_scalar("SELECT coalesce(json_agg(role), '[]') FROM mfa_required");
    fetch_json(db, query).await
}

pub(super) async fn set_policy(db: &PgPool, actor: &User, roles: Vec<Role>) -> Result {
    let roles: Vec<&str> = roles.iter().map(|r| r.as_str()).collect();
    let mut tx = db.begin().await.map_err(db_error)?;
    sqlx::query("DELETE FROM mfa_required")
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query("INSERT INTO mfa_required SELECT DISTINCT * FROM UNNEST($1::text[])")
        .bind(&roles)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    audit(db, &actor.name, "set_mfa_policy", &roles.join(", ")).await?;
    Ok(json!({}))
}

/// Removes every second factor, for someone who lost their device.
pub(super) async fn clear(db: &PgPool, user_id: i64) -> sqlx::Result<()> {
    for query in [
        "UPDATE users SET totp_enabled = false, totp_secret = NULL, totp_last_step = 0 WHERE id = $1",
        "DELETE FROM recovery_codes WHERE user_id = $1",
        "DELETE FROM passkeys WHERE user_id = $1",
        "DELETE FROM sessions WHERE user_id = $1",
    ] {
        sqlx::query(query).bind(user_id).execute(db).await?;
    }
    Ok(())
}

pub(super) async fn reset(db: &PgPool, actor: &User, id: i64) -> Result {
    // An admin removes their own factors one by one, with their password.
    if id == actor.id {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    clear(db, id).await.map_err(db_error)?;
    audit(db, &actor.name, "reset_mfa", &format!("user {id}")).await?;
    Ok(json!({}))
}
