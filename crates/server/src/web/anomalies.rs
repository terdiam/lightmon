//! What the server found unusual, and what to do about it.

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;

use super::{Result, User, audit, db_error, fetch_json};

/// Open ones, and those that ended in the last week.
pub(super) async fn list(db: &PgPool, user: &User) -> Result {
    let query = sqlx::query_scalar(
        "SELECT json_build_object(
            'sensitivity', (SELECT sensitivity FROM anomaly_settings),
            'days', (SELECT extract(epoch FROM now() - min(created_at)) / 86400 FROM hosts
                     WHERE $1 OR group_id IN (SELECT group_id FROM user_groups WHERE user_id = $2)),
            'list', coalesce(json_agg(t ORDER BY t.ended DESC NULLS FIRST, t.score DESC), '[]'))
         FROM (
            SELECT a.id, a.host_id, h.name AS host, a.kind, a.severity, a.title, a.detail, a.metric,
                   a.labels, a.value, a.expected, round(a.score::numeric, 1)::float8 AS score,
                   extract(epoch FROM a.started_at)::int8 AS started,
                   extract(epoch FROM a.ended_at)::int8 AS ended, a.dismissed_by,
                   EXISTS (SELECT 1 FROM alerts x WHERE x.key = 'anomaly:' || a.id) AS alerted
            FROM anomalies a JOIN hosts h ON h.id = a.host_id
            WHERE ($1 OR h.group_id IN (SELECT group_id FROM user_groups WHERE user_id = $2))
              AND (a.ended_at IS NULL OR a.ended_at > now() - interval '7 days')
            ORDER BY a.ended_at DESC NULLS FIRST LIMIT 500
         ) t",
    )
    .bind(user.admin())
    .bind(user.id);
    fetch_json(db, query).await
}

/// "This is expected": a port is known from now on; a value has to go further than
/// this one, for four weeks. By then the baseline has learned it.
pub(super) async fn dismiss(db: &PgPool, user: &User, id: i64) -> Result {
    let mut tx = db.begin().await.map_err(db_error)?;
    let done: Option<(i64, String, String)> = sqlx::query_as(
        "UPDATE anomalies SET dismissed_at = now(), dismissed_by = $4, ended_at = now()
         WHERE id = $1 AND ended_at IS NULL
           AND ($2 OR host_id IN (SELECT id FROM hosts WHERE group_id IN
                    (SELECT group_id FROM user_groups WHERE user_id = $3)))
         RETURNING host_id, key, title",
    )
    .bind(id)
    .bind(user.admin())
    .bind(user.id)
    .bind(&user.name)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    let (host_id, key, title) = done.ok_or(StatusCode::NOT_FOUND)?;
    sqlx::query(
        "UPDATE known_ports SET accepted = true
         WHERE host_id = $1 AND format('port:%s:%s:%s', host_id, protocol, port) = $2",
    )
    .bind(host_id)
    .bind(&key)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    sqlx::query(
        "UPDATE alerts SET status = 'resolved', resolved_at = now()
         WHERE key = 'anomaly:' || $1 AND status = 'firing'",
    )
    .bind(id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    audit(db, &user.name, "dismiss_anomaly", &format!("{id}: {title}")).await?;
    Ok(json!({}))
}

pub(super) async fn settings(db: &PgPool) -> Result {
    let query = sqlx::query_scalar("SELECT to_json(s) FROM anomaly_settings s");
    fetch_json(db, query).await
}

#[derive(Deserialize)]
pub(super) struct Settings {
    sensitivity: String,
    alerts: bool,
    severity: String,
    kinds: Vec<String>,
    channels: Option<Vec<i64>>,
    wait_minutes: i32,
    recover: bool,
}

pub(super) async fn set_settings(db: &PgPool, actor: &User, s: Settings) -> Result {
    let known = |all: &[&str], one: &String| all.contains(&one.as_str());
    let fine = known(&["low", "normal", "high"], &s.sensitivity)
        && known(&["warn", "crit"], &s.severity)
        && s.kinds.len() <= 4
        && s.kinds
            .iter()
            .all(|k| known(&["metric", "log", "security", "forecast"], k))
        && s.channels.as_ref().is_none_or(|c| c.len() <= 100)
        && (0..=60).contains(&s.wait_minutes);
    if !fine {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    sqlx::query(
        "UPDATE anomaly_settings SET sensitivity = $1, alerts = $2, severity = $3, kinds = $4,
             channels = $5, wait_minutes = $6, recover = $7",
    )
    .bind(&s.sensitivity)
    .bind(s.alerts)
    .bind(&s.severity)
    .bind(&s.kinds)
    .bind(&s.channels)
    .bind(s.wait_minutes)
    .bind(s.recover)
    .execute(db)
    .await
    .map_err(db_error)?;
    audit(db, &actor.name, "set_anomaly_settings", &s.sensitivity).await?;
    Ok(json!({}))
}
