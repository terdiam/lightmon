//! Scheduled database backups: `pg_dump`, encrypted with age, kept here and/or in
//! S3-compatible storage. The server only knows the public key, so neither a
//! stolen backup nor a stolen server can be used to read one.

use std::{
    collections::HashSet,
    fs,
    io::{self, Read, Write},
    iter,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    str::FromStr,
    sync::Arc,
    thread,
    time::Duration,
};

use age::pq::{Identity, Recipient};
use anyhow::{Context, Result, bail, ensure};
use lightmon_protocol::Keypair;
use object_store::{
    ObjectStore, ObjectStoreExt, aws::AmazonS3Builder, buffered::BufWriter, path::Path as Key,
};
use serde::{Deserialize, Serialize};
use sqlx::{Connection, PgPool, types::Json};
use tokio::{io::AsyncWriteExt, time};
use url::Url;

use crate::{MIGRATOR, alerts, notify::utc, vault::Vault};

/// Any number, the same on every server.
const LOCK: i64 = 0x6c69_6768_7402;
/// Of the S3 secret in the vault; no user or channel has it.
const VAULT_OWNER: i64 = i64::MIN;
const ALERT: &str = "backup";
/// Short-lived sign-in data. Old sessions must not come back to life.
const LEFT_OUT: [&str; 4] = ["sessions", "web_seen", "auth_flows", "enroll_tokens"];

/// Where the database and the local backups are.
#[derive(Clone)]
pub struct Place {
    pub database_url: String,
    pub dir: PathBuf,
}

#[derive(Clone)]
pub struct Backups {
    db: PgPool,
    vault: Vault,
    place: Arc<Place>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct S3 {
    /// `https://s3.eu-central-1.amazonaws.com`, or a MinIO, R2, Wasabi ... address.
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    #[serde(default)]
    pub prefix: String,
    pub access_key: String,
}

impl S3 {
    pub fn valid(&self) -> bool {
        let word = |s: &str, extra: &[u8]| {
            s.len() <= 200
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
        };
        let url = Url::parse(&self.endpoint);
        url.is_ok_and(|u| matches!(u.scheme(), "https" | "http") && u.has_host())
            && word(&self.region, b"-")
            && (3..=63).contains(&self.bucket.len())
            && word(&self.bucket, b"-._")
            && word(&self.prefix, b"-._/")
            && !self.prefix.contains("..")
            && !self.access_key.is_empty()
            && word(&self.access_key, b"-._/+=")
    }

    fn open(&self, secret: String) -> object_store::Result<Arc<dyn ObjectStore>> {
        let store = AmazonS3Builder::new()
            .with_endpoint(self.endpoint.trim_end_matches('/'))
            .with_allow_http(self.endpoint.starts_with("http://"))
            .with_region(&self.region)
            .with_bucket_name(&self.bucket)
            .with_access_key_id(&self.access_key)
            .with_secret_access_key(secret)
            .build()?;
        Ok(Arc::new(store))
    }

    fn key(&self, file: &str) -> Key {
        Key::from(format!("{}/{file}", self.prefix.trim_matches('/')))
    }
}

#[derive(sqlx::FromRow)]
struct Settings {
    recipient: Option<String>,
    local: bool,
    keep_days: i32,
    keep_weeks: i32,
    s3: Option<Json<S3>>,
    s3_secret: Option<Vec<u8>>,
}

struct Made {
    file: String,
    bytes: i64,
    local: bool,
    remote: bool,
}

/// A new key pair: `(public, private)`.
pub fn new_key() -> (String, String) {
    use age::secrecy::ExposeSecret;
    let key = Identity::generate();
    (
        key.to_public().to_string(),
        key.to_string().expose_secret().to_string(),
    )
}

impl Backups {
    pub fn new(db: PgPool, key: &Keypair, place: Place) -> Self {
        Self {
            db,
            vault: Vault::new(&key.secret_bytes()),
            place: Arc::new(place),
        }
    }

    pub fn seal(&self, secret: &str) -> Vec<u8> {
        self.vault.seal(VAULT_OWNER, secret.as_bytes())
    }

    /// Makes a backup whenever one is due. Runs until the process ends.
    pub async fn run(self) {
        let mut timer = time::interval(Duration::from_secs(60));
        loop {
            timer.tick().await;
            match self.due().await {
                Ok(true) => self.make(true).await,
                Ok(false) => {}
                Err(e) => tracing::error!("checking the backup schedule: {e}"),
            }
        }
    }

    /// Nothing since the last scheduled time. After a failure: again an hour later,
    /// three times in all.
    async fn due(&self) -> sqlx::Result<bool> {
        let (due,): (bool,) = sqlx::query_as(
            "SELECT coalesce((SELECT s.enabled AND s.recipient IS NOT NULL
                AND NOT EXISTS (SELECT 1 FROM backups b WHERE b.started_at >= t.last AND b.status <> 'failed')
                AND NOT EXISTS (SELECT 1 FROM backups b WHERE b.started_at > now() - interval '1 hour' AND b.scheduled)
                AND (SELECT count(*) FROM backups b WHERE b.started_at >= t.last AND b.scheduled) < 3
             FROM backup_settings s, LATERAL (
                SELECT CASE WHEN today <= now() THEN today ELSE today - interval '1 day' END AS last
                FROM (SELECT ((now() AT TIME ZONE s.zone)::date + s.at) AT TIME ZONE s.zone AS today) d) t), false)",
        )
        .fetch_one(&self.db)
        .await?;
        Ok(due)
    }

    /// One backup from start to end, with its outcome in the table and as an alert.
    pub async fn make(&self, scheduled: bool) {
        if let Err(e) = self.locked(scheduled).await {
            tracing::error!("backup: {e:#}");
        }
    }

    async fn locked(&self, scheduled: bool) -> Result<()> {
        // The lock ends with the connection, whatever happens to this task.
        let mut guard = self.db.acquire().await?.detach();
        let (mine,): (bool,) = sqlx::query_as("SELECT pg_try_advisory_lock($1)")
            .bind(LOCK)
            .fetch_one(&mut guard)
            .await?;
        if !mine {
            return Ok(());
        }
        // We hold the lock, so whoever started these is gone.
        sqlx::query(
            "UPDATE backups SET status = 'failed', finished_at = now(), error = 'interrupted' WHERE status = 'running'",
        )
        .execute(&self.db)
        .await?;
        let (id, started): (i64, i64) = sqlx::query_as(
            "INSERT INTO backups (scheduled) VALUES ($1) RETURNING id, extract(epoch FROM started_at)::int8",
        )
        .bind(scheduled)
        .fetch_one(&self.db)
        .await?;

        match self.write(id, started).await {
            Ok(made) => {
                sqlx::query(
                    "UPDATE backups SET status = 'ok', finished_at = now(), file = $2, bytes = $3, local = $4, remote = $5
                     WHERE id = $1",
                )
                .bind(id)
                .bind(&made.file)
                .bind(made.bytes)
                .bind(made.local)
                .bind(made.remote)
                .execute(&self.db)
                .await?;
                alerts::clear(&self.db, ALERT).await?;
                tracing::info!(file = made.file, bytes = made.bytes, "backup made");
                if let Err(e) = self.prune().await {
                    tracing::warn!("removing old backups: {e:#}");
                }
            }
            Err(e) => {
                let error: String = format!("{e:#}").chars().take(300).collect();
                tracing::error!("backup failed: {error}");
                sqlx::query(
                    "UPDATE backups SET status = 'failed', finished_at = now(), error = $2 WHERE id = $1",
                )
                .bind(id)
                .bind(&error)
                .execute(&self.db)
                .await?;
                alerts::raise(&self.db, ALERT, ALERT, "crit", "Backup failed", &error).await?;
            }
        }
        guard.close().await?;
        Ok(())
    }

    async fn settings(&self) -> Result<Settings> {
        let sql =
            "SELECT recipient, local, keep_days, keep_weeks, s3, s3_secret FROM backup_settings";
        Ok(sqlx::query_as(sql).fetch_one(&self.db).await?)
    }

    fn store(&self, settings: &Settings) -> Result<Option<(S3, Arc<dyn ObjectStore>)>> {
        let Some(Json(s3)) = settings.s3.clone() else {
            return Ok(None);
        };
        let secret = settings.s3_secret.as_deref();
        let secret = secret.and_then(|s| self.vault.open(VAULT_OWNER, s));
        let secret = secret.context("the S3 secret cannot be decrypted; enter it again")?;
        let store = s3.open(String::from_utf8(secret)?)?;
        Ok(Some((s3, store)))
    }

    async fn write(&self, id: i64, started: i64) -> Result<Made> {
        let settings = self.settings().await?;
        let recipient = settings.recipient.as_deref().context("no backup key yet")?;
        let recipient = Recipient::from_str(recipient).map_err(anyhow::Error::msg)?;
        let store = self.store(&settings)?;
        ensure!(
            settings.local || store.is_some(),
            "no place to store backups"
        );

        let (extension,): (String,) =
            sqlx::query_as("SELECT extversion FROM pg_extension WHERE extname = 'timescaledb'")
                .fetch_one(&self.db)
                .await?;
        // A restore needs the same TimescaleDB version, so the name says it.
        let time = utc(started)
            .replace(" UTC", "")
            .replace(' ', "-")
            .replace(':', "");
        let file = format!("lightmon-{time}-{id}-ts{extension}.dump.age");
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.place.dir)
            .with_context(|| format!("cannot create {}", self.place.dir.display()))?;
        let path = self.place.dir.join(&file);
        let partial = self.place.dir.join(format!("{file}.partial"));

        let (url, target) = (self.place.database_url.clone(), partial.clone());
        let dumped = tokio::task::spawn_blocking(move || dump(&url, &recipient, &target)).await?;
        let kept = async {
            let bytes = dumped? as i64;
            if let Some((s3, store)) = &store {
                upload(store.clone(), s3.key(&file), &partial)
                    .await
                    .context("S3")?;
            }
            if settings.local {
                fs::rename(&partial, &path)?;
            }
            Ok(Made {
                file,
                bytes,
                local: settings.local,
                remote: store.is_some(),
            })
        }
        .await;
        // Gone already if it was renamed.
        let _ = fs::remove_file(&partial);
        kept
    }

    /// Only touches files this server listed itself.
    async fn prune(&self) -> Result<()> {
        let settings = self.settings().await?;
        let all: Vec<(i64, i64)> = sqlx::query_as(
            "SELECT id, extract(epoch FROM started_at)::int8 FROM backups WHERE status = 'ok' ORDER BY started_at DESC",
        )
        .fetch_all(&self.db)
        .await?;
        let keep = kept(
            &all,
            settings.keep_days as usize,
            settings.keep_weeks as usize,
        );
        let store = self.store(&settings)?;
        for (id, _) in all.iter().filter(|(id, _)| !keep.contains(id)) {
            let (file, local, remote): (String, bool, bool) =
                sqlx::query_as("SELECT file, local, remote FROM backups WHERE id = $1")
                    .bind(id)
                    .fetch_one(&self.db)
                    .await?;
            if remote {
                let Some((s3, store)) = &store else {
                    // The storage was removed from the settings: leave the file alone.
                    continue;
                };
                match store.delete(&s3.key(&file)).await {
                    Ok(()) | Err(object_store::Error::NotFound { .. }) => {}
                    Err(e) => return Err(e.into()),
                }
            }
            if local {
                match fs::remove_file(self.place.dir.join(&file)) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
                    _ => {}
                }
            }
            sqlx::query("DELETE FROM backups WHERE id = $1")
                .bind(id)
                .execute(&self.db)
                .await?;
        }
        sqlx::query("DELETE FROM backups WHERE status = 'failed' AND started_at < now() - interval '90 days'")
            .execute(&self.db)
            .await?;
        Ok(())
    }
}

/// The newest of each of the last `days` days and `weeks` weeks that have one.
/// `all` is newest first.
fn kept(all: &[(i64, i64)], days: usize, weeks: usize) -> HashSet<i64> {
    let newest = |count: usize, period: fn(i64) -> i64| {
        let mut seen = HashSet::new();
        let first: Vec<i64> = all
            .iter()
            .filter(|(_, time)| seen.insert(period(*time)))
            .map(|(id, _)| *id)
            .take(count)
            .collect();
        first
    };
    let mut keep = HashSet::from_iter(newest(days, |t| t / 86_400));
    // 1970 began on a Thursday; weeks begin on Monday.
    keep.extend(newest(weeks, |t| (t / 86_400 + 3) / 7));
    keep
}

async fn upload(store: Arc<dyn ObjectStore>, key: Key, file: &Path) -> Result<()> {
    let mut from = tokio::fs::File::open(file).await?;
    // 16 MiB parts: S3 allows 10,000 of them, so up to 160 GB.
    let mut to = BufWriter::with_capacity(store, key, 16 * 1024 * 1024);
    if let Err(e) = tokio::io::copy(&mut from, &mut to).await {
        // Parts already sent would stay, unseen and billed.
        let _ = to.abort().await;
        return Err(e.into());
    }
    to.shutdown().await?;
    Ok(())
}

/// A PostgreSQL program, with the connection in the environment: arguments can be
/// read by every user of the machine.
fn postgres(program: &str, url: &str) -> Result<Command> {
    let url = Url::parse(url).map_err(|_| anyhow::anyhow!("DATABASE_URL is not a URL"))?;
    let plain = |s: &str| {
        percent_encoding::percent_decode_str(s)
            .decode_utf8()
            .map(|s| s.into_owned())
    };
    let mut command = Command::new(program);
    command
        .env(
            "PGHOST",
            url.host_str().context("DATABASE_URL has no host")?,
        )
        .env("PGPORT", url.port().unwrap_or(5432).to_string())
        .env("PGUSER", plain(url.username())?)
        .env("PGDATABASE", plain(url.path().trim_start_matches('/'))?)
        .env("PGCONNECT_TIMEOUT", "10");
    if let Some(password) = url.password() {
        command.env("PGPASSWORD", plain(password)?);
    }
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "sslmode" => command.env("PGSSLMODE", value.as_ref()),
            "sslrootcert" => command.env("PGSSLROOTCERT", value.as_ref()),
            _ => &mut command,
        };
    }
    Ok(command)
}

fn started(program: &str, command: &mut Command) -> Result<std::process::Child> {
    command
        .spawn()
        .with_context(|| format!("cannot run {program}; is the PostgreSQL client installed?"))
}

/// Reads stderr while the program runs, or it would block on a full pipe.
fn complaints(child: &mut std::process::Child) -> thread::JoinHandle<String> {
    let mut stderr = child.stderr.take().expect("piped");
    thread::spawn(move || {
        let mut text = Vec::new();
        let _ = stderr.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    })
}

fn failure(program: &str, stderr: &str) -> anyhow::Error {
    let line = stderr
        .lines()
        .find(|l| l.contains("error") || l.contains("ERROR"));
    let line = line.or(stderr.lines().next()).unwrap_or("no message");
    anyhow::anyhow!("{program}: {line}")
}

/// Returns the size of the encrypted file.
fn dump(url: &str, to: &Recipient, path: &Path) -> Result<u64> {
    let file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .with_context(|| format!("cannot write to {}", path.display()))?;
    let mut command = postgres("pg_dump", url)?;
    command.args(["--format=custom", "--no-owner", "--no-acl"]);
    for table in LEFT_OUT {
        command.arg(format!("--exclude-table-data=public.{table}"));
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = started("pg_dump", &mut command)?;
    let stderr = complaints(&mut child);
    let mut from = child.stdout.take().expect("piped");
    let encrypted = (|| {
        let encryptor = age::Encryptor::with_recipients(iter::once(to as _))?;
        let mut out = encryptor.wrap_output(io::BufWriter::new(&file))?;
        io::copy(&mut from, &mut out)?;
        out.finish()?.flush()?;
        anyhow::Ok(())
    })();
    // If writing failed, pg_dump ends on the closed pipe.
    drop(from);
    let status = child.wait()?;
    let stderr = stderr.join().unwrap_or_default();
    encrypted.context("writing the backup")?;
    if !status.success() {
        return Err(failure("pg_dump", &stderr));
    }
    file.sync_all()?;
    Ok(file.metadata()?.len())
}

/// `lightmon-server restore`: fills an empty database from a backup file.
pub async fn restore(url: &str, file: &Path, identity: &str) -> Result<()> {
    let identity = identity
        .lines()
        .find(|l| l.starts_with("AGE-SECRET-KEY-PQ-"))
        .context("no line with AGE-SECRET-KEY-PQ- in the key")?;
    let identity = Identity::from_str(identity.trim()).map_err(anyhow::Error::msg)?;
    // Before the database is touched: is this our file and the right key?
    let mut magic = [0; 5];
    decrypted(file, &identity)?.read_exact(&mut magic)?;
    ensure!(&magic == b"PGDMP", "not a lightmon backup");

    let mut db = sqlx::PgConnection::connect(url).await?;
    let (used,): (bool,) =
        sqlx::query_as("SELECT EXISTS (SELECT 1 FROM pg_tables WHERE schemaname = 'public')")
            .fetch_one(&mut db)
            .await?;
    if used {
        bail!("the database is not empty; restore into a new one (CREATE DATABASE ...)");
    }
    sqlx::raw_sql("CREATE EXTENSION IF NOT EXISTS timescaledb")
        .execute(&mut db)
        .await?;
    sqlx::raw_sql("SELECT timescaledb_pre_restore()")
        .execute(&mut db)
        .await?;

    let (target, file) = (url.to_string(), file.to_path_buf());
    tokio::task::spawn_blocking(move || load(&target, &file, &identity)).await??;
    sqlx::raw_sql("SELECT timescaledb_post_restore()")
        .execute(&mut db)
        .await?;
    // A backup of an older version is brought up to date.
    MIGRATOR.run(&mut db).await?;
    Ok(())
}

fn decrypted(file: &Path, identity: &Identity) -> Result<impl Read + use<>> {
    let decryptor = age::Decryptor::new(io::BufReader::new(fs::File::open(file)?))?;
    decryptor
        .decrypt(iter::once(identity as _))
        .context("this key does not open this backup")
}

fn load(url: &str, file: &Path, identity: &Identity) -> Result<()> {
    let mut command = postgres("pg_restore", url)?;
    // An empty name means PGDATABASE; without --dbname it would print SQL instead.
    command
        .args(["--no-owner", "--no-acl", "--exit-on-error", "--dbname="])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = started("pg_restore", &mut command)?;
    let stderr = complaints(&mut child);
    let mut to = child.stdin.take().expect("piped");
    let fed = io::copy(&mut decrypted(file, identity)?, &mut to);
    drop(to);
    let status = child.wait()?;
    let stderr = stderr.join().unwrap_or_default();
    if !status.success() {
        return Err(failure("pg_restore", &stderr));
    }
    fed.context("reading the backup")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_days_and_weeks() {
        let day = 86_400;
        // Twice a day for 60 days, newest first; the id is the age in half days.
        // Day 20,810 is a Wednesday, so earlier weeks end 3, 10 and 17 days before it.
        let now = 20_810 * day + 80_000;
        let all: Vec<(i64, i64)> = (0..120).map(|i| (i, now - i * day / 2)).collect();
        let daily = [0, 2, 4, 6, 8, 10, 12];
        let weekly = [0, 6, 20, 34];
        assert_eq!(kept(&all, 7, 4), daily.into_iter().chain(weekly).collect());
        assert_eq!(kept(&all[..1], 7, 4), HashSet::from([0]));
        assert_eq!(kept(&[], 7, 4), HashSet::new());
    }

    #[test]
    fn password_is_not_an_argument() {
        let command = postgres(
            "pg_dump",
            "postgres://me:p%40ss@db:5433/mon?sslmode=require",
        );
        let command = command.unwrap();
        assert_eq!(command.get_args().count(), 0);
        let env = |name: &str| {
            let mut all = command.get_envs();
            let found = all.find(|(k, _)| *k == name).unwrap();
            found.1.unwrap().to_str().unwrap().to_string()
        };
        assert_eq!(env("PGPASSWORD"), "p@ss");
        assert_eq!(
            (env("PGPORT"), env("PGSSLMODE")),
            ("5433".into(), "require".into())
        );
        assert!(postgres("pg_dump", "host=db user=me").is_err());
    }

    #[test]
    fn storage_settings_are_checked() {
        let s3 = |endpoint: &str, bucket: &str, prefix: &str| S3 {
            endpoint: endpoint.into(),
            region: "auto".into(),
            bucket: bucket.into(),
            prefix: prefix.into(),
            access_key: "key".into(),
        };
        assert!(s3("https://s3.example.com", "backups", "lightmon/a").valid());
        for bad in [
            s3("file:///etc", "backups", ""),
            s3("https://s3.example.com", "b/../x", ""),
            s3("https://s3.example.com", "backups", "../other"),
        ] {
            assert!(!bad.valid());
        }
    }
}
