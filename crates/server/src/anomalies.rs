//! Finds what no rule describes: values unlike the same hour in past weeks, new
//! listening ports, disks that will fill up. Results are in `anomalies`; those that
//! the settings ask for become alerts.

use std::time::Duration;

use sqlx::PgPool;
use tokio::time;

const EVERY: Duration = Duration::from_secs(60);
/// Any number, the same on every server.
const LOCK: i64 = 0x6c69_6768_7403;
/// Series whose baseline is worked out in one round, so that a round stays short.
const BASELINES: i64 = 1_000;

/// `(metric, name, unit, smallest spread that counts, less is odd too, kind)`.
/// The spread keeps a value that hardly ever moves from being odd at once.
const WATCHED: &str = "(VALUES
    ('cpu_percent', 'CPU usage', '%', 5, false, 'metric'),
    ('memory_percent', 'Memory usage', '%', 3, false, 'metric'),
    ('load_1', 'Load', '', 0.7, false, 'metric'),
    ('swap_used_bytes', 'Swap usage', 'bytes', 134217728, false, 'metric'),
    ('processes', 'Number of processes', '', 30, false, 'metric'),
    ('net_rx_bytes_per_second', 'Network received', 'bytes/s', 500000, false, 'metric'),
    ('net_tx_bytes_per_second', 'Network sent', 'bytes/s', 500000, false, 'metric'),
    ('disk_io_latency_ms', 'Disk latency', 'ms', 8, false, 'metric'),
    ('sensor_celsius', 'Temperature', '°C', 3, false, 'metric'),
    ('nginx_requests_per_second', 'nginx requests', '/s', 2, true, 'metric'),
    ('caddy_requests_per_second', 'Caddy requests', '/s', 2, true, 'metric'),
    ('caddy_latency_ms', 'Caddy latency', 'ms', 50, false, 'metric'),
    ('php_fpm_active', 'Busy PHP processes', '', 2, false, 'metric'),
    ('check_ms', 'Response time', 'ms', 150, false, 'metric'),
    ('log_errors_per_minute', 'Errors in the logs', 'per minute', 2, false, 'log'),
    ('ssh_failed_logins', 'Failed SSH logins in 5 minutes', '', 3, false, 'security')
  ) AS w(metric, name, unit, floor, either_way, kind)";

/// Series that have no baseline for this hour yet.
const DUE: &str = "SELECT s.id FROM series s
     JOIN {watched} ON w.metric = s.name
     JOIN hosts h ON h.id = s.host_id AND h.last_seen > now() - interval '1 minute'
     LEFT JOIN baselines b ON b.series_id = s.id
     WHERE b.hour IS DISTINCT FROM date_trunc('hour', now())
     ORDER BY b.hour NULLS FIRST LIMIT $1";

/// Medians of the same hour (and its neighbours) in the last five weeks; with less
/// than two weeks of that, of the last 24 hours. The past day never counts as usual
/// for the weekly one, or a problem would soon look normal. The series come as a list,
/// not a subquery: only then does TimescaleDB leave all others alone (27 ms, not 40 s).
const BASELINE: &str = "WITH weekly AS (
        SELECT s.series_id, s.sum / s.count AS value, k
        FROM generate_series(1, 5) k
        JOIN samples_1h s ON s.time >= date_trunc('hour', now()) - make_interval(weeks => k) - interval '1 hour'
                         AND s.time <= date_trunc('hour', now()) - make_interval(weeks => k) + interval '1 hour'
        WHERE s.time > now() - interval '36 days' AND s.time < now() - interval '6 days'
          AND s.series_id = ANY($1) AND s.count > 0
     ), enough AS (
        SELECT series_id FROM weekly GROUP BY 1 HAVING count(DISTINCT k) >= 2 AND count(*) >= 5
     ), daily AS (
        SELECT m.series_id, sum(m.sum) / sum(m.count) AS value
        FROM samples_1m m
        WHERE m.time > now() - interval '24 hours' AND m.time < now() - interval '30 minutes'
          AND m.series_id = ANY($1) AND m.count > 0
        GROUP BY m.series_id, time_bucket('10 minutes', m.time)
     ), points AS (
        SELECT series_id, value, true AS weekly FROM weekly JOIN enough USING (series_id)
        UNION ALL
        SELECT series_id, value, false FROM daily WHERE series_id NOT IN (SELECT series_id FROM enough)
     ), medians AS (
        SELECT series_id, weekly, count(*) AS n, percentile_cont(0.5) WITHIN GROUP (ORDER BY value) AS median
        FROM points GROUP BY 1, 2
     ), spreads AS (
        SELECT m.series_id, m.weekly, m.median,
               1.4826 * percentile_cont(0.5) WITHIN GROUP (ORDER BY abs(p.value - m.median)) AS spread
        FROM medians m JOIN points p USING (series_id)
        WHERE m.weekly OR m.n >= 36
        GROUP BY 1, 2, 3
     )
     INSERT INTO baselines (series_id, hour, median, spread, weekly)
     SELECT due.id, date_trunc('hour', now()), s.median, s.spread, coalesce(s.weekly, false)
     FROM unnest($1) AS due(id) LEFT JOIN spreads s ON s.series_id = due.id
     ON CONFLICT (series_id) DO UPDATE SET hour = excluded.hour, median = excluded.median,
         spread = excluded.spread, weekly = excluded.weekly";

/// Ten minutes against the baseline. An open anomaly stays until the value is well
/// back (score 3), so one near the limit does not come and go.
const UNUSUAL: &str = "WITH now_ AS (
        SELECT series_id, avg(value) AS value FROM samples
        WHERE time > now() - interval '10 minutes' AND series_id = ANY($1)
        GROUP BY 1 HAVING max(time) - min(time) > interval '5 minutes'
     ), judged AS (
        SELECT s.host_id, s.id, s.name AS metric, s.labels, w.name, w.kind, w.unit, n.value, b.median, b.weekly,
               5 * (CASE WHEN w.either_way THEN abs(n.value - b.median) ELSE n.value - b.median END)
                 / greatest(b.spread, w.floor, 0.1 * abs(b.median))
                 / CASE a.sensitivity WHEN 'low' THEN 8 WHEN 'high' THEN 3.5 ELSE 5 END AS score
        FROM now_ n
        JOIN baselines b USING (series_id)
        JOIN series s ON s.id = n.series_id
        JOIN {watched} ON w.metric = s.name
        CROSS JOIN anomaly_settings a
     )
     INSERT INTO anomalies (host_id, key, kind, severity, title, detail, metric, labels, value, expected, score)
     SELECT host_id, 'series:' || id, kind, CASE WHEN score >= 9 THEN 'crit' ELSE 'warn' END,
            name || CASE WHEN value > median THEN ' higher' ELSE ' lower' END || ' than usual',
            format('Now %s, usually %s. ', {value}, {median}) ||
            CASE WHEN weekly THEN 'Compared with this hour in past weeks.' ELSE 'Compared with the last 24 hours; there is less than two weeks of history.' END,
            metric, labels, value, median, least(score, 10)
     FROM judged j
     WHERE (score >= 5 OR (score >= 3 AND EXISTS (SELECT 1 FROM anomalies o WHERE o.key = 'series:' || j.id AND o.ended_at IS NULL)))
       AND NOT EXISTS (
           SELECT 1 FROM anomalies d WHERE d.key = 'series:' || j.id AND d.dismissed_at > now() - interval '28 days'
             AND abs(j.value - j.median) <= 1.2 * abs(d.value - d.expected))
     ON CONFLICT (key) WHERE ended_at IS NULL
     DO UPDATE SET seen_at = now(), value = excluded.value, expected = excluded.expected, detail = excluded.detail,
         score = excluded.score, title = excluded.title,
         severity = CASE WHEN anomalies.severity = 'crit' THEN 'crit' ELSE excluded.severity END";

/// Ports seen in the first hour of a host are how it was set up. High UDP ports
/// are the answers to somebody's questions, not services.
const PORTS: [&str; 3] = [
    "INSERT INTO known_ports (host_id, protocol, port, accepted)
     SELECT DISTINCT t.host_id, p->>'protocol', (p->>'port')::int,
            now() - coalesce((SELECT min(first_seen) FROM known_ports k WHERE k.host_id = t.host_id), now()) < interval '1 hour'
     FROM host_state t CROSS JOIN jsonb_array_elements(t.data) p
     WHERE t.kind = 'ports' AND (p->>'public')::bool
       AND NOT (p->>'protocol' = 'udp' AND (p->>'port')::int >= 32768)
     ON CONFLICT DO NOTHING",
    "INSERT INTO anomalies (host_id, key, kind, severity, title, detail, labels, score)
     SELECT k.host_id, format('port:%s:%s:%s', k.host_id, k.protocol, k.port), 'security', 'crit',
            format('New open port %s/%s', k.port, k.protocol),
            coalesce('Opened by ' || max(nullif(p->>'process', '')) || ', user ' || max(p->>'user') || '. ', 'User ' || max(p->>'user') || '. ')
              || 'Other machines can reach it, unless a firewall is in between.',
            jsonb_build_object('port', k.port::text, 'protocol', k.protocol), 10
     FROM known_ports k
     JOIN host_state t ON t.host_id = k.host_id AND t.kind = 'ports'
     CROSS JOIN jsonb_array_elements(t.data) p
     WHERE NOT k.accepted AND (p->>'public')::bool AND p->>'protocol' = k.protocol AND (p->>'port')::int = k.port
     GROUP BY k.host_id, k.protocol, k.port
     ON CONFLICT (key) WHERE ended_at IS NULL DO UPDATE SET seen_at = now(), detail = excluded.detail",
    // Open for a week and nobody minded.
    "UPDATE known_ports k SET accepted = true
     FROM anomalies a
     WHERE a.key = format('port:%s:%s:%s', k.host_id, k.protocol, k.port) AND NOT k.accepted
       AND a.ended_at IS NULL AND a.started_at < now() - interval '7 days'",
];

/// Disks of hosts that are there: the series of the used and of the total space.
const DISKS: &str = "SELECT u.id, t.id FROM series u
     JOIN hosts o ON o.id = u.host_id AND o.last_seen > now() - interval '1 minute'
     JOIN series t ON t.host_id = u.host_id AND t.name = 'disk_total_bytes' AND t.labels = u.labels
     WHERE u.name = 'disk_used_bytes'";

/// A straight line through a week of hourly values, if they are on one.
const FORECAST: &str = "WITH lines AS (
        SELECT u.host_id, u.id, u.labels, d.total_id,
               regr_slope(h.sum / h.count, extract(epoch FROM h.time)) * 86400 AS per_day,
               regr_r2(h.sum / h.count, extract(epoch FROM h.time)) AS fit
        FROM unnest($1, $2) AS d(id, total_id)
        JOIN series u ON u.id = d.id
        JOIN samples_1h h ON h.series_id = u.id
        WHERE h.series_id = ANY($1) AND h.time > now() - interval '7 days' AND h.count > 0
        GROUP BY 1, 2, 3, 4 HAVING count(*) >= 24
     ), ends AS (
        SELECT l.*, u.value AS used, t.value AS total, (t.value - u.value) / l.per_day AS days
        FROM lines l
        CROSS JOIN LATERAL (SELECT value FROM samples WHERE series_id = l.id AND time > now() - interval '5 minutes' ORDER BY time DESC LIMIT 1) u
        CROSS JOIN LATERAL (SELECT value FROM samples WHERE series_id = l.total_id AND time > now() - interval '5 minutes' ORDER BY time DESC LIMIT 1) t
        WHERE l.per_day > 0 AND l.fit > 0.7
     )
     INSERT INTO anomalies (host_id, key, kind, severity, title, detail, metric, labels, value, expected, score)
     SELECT host_id, 'disk:' || id, 'forecast', CASE WHEN days < 3 THEN 'crit' ELSE 'warn' END,
            CASE WHEN days < 1 THEN 'Disk full within a day' ELSE format('Disk full in about %s days', round(days)) END,
            format('%s grows by %s a day.', labels->>'mount', pg_size_pretty(per_day::int8)),
            'disk_used_bytes', labels, used, total, least(10, greatest(5, 10 - days / 3))
     FROM ends e
     WHERE days < 14
       AND NOT EXISTS (SELECT 1 FROM anomalies d WHERE d.key = 'disk:' || e.id AND d.dismissed_at > now() - interval '7 days')
     ON CONFLICT (key) WHERE ended_at IS NULL
     DO UPDATE SET seen_at = now(), title = excluded.title, detail = excluded.detail, value = excluded.value,
         expected = excluded.expected, score = excluded.score, severity = excluded.severity";

/// What this round did not see is over; a silent host says nothing either way.
const END: &str = "UPDATE anomalies a SET ended_at = now()
     FROM hosts h
     WHERE h.id = a.host_id AND a.ended_at IS NULL AND a.seen_at < now()
       AND h.last_seen > now() - interval '1 minute'";

/// In the same transaction: from anomalies to alerts and back.
const ALERTS: [&str; 2] = [
    "INSERT INTO alerts (source, key, host_id, severity, status, title, detail, labels, value, started_at, fired_at)
     SELECT 'anomaly', 'anomaly:' || a.id, a.host_id, a.severity, 'firing', a.title, a.detail, a.labels, NULL, a.started_at, now()
     FROM anomalies a CROSS JOIN anomaly_settings s
     WHERE a.ended_at IS NULL AND s.alerts AND a.kind = ANY(s.kinds)
       AND (a.severity = 'crit' OR s.severity = 'warn')
       AND a.started_at <= now() - make_interval(mins => s.wait_minutes)
     ON CONFLICT (key) WHERE status <> 'resolved'
     DO UPDATE SET checked_at = now(), severity = excluded.severity, title = excluded.title, detail = excluded.detail",
    "UPDATE alerts SET status = 'resolved', resolved_at = now()
     WHERE source = 'anomaly' AND status = 'firing' AND checked_at < now()",
];

/// Runs until the process ends.
pub async fn run(db: PgPool) {
    let mut timer = time::interval(EVERY);
    timer.set_missed_tick_behavior(time::MissedTickBehavior::Delay);
    loop {
        timer.tick().await;
        if let Err(e) = detect(&db).await {
            tracing::error!("looking for anomalies: {e}");
        }
    }
}

pub async fn detect(db: &PgPool) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    let (mine,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_xact_lock($1)")
        .bind(LOCK)
        .fetch_one(&mut *tx)
        .await?;
    if !mine {
        return Ok(());
    }
    // Fixed text only; nothing from outside is put into the SQL.
    let shown = |column: &str| {
        format!(
            "CASE WHEN unit LIKE 'bytes%' THEN pg_size_pretty({column}::int8) || substr(unit, 6)
                  ELSE rtrim(round({column}::numeric, 1) || ' ' || unit) END"
        )
    };
    let watched = |sql: &str| {
        let sql = sql.replace("{watched}", WATCHED);
        let sql = sql.replace("{value}", &shown("value"));
        sqlx::AssertSqlSafe(sql.replace("{median}", &shown("median")))
    };
    let due: Vec<i64> = sqlx::query_scalar(watched(DUE))
        .bind(BASELINES)
        .fetch_all(&mut *tx)
        .await?;
    if !due.is_empty() {
        sqlx::query(watched(BASELINE))
            .bind(due)
            .execute(&mut *tx)
            .await?;
    }
    let judged: Vec<i64> =
        sqlx::query_scalar("SELECT series_id FROM baselines WHERE median IS NOT NULL")
            .fetch_all(&mut *tx)
            .await?;
    sqlx::query(watched(UNUSUAL))
        .bind(judged)
        .execute(&mut *tx)
        .await?;
    for sql in PORTS {
        sqlx::query(sql).execute(&mut *tx).await?;
    }
    let disks: Vec<(i64, i64)> = sqlx::query_as(DISKS).fetch_all(&mut *tx).await?;
    let (used, total): (Vec<i64>, Vec<i64>) = disks.into_iter().unzip();
    sqlx::query(FORECAST)
        .bind(used)
        .bind(total)
        .execute(&mut *tx)
        .await?;
    sqlx::query(END).execute(&mut *tx).await?;
    for sql in ALERTS {
        sqlx::query(sql).execute(&mut *tx).await?;
    }
    sqlx::query("DELETE FROM anomalies WHERE ended_at < now() - interval '90 days'")
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}
