//! Backup settings and the list of backups. All admin-only.

use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::json;
use sqlx::types::Json;

use super::{Result, User, audit, db_error, fetch_json};
use crate::{
    App,
    backup::{self, S3},
};

const REFUSED: StatusCode = StatusCode::UNPROCESSABLE_ENTITY;

#[derive(Deserialize)]
pub(super) struct Settings {
    enabled: bool,
    /// `HH:MM`
    at: String,
    /// `Asia/Jakarta`
    zone: String,
    keep_days: i32,
    keep_weeks: i32,
    local: bool,
    s3: Option<S3>,
    /// `None` keeps the stored one.
    s3_secret: Option<String>,
}

pub(super) async fn status(app: &App) -> Result {
    let query = sqlx::query_scalar(
        "SELECT json_build_object('settings', (SELECT to_json(t) FROM (
             SELECT enabled, to_char(at, 'HH24:MI') AS at, zone, keep_days, keep_weeks, local, s3,
                    s3_secret IS NOT NULL AS has_s3_secret, recipient FROM backup_settings) t),
         'list', (SELECT coalesce(json_agg(t ORDER BY t.id DESC), '[]') FROM (
             SELECT id, extract(epoch FROM started_at)::int8 AS started,
                    extract(epoch FROM finished_at)::int8 AS finished,
                    scheduled, status, file, bytes, local, remote, error
             FROM backups ORDER BY id DESC LIMIT 100) t))",
    );
    fetch_json(&app.db, query).await
}

pub(super) async fn set(app: &App, user: &User, s: Settings) -> Result {
    let backups = app.backups.as_ref().ok_or(StatusCode::NOT_IMPLEMENTED)?;
    let fine = super::alerts::clock(&s.at)
        && (1..=365).contains(&s.keep_days)
        && (0..=520).contains(&s.keep_weeks)
        && s.s3.as_ref().is_none_or(S3::valid)
        && s.s3_secret.as_ref().is_none_or(|k| k.len() <= 500)
        && (s.local || s.s3.is_some());
    if !fine {
        return Err(REFUSED);
    }
    let db = &app.db;
    let mut secret = None;
    if let Some(s3) = &s.s3 {
        secret = match s.s3_secret.filter(|k| !k.is_empty()) {
            Some(typed) => Some(backups.seal(&typed)),
            // The stored secret is only for where it was meant to go.
            None => {
                let (kept,): (Option<Vec<u8>>,) = sqlx::query_as(
                    "SELECT CASE WHEN s3->>'endpoint' = $1 THEN s3_secret END FROM backup_settings",
                )
                .bind(&s3.endpoint)
                .fetch_one(db)
                .await
                .map_err(db_error)?;
                Some(kept.ok_or(REFUSED)?)
            }
        };
    }
    let done = sqlx::query(
        "UPDATE backup_settings SET enabled = $1, at = $2::time, zone = $3, keep_days = $4, keep_weeks = $5,
             local = $6, s3 = $7, s3_secret = $8
         WHERE EXISTS (SELECT 1 FROM pg_timezone_names WHERE name = $3) AND (recipient IS NOT NULL OR NOT $1)",
    )
    .bind(s.enabled)
    .bind(&s.at)
    .bind(&s.zone)
    .bind(s.keep_days)
    .bind(s.keep_weeks)
    .bind(s.local)
    .bind(s.s3.as_ref().map(Json))
    .bind(secret)
    .execute(db)
    .await
    .map_err(db_error)?;
    if done.rows_affected() == 0 {
        return Err(REFUSED);
    }
    audit(
        db,
        &user.name,
        "set_backups",
        if s.enabled { "on" } else { "off" },
    )
    .await?;
    Ok(json!({}))
}

pub(super) async fn new_key(app: &App, user: &User) -> Result {
    let (public, private) = backup::new_key();
    sqlx::query("UPDATE backup_settings SET recipient = $1")
        .bind(&public)
        .execute(&app.db)
        .await
        .map_err(db_error)?;
    audit(&app.db, &user.name, "new_backup_key", &public).await?;
    Ok(json!({ "key": private }))
}

/// Answers at once; the list shows how it goes.
pub(super) async fn start(app: &App, user: &User) -> Result {
    let backups = app.backups.clone().ok_or(StatusCode::NOT_IMPLEMENTED)?;
    audit(&app.db, &user.name, "run_backup", "").await?;
    tokio::spawn(async move { backups.make(false).await });
    Ok(json!({}))
}
