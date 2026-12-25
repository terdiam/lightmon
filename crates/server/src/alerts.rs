//! Turns metrics into alerts and alerts into notifications.
//!
//! An alert goes pending -> firing -> resolved. Everything lives in the database,
//! so several servers can run this: one evaluates at a time, all of them send.

use std::{collections::BTreeMap, time::Duration};

use lightmon_protocol::Keypair;
use serde_json::Value;
use sqlx::{PgPool, types::Json};
use tokio::{task::JoinSet, time};
use url::Url;

use crate::{
    notify::{Channel, Event, Message, Sender},
    unix_us,
    vault::Vault,
};

const EVERY: Duration = Duration::from_secs(10);
/// Any number, the same on every server.
const LOCK: i64 = 0x6c69_6768_7401;
const MAX_ATTEMPTS: i32 = 8;

/// What is wrong now. `$1` is when this server started: data it could not receive
/// while it was down does not make a host offline.
const FIND: &str = "WITH scoped AS (
        SELECT r.*, h.id AS host, h.last_seen,
               h.last_seen > now() - interval '1 minute' AS online
        FROM alert_rules r
        JOIN hosts h ON (r.host_id IS NULL OR r.host_id = h.id)
                    AND (r.group_id IS NULL OR r.group_id = h.group_id)
        WHERE r.enabled AND h.last_seen IS NOT NULL
     ), hits AS (
        SELECT r.id, r.host, r.name, r.note, r.severity, s.id::text AS part, s.labels, v.value, now() AS since
        FROM scoped r
        JOIN series s ON s.host_id = r.host AND s.name = r.metric AND s.labels @> r.labels
        CROSS JOIN LATERAL (
            SELECT value FROM samples
            WHERE series_id = s.id AND time > now() - interval '5 minutes'
            ORDER BY time DESC LIMIT 1) v
        WHERE r.online
          -- The last answer of a check that was deleted or renamed says nothing any more.
          AND (r.metric NOT IN ('check_ok', 'check_ms', 'check_loss_percent', 'certificate_days')
               OR NOT s.labels ? 'check'
               OR EXISTS (SELECT 1 FROM checks c WHERE c.name = s.labels->>'check'))
          AND CASE r.op WHEN 'above' THEN v.value > r.threshold ELSE v.value < r.threshold END
        UNION ALL
        SELECT r.id, r.host, r.name, r.note, r.severity, 'offline', '{}',
               extract(epoch FROM now() - r.last_seen), greatest(r.last_seen, to_timestamp($1 / 1e6))
        FROM scoped r WHERE r.metric = 'offline' AND NOT r.online
     )
     INSERT INTO alerts (source, key, rule_id, host_id, severity, status, title, detail, labels, value, started_at)
     SELECT 'rule', format('rule:%s:%s:%s', id, host, part), id, host, severity, 'pending', name, note, labels, value, since
     FROM hits
     ON CONFLICT (key) WHERE status <> 'resolved'
     DO UPDATE SET value = excluded.value, severity = excluded.severity, checked_at = now(), clear_since = NULL";

/// Then, in the same transaction: what fires and what is over.
const SETTLE: [&str; 3] = [
    "UPDATE alerts a SET status = 'firing', fired_at = now()
     FROM alert_rules r
     WHERE a.rule_id = r.id AND a.status = 'pending' AND a.checked_at = now()
       AND a.started_at <= now() - make_interval(secs => r.for_seconds)",
    // Not seen in this round. A silent host says nothing about its disks, so its
    // alerts stay as they are.
    "WITH gone AS (
        SELECT a.id, a.status FROM alerts a
        LEFT JOIN alert_rules r ON r.id = a.rule_id AND r.enabled
        LEFT JOIN hosts h ON h.id = a.host_id
        WHERE a.source = 'rule' AND a.status <> 'resolved' AND a.checked_at < now()
          AND (r.id IS NULL OR r.metric = 'offline' OR h.last_seen > now() - interval '1 minute')
     ), dropped AS (
        DELETE FROM alerts WHERE id IN (SELECT id FROM gone WHERE status = 'pending')
     )
     UPDATE alerts SET clear_since = coalesce(clear_since, now())
     WHERE id IN (SELECT id FROM gone WHERE status = 'firing')",
    // A minute of calm, so a value around the limit does not send a message each time.
    "UPDATE alerts SET status = 'resolved', resolved_at = now()
     WHERE status = 'firing' AND clear_since <= now() - interval '1 minute'",
];

/// Fills the outbox. `{due}` alerts are marked and queued for the rule's channels.
const QUEUE: [(&str, &str, &str); 3] = [
    (
        "firing",
        "notified_at = now()",
        "a.status = 'firing' AND a.notified_at IS NULL AND a.acked_at IS NULL AND NOT alert_silenced(a)
         AND EXISTS (SELECT 1 FROM channels WHERE enabled)",
    ),
    (
        "repeat",
        "notified_at = now()",
        "a.status = 'firing' AND a.acked_at IS NULL AND NOT alert_silenced(a) AND s.repeat_minutes > 0
         AND a.notified_at <= now() - make_interval(mins => s.repeat_minutes)",
    ),
    (
        "resolved",
        "notified_at = NULL",
        "a.status = 'resolved' AND a.notified_at IS NOT NULL",
    ),
];

#[derive(Clone)]
pub struct Engine {
    db: PgPool,
    sender: Sender,
    started_us: i64,
}

#[derive(sqlx::FromRow)]
struct Claimed {
    id: i64,
    attempts: i32,
    event: String,
    channel_id: i64,
    config: Json<Value>,
    secret: Option<Vec<u8>>,
    host_id: Option<i64>,
    host: Option<String>,
    title: String,
    detail: String,
    severity: String,
    labels: Json<BTreeMap<String, String>>,
    metric: Option<String>,
    value: Option<f64>,
    started: i64,
    grouped: bool,
}

/// Opens an alert that no rule made, or updates it.
pub(crate) async fn raise(
    db: &PgPool,
    source: &str,
    key: &str,
    severity: &str,
    title: &str,
    detail: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO alerts (source, key, severity, status, title, detail, fired_at)
         VALUES ($1, $2, $3, 'firing', $4, $5, now())
         ON CONFLICT (key) WHERE status <> 'resolved'
         DO UPDATE SET detail = excluded.detail, checked_at = now()",
    )
    .bind(source)
    .bind(key)
    .bind(severity)
    .bind(title)
    .bind(detail)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn clear(db: &PgPool, key: &str) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE alerts SET status = 'resolved', resolved_at = now() WHERE key = $1 AND status = 'firing'",
    )
    .bind(key)
    .execute(db)
    .await?;
    Ok(())
}

impl Engine {
    /// `link` is where people open the UI.
    pub fn new(db: PgPool, key: &Keypair, link: Option<Url>) -> Self {
        Self {
            db,
            sender: Sender::new(Vault::new(&key.secret_bytes()), link),
            started_us: unix_us(),
        }
    }

    /// Runs until the process ends. A slow mail server does not hold up evaluation.
    pub async fn run(self) {
        let sending = self.clone();
        tokio::spawn(async move {
            let mut timer = time::interval(EVERY);
            loop {
                timer.tick().await;
                if let Err(e) = sending.deliver().await {
                    tracing::error!("sending notifications: {e}");
                }
            }
        });
        let mut timer = time::interval(EVERY);
        timer.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
        loop {
            timer.tick().await;
            if let Err(e) = self.evaluate().await {
                tracing::error!("evaluating alerts: {e}");
            }
        }
    }

    pub async fn evaluate(&self) -> sqlx::Result<()> {
        let mut tx = self.db.begin().await?;
        let (mine,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_xact_lock($1)")
            .bind(LOCK)
            .fetch_one(&mut *tx)
            .await?;
        if !mine {
            return Ok(());
        }
        sqlx::query(FIND)
            .bind(self.started_us)
            .execute(&mut *tx)
            .await?;
        for sql in SETTLE {
            sqlx::query(sql).execute(&mut *tx).await?;
        }
        for (event, mark, due) in QUEUE {
            // Fixed text only; nothing from outside is put into the SQL.
            let sql = format!(
                "WITH due AS (
                    UPDATE alerts a SET {mark} FROM alert_settings s WHERE {due}
                    RETURNING a.id, a.rule_id, a.source
                 )
                 INSERT INTO notifications (alert_id, channel_id, event)
                 SELECT due.id, c.id, $1 FROM due
                 LEFT JOIN alert_rules r ON r.id = due.rule_id
                 CROSS JOIN anomaly_settings n
                 JOIN channels c ON c.enabled AND CASE WHEN due.source = 'anomaly'
                     THEN n.channels IS NULL OR c.id = ANY(n.channels)
                     ELSE coalesce(r.all_channels, true) OR EXISTS (
                         SELECT 1 FROM alert_rule_channels rc WHERE rc.rule_id = r.id AND rc.channel_id = c.id) END
                 WHERE $1 <> 'resolved' OR CASE WHEN due.source = 'anomaly' THEN n.recover
                                                ELSE coalesce(r.notify_resolved, true) END"
            );
            sqlx::query(sqlx::AssertSqlSafe(sql))
                .bind(event)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(
            "WITH due AS (
                UPDATE alerts a SET escalated = true FROM alert_settings s, channels c
                WHERE c.id = s.escalate_channel AND c.enabled
                  AND a.status = 'firing' AND NOT a.escalated AND a.acked_at IS NULL
                  AND a.fired_at <= now() - interval '1 hour' AND NOT alert_silenced(a)
                RETURNING a.id, c.id AS channel_id
             )
             INSERT INTO notifications (alert_id, channel_id, event)
             SELECT id, channel_id, 'escalated' FROM due",
        )
        .execute(&mut *tx)
        .await?;
        // Alerts take their notifications with them.
        sqlx::query("DELETE FROM alerts WHERE status = 'resolved' AND resolved_at < now() - interval '90 days'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM silences WHERE repeat = 'none' AND ends_at < now()")
            .execute(&mut *tx)
            .await?;
        tx.commit().await
    }

    /// Sends what is due. Returns how many messages went out.
    pub async fn deliver(&self) -> sqlx::Result<usize> {
        // A claimed row comes back after two minutes if this process dies.
        let claimed: Vec<Claimed> = sqlx::query_as(
            "UPDATE notifications n
             SET attempts = n.attempts + 1, next_try_at = now() + interval '2 minutes'
             FROM channels c, alert_settings s, alerts a
             LEFT JOIN hosts h ON h.id = a.host_id
             LEFT JOIN alert_rules r ON r.id = a.rule_id
             WHERE n.id IN (
                 SELECT q.id FROM notifications q JOIN alerts qa ON qa.id = q.alert_id, alert_settings qs
                 WHERE q.status = 'queued' AND q.next_try_at <= now()
                   AND NOT (quiet_now() AND NOT (qs.critical_always AND qa.severity = 'crit'))
                 ORDER BY q.id LIMIT 200 FOR UPDATE OF q SKIP LOCKED)
               AND c.id = n.channel_id AND a.id = n.alert_id
             RETURNING n.id, n.attempts, n.event, c.id AS channel_id, c.config, c.secret,
                       a.host_id, h.name AS host, a.title, a.detail, a.severity, a.labels,
                       r.metric, a.value, extract(epoch FROM a.started_at)::int8 AS started,
                       s.group_by_host AS grouped",
        )
        .fetch_all(&self.db)
        .await?;

        let mut messages: BTreeMap<(i64, Option<i64>, i64), Vec<Claimed>> = BTreeMap::new();
        for row in claimed {
            let alone = if row.grouped { 0 } else { row.id };
            messages
                .entry((row.channel_id, row.host_id, alone))
                .or_default()
                .push(row);
        }
        let sent = messages.len();
        let mut tasks = JoinSet::new();
        for rows in messages.into_values() {
            let engine = self.clone();
            tasks.spawn(async move { engine.send(rows).await });
        }
        while let Some(result) = tasks.join_next().await {
            result.expect("sending does not panic")?;
        }
        Ok(sent)
    }

    async fn send(&self, mut rows: Vec<Claimed>) -> sqlx::Result<()> {
        rows.sort_by_key(|r| r.id);
        let ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
        let attempts = rows.iter().map(|r| r.attempts).max().unwrap_or(1);
        let first = &rows[0];
        let channel = Channel {
            id: first.channel_id,
            config: first.config.0.clone(),
            secret: first.secret.clone(),
        };
        let message = Message {
            host: first.host.clone(),
            events: rows
                .into_iter()
                .map(|r| Event {
                    kind: r.event,
                    severity: r.severity,
                    title: r.title,
                    detail: r.detail,
                    labels: r.labels.0,
                    metric: r.metric,
                    value: r.value,
                    started: r.started,
                })
                .collect(),
        };
        match self.sender.send(&channel, &message).await {
            Ok(()) => {
                sqlx::query("UPDATE notifications SET status = 'sent', sent_at = now(), error = '' WHERE id = ANY($1)")
                    .bind(&ids)
                    .execute(&self.db)
                    .await?;
            }
            Err(problem) => {
                tracing::warn!(
                    channel = channel.id,
                    attempts,
                    "notification failed: {problem}"
                );
                // 30 s, 1 min, 2 min ... at most an hour apart.
                let wait = 30.0 * 2f64.powi(attempts.clamp(1, 8) - 1);
                sqlx::query(
                    "UPDATE notifications SET error = $2,
                         status = CASE WHEN attempts >= $3 THEN 'failed' ELSE 'queued' END,
                         next_try_at = now() + make_interval(secs => $4)
                     WHERE id = ANY($1)",
                )
                .bind(&ids)
                .bind(problem.chars().take(300).collect::<String>())
                .bind(MAX_ATTEMPTS)
                .bind(wait.min(3_600.0))
                .execute(&self.db)
                .await?;
            }
        }
        Ok(())
    }
}
