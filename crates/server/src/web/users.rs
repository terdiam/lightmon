//! Accounts.

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::{Result, Role, User, audit, db_error, fetch_json, mfa, session, valid_name};

/// Creates the first admin, or resets and unlocks an existing account.
pub async fn upsert_admin(db: &PgPool, username: &str, password: String) -> anyhow::Result<()> {
    let bad = |_| anyhow::anyhow!("username or password rejected (12 characters minimum)");
    let username = valid_name(username).map_err(bad)?;
    let hash = session::hash_new(password).await.map_err(bad)?;
    sqlx::query(
        "INSERT INTO users (username, password_hash, role) VALUES ($1, $2, 'admin')
         ON CONFLICT (username) DO UPDATE SET password_hash = $2, role = 'admin',
             disabled = false, failed_logins = 0, locked_until = NULL",
    )
    .bind(username)
    .bind(hash)
    .execute(db)
    .await?;
    // The way back in for an admin who lost their second factor.
    let (id,): (i64,) = sqlx::query_as("SELECT id FROM users WHERE username = $1")
        .bind(username)
        .fetch_one(db)
        .await?;
    mfa::clear(db, id).await?;
    audit(db, "cli", "create_admin", username).await.ok();
    Ok(())
}

/// Finds or creates the account of a verified provider identity and signs it in.
/// The role follows the provider on every sign-in.
pub(crate) async fn sso_session(
    app: &crate::App,
    subject: &str,
    username: &str,
    role: &str,
) -> std::result::Result<String, &'static str> {
    let known: Option<(i64, String, bool)> = sqlx::query_as(
        "UPDATE users SET role = $2 WHERE oidc_subject = $1 RETURNING id, username, disabled",
    )
    .bind(subject)
    .bind(role)
    .fetch_optional(&app.db)
    .await
    .map_err(|_| "failed")?;
    let (id, name) = match known {
        Some((_, _, true)) => return Err("denied"),
        Some((id, name, false)) => (id, name),
        None => {
            // Never joins an existing local account by name: that would be a takeover.
            let created: Option<(i64,)> = sqlx::query_as(
                "INSERT INTO users (username, role, oidc_subject) VALUES ($1, $2, $3)
                 ON CONFLICT (username) DO NOTHING RETURNING id",
            )
            .bind(valid_name(username).map_err(|_| "failed")?)
            .bind(role)
            .bind(subject)
            .fetch_optional(&app.db)
            .await
            .map_err(|_| "failed")?;
            let (id,) = created.ok_or("conflict")?;
            (id, username.to_string())
        }
    };
    session::create(app, id, &name, "oidc")
        .await
        .map_err(|_| "failed")
}

pub(super) async fn list(db: &PgPool) -> Result {
    let query = sqlx::query_scalar(
        "SELECT coalesce(json_agg(t ORDER BY t.username), '[]') FROM (
            SELECT u.id, u.username, u.role, u.disabled, u.avatar,
                   u.oidc_subject IS NOT NULL AS sso,
                   u.totp_enabled OR EXISTS (SELECT 1 FROM passkeys p WHERE p.user_id = u.id) AS mfa,
                   ARRAY(SELECT group_id FROM user_groups WHERE user_id = u.id) AS groups
            FROM users u
         ) t",
    );
    fetch_json(db, query).await
}

pub(super) async fn create(
    db: &PgPool,
    actor: &User,
    username: String,
    password: String,
    role: Role,
    groups: Vec<i64>,
) -> Result {
    let username = valid_name(&username)?;
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO users (username, password_hash, role) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(username)
    .bind(session::hash_new(password).await?)
    .bind(role.as_str())
    .fetch_one(db)
    .await
    .map_err(db_error)?;
    set_groups(db, id, &groups).await?;
    let detail = format!("{username} as {}", role.as_str());
    audit(db, &actor.name, "create_user", &detail).await?;
    Ok(json!({ "id": id }))
}

pub(super) struct Update {
    pub id: i64,
    pub role: Role,
    pub disabled: bool,
    pub groups: Option<Vec<i64>>,
    pub password: Option<String>,
}

pub(super) async fn update(db: &PgPool, actor: &User, change: Update) -> Result<Value> {
    let Update {
        id,
        role,
        disabled,
        groups,
        password,
    } = change;
    // Keeps at least one working admin.
    if id == actor.id && (role != Role::Admin || disabled || password.is_some()) {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let hash = match password {
        Some(password) => Some(session::hash_new(password).await?),
        None => None,
    };
    // A local password would outlive removal at the identity provider.
    if hash.is_some() {
        let (sso,): (bool,) = sqlx::query_as(
            "SELECT EXISTS (SELECT 1 FROM users WHERE id = $1 AND oidc_subject IS NOT NULL)",
        )
        .bind(id)
        .fetch_one(db)
        .await
        .map_err(db_error)?;
        if sso {
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }
    }
    let changed = sqlx::query(
        "UPDATE users SET role = $2, disabled = $3,
            password_hash = coalesce($4, password_hash),
            failed_logins = 0, locked_until = NULL
         WHERE id = $1",
    )
    .bind(id)
    .bind(role.as_str())
    .bind(disabled)
    .bind(hash)
    .execute(db)
    .await
    .map_err(db_error)?;
    if changed.rows_affected() == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    if let Some(groups) = groups {
        set_groups(db, id, &groups).await?;
    }
    if id != actor.id {
        session::end_sessions(db, id).await?;
    }
    let detail = format!("user {id}: role {}, disabled {disabled}", role.as_str());
    audit(db, &actor.name, "update_user", &detail).await?;
    Ok(json!({}))
}

/// Sessions, passkeys and group memberships go with the account. What it did stays, by name.
pub(super) async fn delete(db: &PgPool, actor: &User, id: i64) -> Result {
    // Keeps at least one working admin.
    if id == actor.id {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let gone: Option<(String,)> =
        sqlx::query_as("DELETE FROM users WHERE id = $1 RETURNING username")
            .bind(id)
            .fetch_optional(db)
            .await
            .map_err(db_error)?;
    let (name,) = gone.ok_or(StatusCode::NOT_FOUND)?;
    audit(db, &actor.name, "delete_user", &name).await?;
    Ok(json!({}))
}

pub(super) async fn change_password(
    db: &PgPool,
    user: &User,
    old: String,
    new: String,
) -> Result<()> {
    session::confirm_password(db, user, old).await?;
    sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1")
        .bind(user.id)
        .bind(session::hash_new(new).await?)
        .execute(db)
        .await
        .map_err(db_error)?;
    session::end_sessions(db, user.id).await?;
    audit(db, &user.name, "change_password", "").await
}

async fn set_groups(db: &PgPool, user_id: i64, groups: &[i64]) -> Result<()> {
    let mut tx = db.begin().await.map_err(db_error)?;
    sqlx::query("DELETE FROM user_groups WHERE user_id = $1")
        .bind(user_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query("INSERT INTO user_groups SELECT $1, * FROM UNNEST($2::int8[])")
        .bind(user_id)
        .bind(groups)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)
}

pub(super) async fn me(db: &PgPool, user: &User) -> Result {
    let (avatar,): (Option<String>,) = sqlx::query_as("SELECT avatar FROM users WHERE id = $1")
        .bind(user.id)
        .fetch_one(db)
        .await
        .map_err(db_error)?;
    Ok(
        json!({ "username": user.name, "role": user.role, "avatar": avatar,
        "must_enroll": user.must_enroll }),
    )
}

/// Only a JPEG data URL: it is shown to admins, so nothing that can carry markup.
fn valid_avatar(value: &str) -> bool {
    value.len() <= 65_536
        && value
            .strip_prefix("data:image/jpeg;base64,")
            .is_some_and(|data| {
                !data.is_empty()
                    && data
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
            })
}

pub(super) async fn set_avatar(db: &PgPool, user: &User, avatar: Option<String>) -> Result {
    if avatar.as_deref().is_some_and(|a| !valid_avatar(a)) {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    sqlx::query("UPDATE users SET avatar = $2 WHERE id = $1")
        .bind(user.id)
        .bind(&avatar)
        .execute(db)
        .await
        .map_err(db_error)?;
    audit(db, &user.name, "set_avatar", "").await?;
    me(db, user).await
}

#[cfg(test)]
mod tests {
    use super::valid_avatar;

    #[test]
    fn only_small_jpeg_data_urls_are_accepted() {
        assert!(valid_avatar("data:image/jpeg;base64,/9j/4AAQ=="));
        assert!(!valid_avatar("data:image/svg+xml;base64,PHN2Zz4="));
        assert!(!valid_avatar("data:image/jpeg;base64,\"><script>"));
        assert!(!valid_avatar("https://example.com/a.jpg"));
        assert!(!valid_avatar(&format!(
            "data:image/jpeg;base64,{}",
            "A".repeat(70_000)
        )));
    }
}
