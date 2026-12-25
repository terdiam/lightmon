//! Hosts, host groups and their history. Visibility is decided here.

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;

use super::{Result, User, audit, db_error, fetch_json, valid_name};

#[derive(Deserialize)]
pub(super) enum Range {
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "24h")]
    Day,
    #[serde(rename = "7d")]
    Week,
    #[serde(rename = "30d")]
    Month,
    #[serde(rename = "1y")]
    Year,
}

pub(super) async fn list(db: &PgPool, user: &User) -> Result {
    let query = sqlx::query_scalar(
                "SELECT coalesce(json_agg(t ORDER BY t.name, t.id), '[]') FROM (
                    SELECT h.id, h.name, h.os, h.kernel, h.group_id,
                           extract(epoch FROM h.last_seen)::int8 AS last_seen,
                           coalesce(h.last_seen > now() - interval '1 minute', false) AS online,
                           (SELECT min(severity) FROM alerts a WHERE a.host_id = h.id AND a.status = 'firing') AS alert,
                           l.cpu, l.memory_used, l.memory_total,
                           d.disk_mount, d.disk_used, d.disk_total,
                           l.load, l.uptime, l.latency_ms, l.net_rx, l.net_tx
                    FROM hosts h
                    LEFT JOIN LATERAL (
                        SELECT max(value) FILTER (WHERE name = 'cpu_percent') AS cpu,
                               max(value) FILTER (WHERE name = 'memory_used_bytes') AS memory_used,
                               max(value) FILTER (WHERE name = 'memory_total_bytes') AS memory_total,
                               max(value) FILTER (WHERE name = 'load_1') AS load,
                               max(value) FILTER (WHERE name = 'uptime_seconds') AS uptime,
                               max(value) FILTER (WHERE name = 'server_latency_ms') AS latency_ms,
                               sum(value) FILTER (WHERE name = 'net_rx_bytes_per_second' AND iface <> 'lo') AS net_rx,
                               sum(value) FILTER (WHERE name = 'net_tx_bytes_per_second' AND iface <> 'lo') AS net_tx
                        FROM (
                            SELECT DISTINCT ON (s.id) s.name, s.labels->>'iface' AS iface, x.value
                            FROM series s JOIN samples x ON x.series_id = s.id
                            WHERE s.host_id = h.id AND x.time > now() - interval '1 minute'
                              AND s.name IN ('cpu_percent', 'memory_used_bytes', 'memory_total_bytes', 'load_1',
                                             'uptime_seconds', 'server_latency_ms', 'net_rx_bytes_per_second', 'net_tx_bytes_per_second')
                            ORDER BY s.id, x.time DESC
                        ) latest
                    ) l ON true
                    LEFT JOIN LATERAL (
                        SELECT mount AS disk_mount,
                               max(value) FILTER (WHERE name = 'disk_used_bytes') AS disk_used,
                               max(value) FILTER (WHERE name = 'disk_total_bytes') AS disk_total
                        FROM (
                            SELECT DISTINCT ON (s.id) s.name, s.labels->>'mount' AS mount, x.value
                            FROM series s JOIN samples x ON x.series_id = s.id
                            WHERE s.host_id = h.id AND x.time > now() - interval '1 minute'
                              AND s.name IN ('disk_used_bytes', 'disk_total_bytes')
                            ORDER BY s.id, x.time DESC
                        ) latest
                        GROUP BY mount
                        ORDER BY max(value) FILTER (WHERE name = 'disk_used_bytes')
                               / nullif(max(value) FILTER (WHERE name = 'disk_total_bytes'), 0)
                               DESC NULLS LAST
                        LIMIT 1
                    ) d ON true
                    WHERE $1 OR h.group_id IN (SELECT group_id FROM user_groups WHERE user_id = $2)
                 ) t",
            )
            .bind(user.admin())
            .bind(user.id);
    fetch_json(db, query).await
}

pub(super) async fn groups(db: &PgPool, user: &User) -> Result {
    let query = sqlx::query_scalar(
        // How many people a group has is for admins only.
        "SELECT coalesce(json_agg(g ORDER BY g.name), '[]') FROM (
             SELECT id, name, icon, color, (SELECT count(*) FROM hosts WHERE group_id = g.id) AS hosts,
                    CASE WHEN $1 THEN (SELECT count(*) FROM user_groups WHERE group_id = g.id) END AS users
             FROM host_groups g
             WHERE $1 OR g.id IN (SELECT group_id FROM user_groups WHERE user_id = $2)) g",
    )
    .bind(user.admin())
    .bind(user.id);
    fetch_json(db, query).await
}

#[derive(Deserialize)]
pub(super) struct Group {
    name: String,
    #[serde(default = "Group::icon")]
    icon: String,
    #[serde(default = "Group::color")]
    color: String,
}

impl Group {
    fn icon() -> String {
        "cluster".into()
    }
    fn color() -> String {
        "gray".into()
    }

    /// The trimmed name, once every field is fine. The UI knows which icons and colours
    /// exist and shows its default for others; here they only have to be plain words.
    fn check(&self) -> Result<&str> {
        let word = |s: &str| {
            (1..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
        };
        if !word(&self.icon) || !word(&self.color) {
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }
        valid_name(&self.name)
    }
}

pub(super) async fn create_group(db: &PgPool, actor: &User, group: &Group) -> Result {
    let name = group.check()?;
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO host_groups (name, icon, color) VALUES ($1, $2, $3) RETURNING id",
    )
    .bind(name)
    .bind(&group.icon)
    .bind(&group.color)
    .fetch_one(db)
    .await
    .map_err(db_error)?;
    audit(db, &actor.name, "create_group", name).await?;
    Ok(json!({ "id": id }))
}

pub(super) async fn update_group(db: &PgPool, actor: &User, id: i64, group: &Group) -> Result {
    let name = group.check()?;
    let done = sqlx::query("UPDATE host_groups SET name = $2, icon = $3, color = $4 WHERE id = $1")
        .bind(id)
        .bind(name)
        .bind(&group.icon)
        .bind(&group.color)
        .execute(db)
        .await
        .map_err(db_error)?;
    if done.rows_affected() == 0 {
        return Err(StatusCode::NOT_FOUND);
    }
    audit(db, &actor.name, "update_group", &format!("{id}: {name}")).await?;
    Ok(json!({}))
}

pub(super) async fn delete_group(db: &PgPool, actor: &User, id: i64) -> Result {
    sqlx::query("DELETE FROM host_groups WHERE id = $1")
        .bind(id)
        .execute(db)
        .await
        .map_err(db_error)?;
    audit(db, &actor.name, "delete_group", &id.to_string()).await?;
    Ok(json!({}))
}

pub(super) async fn set_group(
    db: &PgPool,
    actor: &User,
    host_id: i64,
    group_id: Option<i64>,
) -> Result {
    sqlx::query("UPDATE hosts SET group_id = $2 WHERE id = $1")
        .bind(host_id)
        .bind(group_id)
        .execute(db)
        .await
        .map_err(db_error)?;
    let detail = format!("host {host_id}: group {group_id:?}");
    audit(db, &actor.name, "set_host_group", &detail).await?;
    Ok(json!({}))
}

/// Makes these the group's hosts and users. A host leaves the group it was in before.
pub(super) async fn set_members(
    db: &PgPool,
    actor: &User,
    id: i64,
    hosts: Vec<i64>,
    users: Vec<i64>,
) -> Result {
    let mut tx = db.begin().await.map_err(db_error)?;
    let group: Option<(String,)> =
        sqlx::query_as("SELECT name FROM host_groups WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
    let (name,) = group.ok_or(StatusCode::NOT_FOUND)?;
    for (statement, members) in [
        (
            "UPDATE hosts SET group_id = CASE WHEN id = ANY($2) THEN $1 END
             WHERE group_id = $1 OR id = ANY($2)",
            &hosts,
        ),
        (
            "DELETE FROM user_groups WHERE group_id = $1 AND NOT user_id = ANY($2)",
            &users,
        ),
        (
            "INSERT INTO user_groups (group_id, user_id) SELECT $1, * FROM UNNEST($2::int8[])
             ON CONFLICT DO NOTHING",
            &users,
        ),
    ] {
        sqlx::query(statement)
            .bind(id)
            .bind(members)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
    }
    tx.commit().await.map_err(db_error)?;
    let detail = format!("{name}: {} hosts, {} users", hosts.len(), users.len());
    audit(db, &actor.name, "set_group_members", &detail).await?;
    Ok(json!({}))
}

/// Also revokes the agent: its key is no longer known.
pub(super) async fn delete(db: &PgPool, actor: &User, host_id: i64) -> Result {
    // History goes with the host; samples without a series expire by retention.
    sqlx::query("DELETE FROM hosts WHERE id = $1")
        .bind(host_id)
        .execute(db)
        .await
        .map_err(db_error)?;
    audit(db, &actor.name, "delete_host", &host_id.to_string()).await?;
    Ok(json!({}))
}

/// Same answer for "no such host" and "not yours".
pub(super) async fn require_visible(db: &PgPool, user: &User, host_id: i64) -> Result<()> {
    let (visible,): (bool,) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM hosts WHERE id = $1 AND
             ($2 OR group_id IN (SELECT group_id FROM user_groups WHERE user_id = $3)))",
    )
    .bind(host_id)
    .bind(user.admin())
    .bind(user.id)
    .fetch_one(db)
    .await
    .map_err(db_error)?;
    visible.then_some(()).ok_or(StatusCode::NOT_FOUND)
}

/// `{kind: {data, updated}}`, only the kinds this host has reported.
pub(super) async fn state(db: &PgPool, user: &User, host_id: i64) -> Result {
    require_visible(db, user, host_id).await?;
    let query = sqlx::query_scalar(
        "SELECT coalesce(json_object_agg(kind, json_build_object(
             'data', data, 'updated', extract(epoch FROM updated_at)::int8)), '{}')
         FROM host_state WHERE host_id = $1 AND kind NOT IN ('packages', 'images')",
    )
    .bind(host_id);
    fetch_json(db, query).await
}

/// The last hour in a few lines, `{name: [[time, value]]}`: one host, or all that the
/// user sees. Traffic is added up, the rest is the average of the hosts.
pub(super) async fn overview(db: &PgPool, user: &User, host_id: Option<i64>) -> Result {
    if let Some(id) = host_id {
        require_visible(db, user, id).await?;
    }
    let query = sqlx::query_scalar(
        "SELECT coalesce(json_object_agg(name, points), '{}') FROM (
            SELECT name, json_agg(json_build_array(extract(epoch FROM time)::int8, value) ORDER BY time) AS points
            FROM (
                SELECT s.name, b.time,
                       CASE WHEN s.name LIKE '%_per_second' THEN sum(b.sum / b.count)
                            ELSE avg(b.sum / b.count) END AS value
                FROM series s
                JOIN hosts h ON h.id = s.host_id
                JOIN samples_1m b ON b.series_id = s.id
                WHERE b.time > now() - interval '1 hour'
                  -- Not every host has reported in the minute that is still running.
                  AND b.time < time_bucket('1 minute', now())
                  AND s.name IN ('cpu_percent', 'memory_percent', 'load_1',
                                 'pressure_cpu_percent', 'pressure_memory_percent', 'pressure_io_percent',
                                 'net_rx_bytes_per_second', 'net_tx_bytes_per_second',
                                 'disk_io_read_bytes_per_second', 'disk_io_write_bytes_per_second')
                  AND s.labels->>'iface' IS DISTINCT FROM 'lo'
                  AND ($3::int8 IS NULL OR h.id = $3)
                  AND ($1 OR h.group_id IN (SELECT group_id FROM user_groups WHERE user_id = $2))
                GROUP BY s.name, b.time
            ) minutes
            GROUP BY name
         ) t",
    )
    .bind(user.admin())
    .bind(user.id)
    .bind(host_id);
    fetch_json(db, query).await
}

pub(super) async fn metrics(
    db: &PgPool,
    user: &User,
    host_id: i64,
    names: &[String],
    range: Range,
) -> Result {
    require_visible(db, user, host_id).await?;
    if names.len() > 32 {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }

    macro_rules! query {
        ($table:literal, $value:literal) => {
            concat!(
                "SELECT coalesce(json_agg(t ORDER BY t.name, t.labels::text), '[]') FROM (
                    SELECT s.name, s.labels,
                           json_agg(json_build_array(b.at, b.value) ORDER BY b.at) AS points
                    FROM series s JOIN (
                        SELECT series_id,
                               extract(epoch FROM time_bucket($3::text::interval, time))::int8 AS at,
                               ",
                $value,
                " AS value
                        FROM ",
                $table,
                " WHERE time > now() - $4::text::interval AND series_id IN
                            (SELECT id FROM series WHERE host_id = $1 AND name = ANY($2))
                        GROUP BY 1, 2
                    ) b ON b.series_id = s.id
                    GROUP BY s.id
                 ) t"
            )
        };
    }
    const RAW: &str = query!("samples", "avg(value)");
    const MINUTE: &str = query!("samples_1m", "(sum(sum) / sum(count))::float8");
    const HOUR: &str = query!("samples_1h", "(sum(sum) / sum(count))::float8");
    let (sql, bucket, span) = match range {
        Range::Hour => (RAW, "10 seconds", "1 hour"),
        Range::Day => (MINUTE, "2 minutes", "1 day"),
        Range::Week => (MINUTE, "15 minutes", "7 days"),
        Range::Month => (HOUR, "1 hour", "30 days"),
        Range::Year => (HOUR, "1 day", "365 days"),
    };
    let query = sqlx::query_scalar(sql)
        .bind(host_id)
        .bind(names)
        .bind(bucket)
        .bind(span);
    let series = fetch_json(db, query).await?;
    let step = match range {
        Range::Hour => 10,
        Range::Day => 120,
        Range::Week => 900,
        Range::Month => 3_600,
        Range::Year => 86_400,
    };
    Ok(json!({ "step": step, "series": series }))
}
