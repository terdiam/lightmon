//! Retention, enrollment tokens and the audit log. All admin-only.

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;

use super::{Result, User, audit, db_error, fetch_json, valid_name};
use crate::{App, NewToken, insert_token};

#[derive(Deserialize)]
pub(super) struct Token {
    /// The cluster's name, for a token of a Kubernetes cluster.
    cluster: Option<String>,
    group_id: Option<i64>,
    reusable: bool,
    /// Seconds from now; `None` never expires.
    valid_s: Option<i64>,
}

pub(super) async fn create(app: &App, actor: &User, token: Token) -> Result {
    let cluster = token.cluster.as_deref().map(valid_name).transpose()?;
    let ten_years = 3_650 * 86_400;
    // Every node of a cluster enrolls, so its token has to work more than once.
    if token
        .valid_s
        .is_some_and(|s| !(300..=ten_years).contains(&s))
        || (cluster.is_some() && !token.reusable)
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let new = NewToken {
        cluster,
        group_id: token.group_id,
        reusable: token.reusable,
        valid_s: token.valid_s,
    };
    let secret = insert_token(&app.db, &new, &actor.name)
        .await
        .map_err(db_error)?;
    let detail = format!(
        "{}: {}, group {:?}, valid {:?} s, reusable {}",
        &secret[..6],
        cluster.map_or("host".into(), |c| format!("cluster {c}")),
        token.group_id,
        token.valid_s,
        token.reusable
    );
    audit(&app.db, &actor.name, "create_token", &detail).await?;
    Ok(json!({ "token": secret, "server_key": hex::encode(app.key.public()) }))
}

pub(super) async fn tokens(db: &PgPool) -> Result {
    let query = sqlx::query_scalar(
        "SELECT coalesce(json_agg(t ORDER BY t.id DESC), '[]') FROM (
            SELECT t.id, t.prefix, t.kind, t.cluster, g.name AS \"group\", t.reusable, t.uses,
                   t.created_by, extract(epoch FROM t.created_at)::int8 AS created,
                   extract(epoch FROM t.used_at)::int8 AS used,
                   CASE WHEN isfinite(t.expires_at)
                        THEN extract(epoch FROM t.expires_at)::int8 END AS expires,
                   CASE WHEN t.revoked_at IS NOT NULL THEN 'revoked'
                        WHEN NOT t.reusable AND t.used_at IS NOT NULL THEN 'used'
                        WHEN t.expires_at <= now() THEN 'expired'
                        ELSE 'active' END AS status
            FROM enroll_tokens t LEFT JOIN host_groups g ON g.id = t.group_id
            ORDER BY t.id DESC LIMIT 1000
         ) t",
    );
    fetch_json(db, query).await
}

/// Hosts that enrolled with it stay.
pub(super) async fn revoke(db: &PgPool, actor: &User, id: i64) -> Result {
    let revoked: Option<(String,)> = sqlx::query_as(
        "UPDATE enroll_tokens SET revoked_at = now()
         WHERE id = $1 AND revoked_at IS NULL RETURNING prefix",
    )
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    let (prefix,) = revoked.ok_or(StatusCode::NOT_FOUND)?;
    let detail = format!("{id} {prefix}");
    audit(db, &actor.name, "revoke_token", &detail).await?;
    Ok(json!({}))
}

pub(super) async fn retention(db: &PgPool) -> Result {
    let query = sqlx::query_scalar("SELECT to_json(r) FROM retention r");
    fetch_json(db, query).await
}

pub(super) async fn audit_log(db: &PgPool) -> Result {
    let query = sqlx::query_scalar(
        "SELECT coalesce(json_agg(t ORDER BY t.id DESC), '[]') FROM (
            SELECT id, extract(epoch FROM time)::int8 AS time, username, action, detail
            FROM audit_log ORDER BY id DESC LIMIT 200
         ) t",
    );
    fetch_json(db, query).await
}

#[derive(Deserialize)]
pub(super) struct Retention {
    raw_days: i32,
    m1_days: i32,
    h1_days: i32,
    logs_days: i32,
}

pub(super) async fn set_retention(db: &PgPool, actor: &User, days: Retention) -> Result {
    let (raw, m1, h1, logs) = (days.raw_days, days.m1_days, days.h1_days, days.logs_days);
    // Lower bounds keep each rollup's refresh window inside its source's
    // retention (2 days for 1m, 3 days for 1h); see migration 0001.
    let max = 3_650;
    if !(3..=max).contains(&raw)
        || !(4..=max).contains(&m1)
        || !(4..=max).contains(&h1)
        || !(1..=max).contains(&logs)
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let mut tx = db.begin().await.map_err(db_error)?;
    for (table, days) in [
        ("samples", raw),
        ("samples_1m", m1),
        ("samples_1h", h1),
        ("logs", logs),
    ] {
        sqlx::query("SELECT remove_retention_policy($1::text::regclass, if_exists => true)")
            .bind(table)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("SELECT add_retention_policy($1::text::regclass, make_interval(days => $2))")
            .bind(table)
            .bind(days)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
    }
    sqlx::query("UPDATE retention SET raw_days = $1, m1_days = $2, h1_days = $3, logs_days = $4")
        .bind(raw)
        .bind(m1)
        .bind(h1)
        .bind(logs)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    let detail = format!("raw {raw}d, 1m {m1}d, 1h {h1}d, logs {logs}d");
    audit(db, &actor.name, "set_retention", &detail).await?;
    Ok(json!({}))
}
