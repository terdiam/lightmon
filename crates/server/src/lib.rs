pub mod alerts;
pub mod anomalies;
mod assets;
pub mod backup;
mod install;
mod notify;
mod oidc;
mod vault;
pub mod vulns;
mod web;

use std::{sync::Arc, time::SystemTime};

use anyhow::Context;
use axum::{
    Router,
    body::Bytes,
    extract::{DefaultBodyLimit, State},
    http::{HeaderName, HeaderValue, StatusCode, header},
    middleware::map_response,
    response::Response,
    routing::{get, post},
};
use lightmon_protocol::{
    Ack, ENROLL_PATH, EnrollRequest, INGEST_PATH, IngestRequest, Keypair, LogLine, ResponseKey,
    Sample, WEB_PATH,
    check::{Kind, Target},
    open_request,
    state::State as HostState,
};
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use webauthn_rs::{Webauthn, WebauthnBuilder, prelude::Url};

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

const MAX_SKEW_US: i64 = 5 * 60 * 1_000_000;
const MAX_SAMPLES: usize = 5_000;
const MAX_LINES: usize = 10_000;
const MAX_SECTION: usize = 1024 * 1024;
const MAX_SERIES_PER_HOST: i64 = 5_000;
const MAX_SAMPLE_AGE_MS: i64 = 7 * 24 * 3_600 * 1_000;

#[derive(Clone)]
struct App {
    db: PgPool,
    key: Arc<Keypair>,
    secure_cookie: bool,
    vault: vault::Vault,
    webauthn: Option<Arc<Webauthn>>,
    oidc: Option<Arc<oidc::Oidc>>,
    public_url: Option<Arc<Url>>,
    backups: Option<backup::Backups>,
}

pub use oidc::OidcConfig;
pub use web::upsert_admin;

/// What a server can do besides the basics.
#[derive(Default)]
pub struct Config {
    /// Where browsers reach the server, such as `https://monitor.example.com`.
    /// Passkeys and single sign-on are off without it.
    pub public_url: Option<Url>,
    pub oidc: Option<OidcConfig>,
    /// Backups are off without it.
    pub backups: Option<backup::Place>,
}

async fn security_headers(mut response: Response) -> Response {
    let headers = response.headers_mut();
    for (name, value) in [
        // The script and style policy is in the page itself (SvelteKit hashes).
        (header::CONTENT_SECURITY_POLICY, "frame-ancestors 'none'"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (
            HeaderName::from_static("cross-origin-opener-policy"),
            "same-origin",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

/// `secure_cookie` is false only for testing over plain http.
pub fn router(db: PgPool, key: Keypair, secure_cookie: bool) -> Router {
    build(db, key, secure_cookie, None, None, None, None)
}

/// `router` with passkeys and, if configured, single sign-on.
pub fn router_with(
    db: PgPool,
    key: Keypair,
    secure_cookie: bool,
    auth: Config,
) -> anyhow::Result<Router> {
    let webauthn = match &auth.public_url {
        Some(url) => {
            let host = url.host_str().context("the public URL has no host")?;
            let builder = WebauthnBuilder::new(host, url)?.rp_name("lightmon");
            Some(Arc::new(builder.build()?))
        }
        None => None,
    };
    let oidc = match auth.oidc {
        Some(config) => {
            let url = auth.public_url.as_ref();
            let url = url.context("single sign-on needs the public URL")?;
            Some(Arc::new(oidc::Oidc::new(config, url)?))
        }
        None => None,
    };
    let backups = auth
        .backups
        .map(|place| backup::Backups::new(db.clone(), &key, place));
    let public_url = auth.public_url.map(Arc::new);
    Ok(build(
        db,
        key,
        secure_cookie,
        webauthn,
        oidc,
        public_url,
        backups,
    ))
}

fn build(
    db: PgPool,
    key: Keypair,
    secure_cookie: bool,
    webauthn: Option<Arc<Webauthn>>,
    oidc: Option<Arc<oidc::Oidc>>,
    public_url: Option<Arc<Url>>,
    backups: Option<backup::Backups>,
) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route(ENROLL_PATH, post(enroll))
        .route(INGEST_PATH, post(ingest))
        .route(WEB_PATH, post(web::handle))
        .route("/install.sh", get(install::script))
        .route("/install/{arch}", get(install::agent))
        .route("/api/web/key", get(web_key))
        .route("/api/auth/methods", get(auth_methods))
        .route("/api/auth/oidc/start", get(oidc::start))
        .route("/api/auth/oidc/callback", get(oidc::callback))
        .fallback(assets::serve)
        .layer(DefaultBodyLimit::max(1024 * 1024))
        .layer(map_response(security_headers))
        .with_state(App {
            db,
            vault: vault::Vault::new(&key.secret_bytes()),
            key: Arc::new(key),
            secure_cookie,
            webauthn,
            oidc,
            public_url,
            backups,
        })
}

/// What the sign-in page should offer.
async fn auth_methods(State(app): State<App>) -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({
        "passkeys": app.webauthn.is_some(),
        "sso": app.oidc.as_ref().map(|o| o.name()),
    }))
}

/// The browser needs the key to seal to, and our clock to stamp requests with.
async fn web_key(State(app): State<App>) -> axum::Json<serde_json::Value> {
    axum::Json(serde_json::json!({
        "key": hex::encode(app.key.public()),
        "now_us": unix_us(),
    }))
}

pub fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Creates an enrollment token for the command line: for one host within an hour, or
/// for the nodes of a cluster until an admin revokes it.
pub async fn create_token(db: &PgPool, cluster: bool) -> sqlx::Result<String> {
    let token = match cluster {
        true => NewToken {
            cluster: Some("kubernetes"),
            reusable: true,
            ..Default::default()
        },
        false => NewToken {
            valid_s: Some(3_600),
            ..Default::default()
        },
    };
    insert_token(db, &token, "cli").await
}

/// For one host within an hour, into this group. The group is made if it is not there.
pub async fn create_group_token(db: &PgPool, group: &str) -> anyhow::Result<String> {
    let group = web::valid_name(group).map_err(|_| anyhow::anyhow!("not a group name"))?;
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO host_groups (name, icon) VALUES ($1, 'home')
         ON CONFLICT (name) DO UPDATE SET name = excluded.name RETURNING id",
    )
    .bind(group)
    .fetch_one(db)
    .await?;
    let token = NewToken {
        group_id: Some(id),
        valid_s: Some(3_600),
        ..Default::default()
    };
    Ok(insert_token(db, &token, "cli").await?)
}

#[derive(Default)]
struct NewToken<'a> {
    /// Set for a token of a cluster.
    cluster: Option<&'a str>,
    /// Where the hosts go that enroll with it.
    group_id: Option<i64>,
    reusable: bool,
    /// `None` never expires.
    valid_s: Option<i64>,
}

/// Returns the token; only its hash is stored.
async fn insert_token(db: &PgPool, new: &NewToken<'_>, by: &str) -> sqlx::Result<String> {
    let token = hex::encode(rand::random::<[u8; 32]>());
    sqlx::query(
        "INSERT INTO enroll_tokens
             (token_hash, prefix, kind, cluster, group_id, reusable, created_by, expires_at)
         VALUES ($1, $2, CASE WHEN $3::text IS NULL THEN 'host' ELSE 'cluster' END, $3, $4, $5, $6,
                 coalesce(now() + $7 * interval '1 second', 'infinity'))",
    )
    .bind(token_hash(&token))
    .bind(&token[..6])
    .bind(new.cluster)
    .bind(new.group_id)
    .bind(new.reusable)
    .bind(by)
    .bind(new.valid_s)
    .execute(db)
    .await?;
    Ok(token)
}

type Reply = Result<Vec<u8>, StatusCode>;

fn unix_us() -> i64 {
    SystemTime::UNIX_EPOCH
        .elapsed()
        .map_or(0, |d| d.as_micros() as i64)
}

fn internal(e: sqlx::Error) -> StatusCode {
    tracing::error!("database: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

fn open<T: DeserializeOwned>(
    app: &App,
    path: &str,
    body: &[u8],
    sent_at: fn(&T) -> i64,
) -> Result<([u8; 32], T, ResponseKey), StatusCode> {
    let (sender, value, reply) = open_request::<T>(&app.key, path, body).map_err(|e| {
        tracing::warn!("rejected request on {path}: {e}");
        StatusCode::BAD_REQUEST
    })?;
    if (unix_us() - sent_at(&value)).abs() > MAX_SKEW_US {
        tracing::warn!("rejected request on {path}: stale, check NTP on the agent");
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok((sender, value, reply))
}

fn seal(reply: ResponseKey, ack: &Ack) -> Reply {
    reply
        .seal(ack)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn enroll(State(app): State<App>, body: Bytes) -> Reply {
    let (public_key, request, reply) =
        open::<EnrollRequest>(&app, ENROLL_PATH, &body, |r| r.sent_at_us)?;
    let mut tx = app.db.begin().await.map_err(internal)?;
    let token: Option<(Option<i64>, Option<String>)> = sqlx::query_as(
        "UPDATE enroll_tokens SET used_at = now(), uses = uses + 1
         WHERE token_hash = $1 AND (reusable OR used_at IS NULL)
             AND expires_at > now() AND revoked_at IS NULL
         RETURNING group_id, cluster",
    )
    .bind(token_hash(&request.token))
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?;
    let (group_id, cluster) = token.ok_or(StatusCode::UNAUTHORIZED)?;
    // The cluster's own agent; its nodes report their Linux and keep their names.
    let name = match cluster {
        Some(cluster) if request.os == "Kubernetes" => cluster,
        _ => truncate(&request.hostname),
    };
    sqlx::query(
        "INSERT INTO hosts (public_key, name, os, kernel, group_id) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (public_key) DO NOTHING",
    )
    .bind(public_key.as_slice())
    .bind(&name)
    .bind(truncate(&request.os))
    .bind(truncate(&request.kernel))
    .bind(group_id)
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
    tx.commit().await.map_err(internal)?;
    tracing::info!(host = %name, "agent enrolled");
    seal(reply, &Ack::default())
}

fn truncate(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(256).collect()
}

fn valid_line(line: &LogLine, now_ms: i64) -> bool {
    line.level <= 7
        && !line.source.is_empty()
        && line.source.len() <= 256
        && line.message.len() <= 8 * 1024
        && !line.source.contains('\0')
        && !line.message.contains('\0')
        && line.t_ms <= now_ms + MAX_SKEW_US / 1_000
}

fn valid(sample: &Sample, now_ms: i64) -> bool {
    // Postgres text and jsonb cannot hold NUL.
    let text = |s: &str, max| s.len() <= max && !s.contains('\0');
    sample.value.is_finite()
        && !sample.name.is_empty()
        && text(&sample.name, 128)
        && sample.labels.len() <= 8
        && sample
            .labels
            .iter()
            .all(|(k, v)| text(k, 64) && text(v, 256))
        && sample.t_ms >= now_ms - MAX_SAMPLE_AGE_MS
        && sample.t_ms <= now_ms + MAX_SKEW_US / 1_000
}

/// The sections to store as `(kind, json)`. The types were checked by decoding;
/// this bounds the size and refuses NUL, which jsonb cannot hold.
fn sections(state: &HostState) -> Option<(Vec<String>, Vec<String>)> {
    let serde_json::Value::Object(sections) = serde_json::to_value(state).ok()? else {
        return None;
    };
    let (kinds, data): (Vec<_>, Vec<_>) = sections
        .into_iter()
        .map(|(kind, value)| (kind, value.to_string()))
        .unzip();
    let fine = |d: &String| d.len() <= MAX_SECTION && !d.contains("\\u0000");
    data.iter().all(fine).then_some((kinds, data))
}

/// 422 tells the agent the batch can never be accepted, so it drops it.
async fn ingest(State(app): State<App>, body: Bytes) -> Reply {
    let (public_key, request, reply) =
        open::<IngestRequest>(&app, INGEST_PATH, &body, |r| r.sent_at_us)?;

    let mut tx = app.db.begin().await.map_err(internal)?;
    let host: Option<(i64,)> = sqlx::query_as(
        "UPDATE hosts SET last_seq = $2, last_seen = now()
         WHERE public_key = $1 AND last_seq < $2 RETURNING id",
    )
    .bind(public_key.as_slice())
    .bind(request.sent_at_us)
    .fetch_optional(&mut *tx)
    .await
    .map_err(internal)?;
    // Unknown agent or replay.
    let Some((host_id,)) = host else {
        return Err(StatusCode::UNAUTHORIZED);
    };

    let now_ms = unix_us() / 1_000;
    if request.samples.len() > MAX_SAMPLES || !request.samples.iter().all(|s| valid(s, now_ms)) {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    if request.logs.len() > MAX_LINES || !request.logs.iter().all(|l| valid_line(l, now_ms)) {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let (kinds, data) = sections(&request.state).ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    if !kinds.is_empty() {
        sqlx::query(
            "INSERT INTO host_state (host_id, kind, data)
             SELECT $1, kind, data::jsonb FROM UNNEST($2::text[], $3::text[]) AS u(kind, data)
             ON CONFLICT (host_id, kind) DO UPDATE SET data = excluded.data, updated_at = now()",
        )
        .bind(host_id)
        .bind(&kinds)
        .bind(&data)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    }

    let times: Vec<i64> = request.samples.iter().map(|s| s.t_ms).collect();
    let names: Vec<&str> = request.samples.iter().map(|s| s.name.as_str()).collect();
    let labels: Vec<String> = request
        .samples
        .iter()
        .map(|s| serde_json::to_string(&s.labels).expect("string map"))
        .collect();
    let values: Vec<f64> = request.samples.iter().map(|s| s.value).collect();

    sqlx::query(
        "INSERT INTO series (host_id, name, labels)
         SELECT $1, name, labels::jsonb FROM UNNEST($2::text[], $3::text[]) AS u(name, labels)
         ON CONFLICT DO NOTHING",
    )
    .bind(host_id)
    .bind(&names)
    .bind(&labels)
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
    let (series,): (i64,) = sqlx::query_as("SELECT count(*) FROM series WHERE host_id = $1")
        .bind(host_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(internal)?;
    if series > MAX_SERIES_PER_HOST {
        tracing::warn!(host_id, "series limit reached");
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    sqlx::query(
        "INSERT INTO samples (time, series_id, value)
         SELECT to_timestamp(u.t / 1000.0), s.id, u.value
         FROM UNNEST($2::int8[], $3::text[], $4::text[], $5::float8[]) AS u(t, name, labels, value)
         JOIN series s ON s.host_id = $1 AND s.name = u.name AND s.labels = u.labels::jsonb
         ON CONFLICT DO NOTHING",
    )
    .bind(host_id)
    .bind(&times)
    .bind(&names)
    .bind(&labels)
    .bind(&values)
    .execute(&mut *tx)
    .await
    .map_err(internal)?;
    if !request.logs.is_empty() {
        // shortcut: a batch whose answer got lost comes again and doubles its lines;
        // give batches an id if that turns out to matter.
        sqlx::query(
            "INSERT INTO logs (time, host_id, level, source, message)
             SELECT to_timestamp(greatest(t, $6) / 1000.0), $1, level, source, message
             FROM UNNEST($2::int8[], $3::int2[], $4::text[], $5::text[]) AS u(t, level, source, message)",
        )
        .bind(host_id)
        .bind(request.logs.iter().map(|l| l.t_ms).collect::<Vec<_>>())
        .bind(request.logs.iter().map(|l| i16::from(l.level)).collect::<Vec<_>>())
        .bind(request.logs.iter().map(|l| l.source.as_str()).collect::<Vec<_>>())
        .bind(request.logs.iter().map(|l| l.message.as_str()).collect::<Vec<_>>())
        // A line may be older than its batch, but not land in a chunk long compressed.
        .bind(now_ms - MAX_SAMPLE_AGE_MS)
        .execute(&mut *tx)
        .await
        .map_err(internal)?;
    }
    tx.commit().await.map_err(internal)?;
    let checks = Some(targets(&app.db, host_id).await.map_err(internal)?);
    seal(reply, &Ack { checks })
}

/// What an admin wants this host to check.
async fn targets(db: &PgPool, host_id: i64) -> sqlx::Result<Vec<Target>> {
    let list: Vec<(i64, String, sqlx::types::Json<Kind>, String)> = sqlx::query_as(
        "SELECT c.id, c.name, to_jsonb(c.kind), c.address FROM checks c JOIN hosts h ON h.id = $1
         WHERE (c.host_id IS NULL OR c.host_id = h.id)
           AND (c.group_id IS NULL OR c.group_id = h.group_id)
         ORDER BY c.id",
    )
    .bind(host_id)
    .fetch_all(db)
    .await?;
    let target = |(id, name, kind, address): (_, _, sqlx::types::Json<Kind>, _)| Target {
        id,
        name,
        kind: kind.0,
        address,
    };
    Ok(list.into_iter().map(target).collect())
}
