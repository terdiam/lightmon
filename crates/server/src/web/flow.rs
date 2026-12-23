//! Short-lived server-side state of a two-step exchange. Kept in the database so
//! any replica can finish what another started.

use axum::http::StatusCode;
use serde::{Serialize, de::DeserializeOwned};
use sqlx::{PgPool, types::Json};

use super::{Result, db_error};
use crate::token_hash;

const MINUTES: i32 = 10;
const MAX_ATTEMPTS: i32 = 5;

/// Returns the ticket the caller must present to continue.
pub(crate) async fn start<T: Serialize + Sync>(
    db: &PgPool,
    kind: &str,
    user_id: Option<i64>,
    state: &T,
) -> Result<String> {
    let ticket = hex::encode(rand::random::<[u8; 32]>());
    sqlx::query("DELETE FROM auth_flows WHERE expires_at < now()")
        .execute(db)
        .await
        .map_err(db_error)?;
    sqlx::query(
        "INSERT INTO auth_flows (id_hash, kind, user_id, state, expires_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(mins => $5))",
    )
    .bind(token_hash(&ticket))
    .bind(kind)
    .bind(user_id)
    .bind(Json(state))
    .bind(MINUTES)
    .execute(db)
    .await
    .map_err(db_error)?;
    Ok(ticket)
}

/// Single use: the flow is gone once read.
pub(crate) async fn take<T: DeserializeOwned + Send + Unpin + 'static>(
    db: &PgPool,
    kind: &str,
    ticket: &str,
) -> Result<(Option<i64>, T)> {
    let row: Option<(Option<i64>, Json<T>)> = sqlx::query_as(
        "DELETE FROM auth_flows WHERE id_hash = $1 AND kind = $2 AND expires_at > now()
         RETURNING user_id, state",
    )
    .bind(token_hash(ticket))
    .bind(kind)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    row.map(|(user, state)| (user, state.0))
        .ok_or(StatusCode::UNAUTHORIZED)
}

/// Counts a try at a flow that stays open for retries, such as typing a code.
pub(crate) async fn attempt<T: DeserializeOwned + Send + Unpin + 'static>(
    db: &PgPool,
    kind: &str,
    ticket: &str,
) -> Result<(Option<i64>, T)> {
    let row: Option<(Option<i64>, Json<T>)> = sqlx::query_as(
        "UPDATE auth_flows SET attempts = attempts + 1
         WHERE id_hash = $1 AND kind = $2 AND expires_at > now() AND attempts < $3
         RETURNING user_id, state",
    )
    .bind(token_hash(ticket))
    .bind(kind)
    .bind(MAX_ATTEMPTS)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    row.map(|(user, state)| (user, state.0))
        .ok_or(StatusCode::UNAUTHORIZED)
}

pub(crate) async fn finish(db: &PgPool, ticket: &str) -> Result<()> {
    sqlx::query("DELETE FROM auth_flows WHERE id_hash = $1")
        .bind(token_hash(ticket))
        .execute(db)
        .await
        .map_err(db_error)?;
    Ok(())
}
