//! Alerts, rules, channels and silences. Operators handle alerts of the hosts they
//! see; rules, channels and settings are for admins.

use std::collections::BTreeMap;

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, types::Json};

use super::{Result, User, audit, db_error, fetch_json, hosts::require_visible, valid_name};
use crate::{
    App,
    notify::{self, Channel, Event, Message, Secret, Sender},
};

const REFUSED: StatusCode = StatusCode::UNPROCESSABLE_ENTITY;

fn text(text: &str, max: usize) -> Result<&str> {
    let clean = |c: char| !c.is_control() || c == '\n';
    let fine = text.chars().count() <= max && text.chars().all(clean);
    fine.then_some(text.trim()).ok_or(REFUSED)
}

/// Open alerts and the last ones that ended.
pub(super) async fn list(db: &PgPool, user: &User) -> Result {
    let query = sqlx::query_scalar(
        "WITH visible AS (
            SELECT a.*, h.name AS host, alert_silenced(a) AS silenced, r.metric, r.note
            FROM alerts a
            LEFT JOIN hosts h ON h.id = a.host_id
            LEFT JOIN alert_rules r ON r.id = a.rule_id
            WHERE a.status <> 'pending'
              AND ($1 OR h.group_id IN (SELECT group_id FROM user_groups WHERE user_id = $2))
         ), chosen AS (
            (SELECT * FROM visible WHERE status = 'firing' ORDER BY fired_at DESC LIMIT 500)
            UNION ALL
            (SELECT * FROM visible WHERE status = 'resolved' ORDER BY resolved_at DESC LIMIT 200)
         )
         SELECT coalesce(json_agg(json_build_object(
             'id', id, 'source', source, 'rule_id', rule_id, 'host_id', host_id, 'host', host,
             'severity', severity, 'status', status, 'title', title, 'detail', detail,
             'labels', labels, 'metric', metric, 'value', value, 'silenced', silenced,
             'started', extract(epoch FROM started_at)::int8,
             'resolved', extract(epoch FROM resolved_at)::int8,
             'acked_by', acked_by, 'acked', extract(epoch FROM acked_at)::int8
         ) ORDER BY status, severity, fired_at DESC), '[]') FROM chosen",
    )
    .bind(user.admin())
    .bind(user.id);
    fetch_json(db, query).await
}

pub(super) async fn acknowledge(db: &PgPool, user: &User, id: i64) -> Result {
    let done: Option<(String,)> = sqlx::query_as(
        "UPDATE alerts a SET acked_at = now(), acked_by = $4
         WHERE id = $1 AND status = 'firing' AND acked_at IS NULL
           AND ($2 OR host_id IN (SELECT id FROM hosts WHERE group_id IN
                    (SELECT group_id FROM user_groups WHERE user_id = $3)))
         RETURNING title",
    )
    .bind(id)
    .bind(user.admin())
    .bind(user.id)
    .bind(&user.name)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    let (title,) = done.ok_or(StatusCode::NOT_FOUND)?;
    audit(db, &user.name, "ack_alert", &format!("{id}: {title}")).await?;
    Ok(json!({}))
}

#[derive(Deserialize)]
pub(super) struct Silence {
    host_id: Option<i64>,
    group_id: Option<i64>,
    rule_id: Option<i64>,
    /// Unix seconds.
    starts: i64,
    ends: i64,
    repeat: String,
    reason: String,
}

pub(super) async fn silences(db: &PgPool, user: &User) -> Result {
    let query = sqlx::query_scalar(
        "SELECT coalesce(json_agg(json_build_object(
             'id', s.id, 'host', h.name, 'group', g.name, 'rule', r.name,
             'starts', extract(epoch FROM s.starts_at)::int8, 'ends', extract(epoch FROM s.ends_at)::int8,
             'repeat', s.repeat, 'reason', s.reason, 'created_by', s.created_by,
             'active', silence_active(s)
         ) ORDER BY s.starts_at), '[]')
         FROM silences s
         LEFT JOIN hosts h ON h.id = s.host_id
         LEFT JOIN host_groups g ON g.id = s.group_id
         LEFT JOIN alert_rules r ON r.id = s.rule_id
         WHERE $1 OR h.group_id IN (SELECT group_id FROM user_groups WHERE user_id = $2)
                  OR s.group_id IN (SELECT group_id FROM user_groups WHERE user_id = $2)",
    )
    .bind(user.admin())
    .bind(user.id);
    fetch_json(db, query).await
}

pub(super) async fn create_silence(db: &PgPool, user: &User, s: Silence) -> Result {
    const YEAR: i64 = 366 * 86_400;
    let now = crate::unix_us() / 1_000_000;
    let length = s.ends.checked_sub(s.starts).ok_or(REFUSED)?;
    let most = match s.repeat.as_str() {
        "none" => YEAR,
        "daily" => 86_400,
        "weekly" => 7 * 86_400,
        _ => return Err(REFUSED),
    };
    let near = (now - YEAR..now + YEAR).contains(&s.starts);
    if !near || !(1..=most).contains(&length) || (s.repeat == "none" && s.ends <= now) {
        return Err(REFUSED);
    }
    match s.host_id {
        Some(host) => require_visible(db, user, host).await?,
        // Reaches further than the hosts an operator sees.
        None if !user.admin() => return Err(StatusCode::FORBIDDEN),
        None => {}
    }
    let reason = text(&s.reason, 280)?;
    sqlx::query(
        "INSERT INTO silences (host_id, group_id, rule_id, starts_at, ends_at, repeat, reason, created_by)
         VALUES ($1, $2, $3, to_timestamp($4), to_timestamp($5), $6, $7, $8)",
    )
    .bind(s.host_id)
    .bind(s.group_id)
    .bind(s.rule_id)
    .bind(s.starts as f64)
    .bind(s.ends as f64)
    .bind(&s.repeat)
    .bind(reason)
    .bind(&user.name)
    .execute(db)
    .await
    .map_err(db_error)?;
    let detail = format!(
        "host {:?}, group {:?}, rule {:?}, {length} s, {}",
        s.host_id, s.group_id, s.rule_id, s.repeat
    );
    audit(db, &user.name, "create_silence", &detail).await?;
    Ok(json!({}))
}

pub(super) async fn delete_silence(db: &PgPool, user: &User, id: i64) -> Result {
    let done = sqlx::query(
        "DELETE FROM silences WHERE id = $1 AND ($2 OR host_id IN (
             SELECT id FROM hosts WHERE group_id IN (SELECT group_id FROM user_groups WHERE user_id = $3)))",
    )
    .bind(id)
    .bind(user.admin())
    .bind(user.id)
    .execute(db)
    .await
    .map_err(db_error)?;
    if done.rows_affected() == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    audit(db, &user.name, "delete_silence", &id.to_string()).await?;
    Ok(json!({}))
}

#[derive(Deserialize)]
pub(super) struct Rule {
    /// `None` adds a rule.
    id: Option<i64>,
    name: String,
    enabled: bool,
    severity: String,
    metric: String,
    labels: BTreeMap<String, String>,
    above: bool,
    threshold: f64,
    for_seconds: i32,
    host_id: Option<i64>,
    group_id: Option<i64>,
    note: String,
    notify_resolved: bool,
    /// `None` is every channel, also ones added later.
    channels: Option<Vec<i64>>,
}

pub(super) async fn rules(db: &PgPool) -> Result {
    let query = sqlx::query_scalar(
        "SELECT coalesce(json_agg(json_build_object(
             'id', r.id, 'name', r.name, 'enabled', r.enabled, 'severity', r.severity,
             'metric', r.metric, 'labels', r.labels, 'above', r.op = 'above',
             'threshold', r.threshold, 'for_seconds', r.for_seconds,
             'host_id', r.host_id, 'group_id', r.group_id, 'note', r.note,
             'notify_resolved', r.notify_resolved,
             'channels', CASE WHEN NOT r.all_channels THEN (
                 SELECT coalesce(json_agg(channel_id), '[]') FROM alert_rule_channels WHERE rule_id = r.id) END,
             'firing', (SELECT count(*) FROM alerts a WHERE a.rule_id = r.id AND a.status = 'firing')
         ) ORDER BY r.name), '[]') FROM alert_rules r",
    );
    fetch_json(db, query).await
}

pub(super) async fn save_rule(db: &PgPool, user: &User, rule: Rule) -> Result {
    let name = valid_name(&rule.name)?;
    let word = |s: &str, max| {
        !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    let fine = ["warn", "crit"].contains(&rule.severity.as_str())
        && word(&rule.metric, 128)
        && rule.threshold.is_finite()
        && (0..=86_400).contains(&rule.for_seconds)
        && !(rule.host_id.is_some() && rule.group_id.is_some())
        && rule.labels.len() <= 4
        && rule
            .labels
            .iter()
            .all(|(k, v)| word(k, 64) && v.len() <= 256 && !v.contains('\0'))
        && rule.channels.as_ref().is_none_or(|c| c.len() <= 50);
    if !fine {
        return Err(REFUSED);
    }
    let note = text(&rule.note, 280)?;
    let mut tx = db.begin().await.map_err(db_error)?;
    let sql = match rule.id {
        None => {
            "INSERT INTO alert_rules (name, enabled, severity, metric, labels, op, threshold,
                 for_seconds, host_id, group_id, note, notify_resolved, all_channels)
             SELECT $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14 WHERE $1::int8 IS NULL
             RETURNING id"
        }
        Some(_) => {
            "UPDATE alert_rules SET name = $2, enabled = $3, severity = $4, metric = $5, labels = $6,
                 op = $7, threshold = $8, for_seconds = $9, host_id = $10, group_id = $11, note = $12,
                 notify_resolved = $13, all_channels = $14
             WHERE id = $1 RETURNING id"
        }
    };
    let saved: Option<(i64,)> = sqlx::query_as(sql)
        .bind(rule.id)
        .bind(name)
        .bind(rule.enabled)
        .bind(&rule.severity)
        .bind(&rule.metric)
        .bind(Json(&rule.labels))
        .bind(if rule.above { "above" } else { "below" })
        .bind(rule.threshold)
        .bind(rule.for_seconds)
        .bind(rule.host_id)
        .bind(rule.group_id)
        .bind(note)
        .bind(rule.notify_resolved)
        .bind(rule.channels.is_none())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
    let (id,) = saved.ok_or(StatusCode::NOT_FOUND)?;
    sqlx::query("DELETE FROM alert_rule_channels WHERE rule_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    sqlx::query(
        "INSERT INTO alert_rule_channels SELECT DISTINCT $1::int8, c FROM UNNEST($2::int8[]) AS c",
    )
    .bind(id)
    .bind(rule.channels.unwrap_or_default())
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    audit(db, &user.name, "save_rule", name).await?;
    Ok(json!({ "id": id }))
}

pub(super) async fn delete_rule(db: &PgPool, user: &User, id: i64) -> Result {
    delete(
        db,
        user,
        "delete_rule",
        "DELETE FROM alert_rules WHERE id = $1 RETURNING name",
        id,
    )
    .await
}

async fn delete(db: &PgPool, user: &User, action: &str, sql: &'static str, id: i64) -> Result {
    let gone: Option<(String,)> = sqlx::query_as(sql)
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(db_error)?;
    let (name,) = gone.ok_or(StatusCode::NOT_FOUND)?;
    audit(db, &user.name, action, &name).await?;
    Ok(json!({}))
}

#[derive(Deserialize)]
pub(super) struct ChannelForm {
    /// `None` adds a channel.
    id: Option<i64>,
    name: String,
    enabled: bool,
    settings: notify::Settings,
    /// `None` keeps the stored one.
    secret: Option<Secret>,
}

/// Secrets are never sent back, only whether there is one.
pub(super) async fn channels(db: &PgPool) -> Result {
    let query = sqlx::query_scalar(
        "SELECT coalesce(json_agg(json_build_object('id', id, 'name', name, 'kind', kind,
             'enabled', enabled, 'settings', config, 'has_secret', secret IS NOT NULL) ORDER BY name), '[]')
         FROM channels",
    );
    fetch_json(db, query).await
}

fn sender(app: &App) -> Sender {
    let link = app.public_url.as_deref().cloned();
    Sender::new(app.vault.clone(), link)
}

async fn stored(app: &App, id: i64) -> Result<Channel> {
    let row: Option<(Json<Value>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT config, secret FROM channels WHERE id = $1")
            .bind(id)
            .fetch_optional(&app.db)
            .await
            .map_err(db_error)?;
    let (config, secret) = row.ok_or(StatusCode::NOT_FOUND)?;
    Ok(Channel {
        id,
        config: config.0,
        secret,
    })
}

pub(super) async fn save_channel(app: &App, user: &User, form: ChannelForm) -> Result {
    let name = valid_name(&form.name)?;
    let sender = sender(app);
    let secret = match (form.secret, form.id) {
        (Some(secret), _) => secret,
        (None, Some(id)) => {
            let old = stored(app, id).await?;
            let before: Option<notify::Settings> = serde_json::from_value(old.config).ok();
            let same = before.is_some_and(|b| {
                b.kind() == form.settings.kind() && b.destination() == form.settings.destination()
            });
            let kept = old.secret.and_then(|s| sender.open(id, &s));
            kept.filter(|_| same).ok_or(REFUSED)?
        }
        (None, None) => return Err(REFUSED),
    };
    if !form.settings.valid(&secret) {
        return Err(REFUSED);
    }
    let mut tx = app.db.begin().await.map_err(db_error)?;
    let sql = match form.id {
        None => {
            "INSERT INTO channels (name, enabled, kind, config)
             SELECT $2, $3, $4, $5 WHERE $1::int8 IS NULL RETURNING id"
        }
        Some(_) => {
            "UPDATE channels SET name = $2, enabled = $3, config = $5
             WHERE id = $1 AND kind = $4 RETURNING id"
        }
    };
    let saved: Option<(i64,)> = sqlx::query_as(sql)
        .bind(form.id)
        .bind(name)
        .bind(form.enabled)
        .bind(form.settings.kind())
        .bind(Json(&form.settings))
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
    let (id,) = saved.ok_or(StatusCode::NOT_FOUND)?;
    sqlx::query("UPDATE channels SET secret = $2 WHERE id = $1")
        .bind(id)
        .bind(sender.seal(id, &secret))
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    audit(&app.db, &user.name, "save_channel", name).await?;
    Ok(json!({ "id": id }))
}

pub(super) async fn delete_channel(db: &PgPool, user: &User, id: i64) -> Result {
    delete(
        db,
        user,
        "delete_channel",
        "DELETE FROM channels WHERE id = $1 RETURNING name",
        id,
    )
    .await
}

/// Sends right away. `error` is what the provider or the network said.
pub(super) async fn test_channel(app: &App, user: &User, id: i64) -> Result {
    let channel = stored(app, id).await?;
    let message = Message {
        host: None,
        events: vec![Event {
            kind: "firing".into(),
            severity: "warn".into(),
            title: "Test message".into(),
            detail: format!("Sent by {}. Alerts will arrive like this one.", user.name),
            labels: BTreeMap::new(),
            metric: None,
            value: None,
            started: crate::unix_us() / 1_000_000,
        }],
    };
    let outcome = sender(app).send(&channel, &message).await;
    audit(&app.db, &user.name, "test_channel", &id.to_string()).await?;
    Ok(json!({ "error": outcome.err() }))
}

pub(super) async fn notifications(db: &PgPool) -> Result {
    let query = sqlx::query_scalar(
        "SELECT coalesce(json_agg(t ORDER BY t.id DESC), '[]') FROM (
            SELECT n.id, extract(epoch FROM coalesce(n.sent_at, n.created_at))::int8 AS time, n.event, n.status,
                   n.attempts, n.error, c.name AS channel, a.title, a.source, a.severity, a.labels, h.name AS host
            FROM notifications n JOIN channels c ON c.id = n.channel_id JOIN alerts a ON a.id = n.alert_id
            LEFT JOIN hosts h ON h.id = a.host_id
            ORDER BY n.id DESC LIMIT 500) t",
    );
    fetch_json(db, query).await
}

#[derive(Deserialize)]
pub(super) struct Settings {
    repeat_minutes: i32,
    group_by_host: bool,
    escalate_channel: Option<i64>,
    quiet: bool,
    /// `HH:MM`
    quiet_from: String,
    quiet_to: String,
    /// `Asia/Jakarta`
    quiet_zone: String,
    critical_always: bool,
}

pub(super) async fn settings(db: &PgPool) -> Result {
    let query = sqlx::query_scalar(
        "SELECT to_json(t) FROM (
            SELECT repeat_minutes, group_by_host, escalate_channel, quiet, critical_always, quiet_zone,
                   to_char(quiet_from, 'HH24:MI') AS quiet_from, to_char(quiet_to, 'HH24:MI') AS quiet_to
            FROM alert_settings) t",
    );
    fetch_json(db, query).await
}

pub(super) fn clock(text: &str) -> bool {
    let (hour, minute) = text.split_once(':').unwrap_or_default();
    let part = |p: &str, max: u8| p.len() == 2 && p.parse::<u8>().is_ok_and(|n| n < max);
    part(hour, 24) && part(minute, 60)
}

pub(super) async fn set_settings(db: &PgPool, user: &User, s: Settings) -> Result {
    let fine =
        (0..=1_440).contains(&s.repeat_minutes) && clock(&s.quiet_from) && clock(&s.quiet_to);
    if !fine {
        return Err(REFUSED);
    }
    let done = sqlx::query(
        "UPDATE alert_settings SET repeat_minutes = $1, group_by_host = $2, escalate_channel = $3,
             quiet = $4, quiet_from = $5::time, quiet_to = $6::time, quiet_zone = $7, critical_always = $8
         WHERE EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $7)",
    )
    .bind(s.repeat_minutes)
    .bind(s.group_by_host)
    .bind(s.escalate_channel)
    .bind(s.quiet)
    .bind(&s.quiet_from)
    .bind(&s.quiet_to)
    .bind(&s.quiet_zone)
    .bind(s.critical_always)
    .execute(db)
    .await
    .map_err(db_error)?;
    if done.rows_affected() == 0 {
        return Err(REFUSED);
    }
    audit(db, &user.name, "set_alert_settings", "").await?;
    Ok(json!({}))
}
