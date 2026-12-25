//! Addresses that agents check, and what they found. Admins choose them; everybody sees
//! the results of the hosts they see.

use axum::http::StatusCode;
use lightmon_protocol::check::{Kind, MAX_CHECKS};
use serde::Deserialize;
use serde_json::json;
use sqlx::PgPool;

use super::{Result, User, audit, db_error, fetch_json, valid_name};

#[derive(Deserialize)]
pub(super) struct Check {
    /// `None` adds one.
    id: Option<i64>,
    name: String,
    kind: Kind,
    address: String,
    /// Neither: every host.
    host_id: Option<i64>,
    group_id: Option<i64>,
}

pub(super) async fn list(db: &PgPool, user: &User) -> Result {
    let query = sqlx::query_scalar(
        "SELECT coalesce(json_agg(json_build_object(
             'id', c.id, 'name', c.name, 'kind', c.kind, 'address', c.address,
             'host_id', c.host_id, 'group_id', c.group_id, 'results', coalesce(r.list, '[]')
         ) ORDER BY c.name), '[]')
         FROM checks c
         LEFT JOIN LATERAL (
             SELECT json_agg(json_build_object(
                 'host_id', h.id, 'host', h.name,
                 'online', coalesce(h.last_seen > now() - interval '1 minute', false),
                 'status', e->>'status', 'detail', e->>'detail', 'ms', e->'ms',
                 'loss_percent', e->'loss_percent', 'certificate_days', e->'certificate_days'
             ) ORDER BY h.name, h.id) AS list
             FROM hosts h
             LEFT JOIN host_state s ON s.host_id = h.id AND s.kind = 'checks'
             LEFT JOIN LATERAL (
                 -- The same check: an answer for the address it had before does not count.
                 SELECT e FROM jsonb_array_elements(s.data) e
                 WHERE e->'id' = to_jsonb(c.id) AND e->>'kind' = c.kind AND e->>'address' = c.address
                 LIMIT 1
             ) found ON true
             WHERE (c.host_id IS NULL OR c.host_id = h.id)
               AND (c.group_id IS NULL OR c.group_id = h.group_id)
               -- The agent of a cluster checks nothing; its nodes do.
               AND h.os <> 'Kubernetes'
               AND ($1 OR h.group_id IN (SELECT group_id FROM user_groups WHERE user_id = $2))
         ) r ON true
         WHERE $1 OR r.list IS NOT NULL",
    )
    .bind(user.admin())
    .bind(user.id);
    fetch_json(db, query).await
}

pub(super) async fn save(db: &PgPool, actor: &User, check: Check) -> Result {
    const REFUSED: StatusCode = StatusCode::UNPROCESSABLE_ENTITY;
    let name = valid_name(&check.name)?;
    let address = check.address.trim();
    let one_place = check.host_id.is_none() || check.group_id.is_none();
    if !check.kind.accepts(address) || !one_place {
        return Err(REFUSED);
    }
    let kind = match check.kind {
        Kind::Http => "http",
        Kind::Tcp => "tcp",
        Kind::Ping => "ping",
    };
    let saved: Option<(i64,)> = sqlx::query_as(match check.id {
        Some(_) => {
            "UPDATE checks SET name = $2, kind = $3, address = $4, host_id = $5, group_id = $6
             WHERE id = $1 AND $7::int8 > 0 RETURNING id"
        }
        None => {
            "INSERT INTO checks (name, kind, address, host_id, group_id)
             SELECT $2, $3, $4, $5, $6
             WHERE $1::int8 IS NULL AND (SELECT count(*) FROM checks) < $7 RETURNING id"
        }
    })
    .bind(check.id)
    .bind(name)
    .bind(kind)
    .bind(address)
    .bind(check.host_id)
    .bind(check.group_id)
    .bind(MAX_CHECKS as i64)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    let missing = check.id.map_or(REFUSED, |_| StatusCode::NOT_FOUND);
    let (id,) = saved.ok_or(missing)?;
    let detail = format!(
        "{name}: {kind} {address}, host {:?}, group {:?}",
        check.host_id, check.group_id
    );
    audit(db, &actor.name, "save_check", &detail).await?;
    Ok(json!({ "id": id }))
}

pub(super) async fn delete(db: &PgPool, actor: &User, id: i64) -> Result {
    let gone: Option<(String,)> = sqlx::query_as("DELETE FROM checks WHERE id = $1 RETURNING name")
        .bind(id)
        .fetch_optional(db)
        .await
        .map_err(db_error)?;
    let (name,) = gone.ok_or(StatusCode::NOT_FOUND)?;
    audit(db, &actor.name, "delete_check", &name).await?;
    Ok(json!({}))
}
