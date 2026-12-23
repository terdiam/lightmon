//! Known vulnerabilities of the hosts, their security settings and fail2ban.

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;

use super::{Result, User, audit, db_error, fetch_json};

const VISIBLE: &str = "($1 OR h.group_id IN (SELECT group_id FROM user_groups WHERE user_id = $2))";

#[derive(Deserialize)]
pub(super) struct Filter {
    host_id: Option<i64>,
    /// Also those without an update.
    #[serde(default)]
    all: bool,
}

/// One line per advisory and package, however many hosts have it; the worst first.
pub(super) async fn list(db: &PgPool, user: &User, filter: Filter) -> Result {
    let sql = format!(
        "WITH seen AS (
            SELECT f.* FROM findings f JOIN hosts h ON h.id = f.host_id
            WHERE {VISIBLE} AND ($3::int8 IS NULL OR f.host_id = $3)
         ), grouped AS (
            SELECT release, advisory, package, max(severity) AS severity, bool_or(exploited) AS exploited,
                   bool_or(fixed IS NOT NULL) AS fixable, max(fixed) AS fixed, min(installed) AS installed,
                   count(DISTINCT host_id) AS hosts, count(*) FILTER (WHERE image <> '') AS images,
                   min(first_seen) AS first_seen
            FROM seen WHERE $4 OR fixed IS NOT NULL OR exploited
            GROUP BY release, advisory, package
         )
         SELECT json_build_object(
            'total', (SELECT count(*) FROM grouped),
            'waiting', (SELECT count(DISTINCT (release, advisory, package)) FROM seen WHERE fixed IS NULL),
            'list', coalesce((SELECT json_agg(t ORDER BY t.exploited DESC, t.severity DESC, t.score DESC NULLS LAST, t.id, t.package) FROM (
                SELECT g.release, g.advisory AS id, g.package, g.severity, g.exploited, g.fixable, g.fixed,
                       g.installed, g.hosts, g.images, extract(epoch FROM g.first_seen)::int8 AS first_seen,
                       a.cves, a.summary, a.score, extract(epoch FROM a.published)::int8 AS published
                FROM grouped g LEFT JOIN advisories a ON a.release = g.release AND a.id = g.advisory
                ORDER BY g.exploited DESC, g.severity DESC, a.score DESC NULLS LAST, g.advisory, g.package
                LIMIT 2000) t), '[]'))"
    );
    let query = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(user.admin())
        .bind(user.id)
        .bind(filter.host_id)
        .bind(filter.all);
    fetch_json(db, query).await
}

/// Where one of them was found.
pub(super) async fn places(
    db: &PgPool,
    user: &User,
    release: &str,
    id: &str,
    package: &str,
) -> Result {
    let sql = format!(
        "SELECT coalesce(json_agg(t ORDER BY t.host, t.image), '[]') FROM (
            SELECT f.host_id, h.name AS host, f.image, f.installed, f.fixed,
                   extract(epoch FROM f.first_seen)::int8 AS first_seen
            FROM findings f JOIN hosts h ON h.id = f.host_id
            WHERE {VISIBLE} AND f.release = $3 AND f.advisory = $4 AND f.package = $5
            ORDER BY h.name, f.image LIMIT 1000) t"
    );
    let query = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(user.admin())
        .bind(user.id)
        .bind(release)
        .bind(id)
        .bind(package);
    fetch_json(db, query).await
}

/// Every host with its numbers, settings and fail2ban, and how fresh the data is.
pub(super) async fn overview(db: &PgPool, user: &User) -> Result {
    let sql = format!(
        "SELECT json_build_object(
            'source', (SELECT source FROM vuln_settings),
            'feeds', (SELECT coalesce(json_agg(json_build_object(
                    'release', release, 'advisories', advisories, 'error', error,
                    'fetched', extract(epoch FROM fetched_at)::int8,
                    'busy', tried_at > now() - interval '30 minutes' AND error = ''
                            AND tried_at > coalesce(fetched_at, '-infinity')) ORDER BY release), '[]') FROM vuln_feeds),
            'hosts', (SELECT coalesce(json_agg(t ORDER BY t.name), '[]') FROM (
                SELECT h.id, h.name, p.data->>'os' AS os, p.data->>'version' AS version,
                       jsonb_array_length(p.data->'packages') AS packages,
                       extract(epoch FROM s.scanned_at)::int8 AS scanned, s.problem,
                       c.exploited, c.critical, c.high, c.other, c.waiting,
                       x.data->'checks' AS checks, x.data->'fail2ban' AS fail2ban,
                       x.data IS NOT NULL AS security, i.images
                FROM hosts h
                LEFT JOIN host_scans s ON s.host_id = h.id
                LEFT JOIN host_state p ON p.host_id = h.id AND p.kind = 'packages'
                LEFT JOIN host_state x ON x.host_id = h.id AND x.kind = 'security'
                LEFT JOIN LATERAL (
                    SELECT count(*) FILTER (WHERE exploited) AS exploited,
                           count(*) FILTER (WHERE fixed IS NOT NULL AND severity = 4) AS critical,
                           count(*) FILTER (WHERE fixed IS NOT NULL AND severity = 3) AS high,
                           count(*) FILTER (WHERE fixed IS NOT NULL AND severity < 3) AS other,
                           count(*) FILTER (WHERE fixed IS NULL) AS waiting
                    FROM findings f WHERE f.host_id = h.id) c ON true
                LEFT JOIN LATERAL (
                    SELECT json_agg(json_build_object('image', e->>'image', 'os', e->>'os', 'version', e->>'version',
                               'packages', jsonb_array_length(e->'packages'), 'problem', e->>'problem')) AS images
                    FROM host_state st, jsonb_array_elements(st.data) e
                    WHERE st.host_id = h.id AND st.kind = 'images') i ON true
                WHERE {VISIBLE}) t))"
    );
    let query = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .bind(user.admin())
        .bind(user.id);
    fetch_json(db, query).await
}

pub(super) async fn set_source(db: &PgPool, actor: &User, source: &str) -> Result {
    if !["download", "api", "off"].contains(&source) {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    // What one source left does not fit the other.
    sqlx::query(
        "WITH changed AS (
            UPDATE vuln_settings SET source = $1, requested_at = now() WHERE source <> $1 RETURNING 1)
         UPDATE vuln_feeds SET etag = NULL WHERE EXISTS (SELECT 1 FROM changed)",
    )
    .bind(source)
    .execute(db)
    .await
    .map_err(db_error)?;
    audit(db, &actor.name, "set_vulnerability_source", source).await?;
    Ok(json!({}))
}

/// Asks for new data now instead of once a day.
pub(super) async fn refresh(db: &PgPool, actor: &User) -> Result {
    sqlx::query("UPDATE vuln_settings SET requested_at = now()")
        .execute(db)
        .await
        .map_err(db_error)?;
    audit(db, &actor.name, "refresh_vulnerabilities", "").await?;
    Ok(json!({}))
}
