//! Searching the logs of the hosts a user may see.

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;

use super::{
    Result, User, db_error,
    hosts::{Range, require_visible},
};

const PAGE: i64 = 200;

#[derive(Deserialize)]
pub(super) struct Search {
    host_id: Option<i64>,
    /// Exactly this source.
    source: Option<String>,
    /// This important or more: 3 for errors only.
    level: i16,
    /// Anywhere in the message, in any case.
    text: String,
    range: Range,
    /// `next` of the previous answer, for older lines.
    before: Option<(i64, i64)>,
}

/// Matches `$1` admin, `$2` user, `$3` host, `$4` source, `$5` level, `$6` pattern, `$7` span.
macro_rules! matching {
    ($select:literal, $rest:literal) => {
        concat!(
            $select,
            " FROM logs l JOIN hosts h ON h.id = l.host_id
              WHERE l.time > now() - $7::text::interval
                AND l.host_id IN (SELECT id FROM hosts WHERE ($3::int8 IS NULL OR id = $3) AND
                    ($1 OR group_id IN (SELECT group_id FROM user_groups WHERE user_id = $2)))
                AND ($4::text IS NULL OR l.source = $4)
                AND l.level <= $5
                AND ($6::text IS NULL OR l.message ILIKE $6) ",
            $rest
        )
    };
}

pub(super) async fn search(db: &PgPool, user: &User, s: Search) -> Result {
    if let Some(host_id) = s.host_id {
        require_visible(db, user, host_id).await?;
    }
    let text = s.text.trim();
    if text.len() > 200 || s.source.as_ref().is_some_and(|s| s.len() > 200) || text.contains('\0') {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let pattern = (!text.is_empty()).then(|| {
        let plain = text
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        format!("%{plain}%")
    });
    let (span, step) = match s.range {
        Range::Hour => ("1 hour", 60),
        Range::Day => ("1 day", 1_800),
        Range::Week => ("7 days", 10_800),
        Range::Month => ("30 days", 43_200),
        Range::Year => ("365 days", 604_800),
    };

    let mut tx = db.begin().await.map_err(db_error)?;
    // A search over everything must not keep the database busy for minutes.
    sqlx::raw_sql("SET LOCAL statement_timeout = '20s'")
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    let lines = matching!(
        "SELECT coalesce(json_agg(t), '[]') FROM (
            SELECT (extract(epoch FROM l.time) * 1000000)::int8 AS us, l.seq, l.host_id, h.name AS host, l.source, l.level, l.message",
        "AND ($8::int8 IS NULL OR (l.time, l.seq) < (to_timestamp($8 / 1000000.0), $9))
         ORDER BY l.time DESC, l.seq DESC LIMIT $10) t"
    );
    let (before_us, before_seq) = s.before.unzip();
    let lines: Value = sqlx::query_scalar(lines)
        .bind(user.admin())
        .bind(user.id)
        .bind(s.host_id)
        .bind(&s.source)
        .bind(s.level)
        .bind(&pattern)
        .bind(span)
        .bind(before_us)
        .bind(before_seq)
        .bind(PAGE)
        .fetch_one(&mut *tx)
        .await
        .map_err(slow)?;
    let all = lines.as_array().map_or(0, Vec::len);
    let next = (all == PAGE as usize).then(|| {
        let last = &lines[all - 1];
        json!([last["us"], last["seq"]])
    });
    if s.before.is_some() {
        return Ok(json!({ "lines": lines, "next": next }));
    }

    let counts = matching!(
        "SELECT coalesce(json_agg(json_build_array(at, errors, warnings, others) ORDER BY at), '[]') FROM (
            SELECT extract(epoch FROM time_bucket(make_interval(secs => $8), l.time))::int8 AS at,
                   count(*) FILTER (WHERE l.level <= 3) AS errors,
                   count(*) FILTER (WHERE l.level = 4) AS warnings,
                   count(*) FILTER (WHERE l.level > 4) AS others",
        "GROUP BY 1) t"
    );
    let counts: Value = sqlx::query_scalar(counts)
        .bind(user.admin())
        .bind(user.id)
        .bind(s.host_id)
        .bind(&s.source)
        .bind(s.level)
        .bind(&pattern)
        .bind(span)
        .bind(f64::from(step))
        .fetch_one(&mut *tx)
        .await
        .map_err(slow)?;
    Ok(json!({ "lines": lines, "next": next, "counts": counts, "step": step }))
}

/// 57014: stopped by the time limit above.
fn slow(error: sqlx::Error) -> StatusCode {
    let code = error.as_database_error().and_then(|e| e.code());
    if code.as_deref() == Some("57014") {
        return StatusCode::REQUEST_TIMEOUT;
    }
    db_error(error)
}
