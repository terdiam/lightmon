mod collect;
mod http;
mod queue;
mod redact;
mod settings;

use std::{
    env, fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, bail};
use lightmon_protocol::{
    Ack, ENROLL_PATH, EnrollRequest, INGEST_PATH, IngestRequest, Keypair, check::Target,
    seal_request, state::State,
};
use serde::{Deserialize, Serialize};
use sysinfo::System;
use tokio::sync::watch;
use tracing_subscriber::{
    Layer,
    filter::{LevelFilter, Targets},
    layer::SubscriberExt,
    util::SubscriberInitExt,
};

const INTERVAL: Duration = Duration::from_secs(10);
/// Backlog sent per tick, so catching up never stalls collection for long.
const FLUSH_PER_TICK: usize = 30;

#[derive(Serialize, Deserialize)]
struct Config {
    server_url: String,
    server_key: String,
    private_key: String,
}

struct Agent {
    http: reqwest::Client,
    server_url: String,
    server_key: [u8; 32],
    key: Keypair,
    last_seq: i64,
    /// What the server wants checked, for the collectors.
    asked: watch::Sender<Option<Vec<Target>>>,
}

impl Agent {
    fn new(config: &Config) -> Result<Self> {
        if !http::has_roots() && !config.server_url.starts_with("http://") {
            bail!("the server's https:// needs CA certificates: install ca-certificates");
        }
        let builder = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            // A redirect would be a different endpoint than the one sealed for.
            .redirect(reqwest::redirect::Policy::none());
        Ok(Self {
            http: http::build(builder)?,
            server_url: config.server_url.trim_end_matches('/').into(),
            server_key: key_bytes(&config.server_key)?,
            key: Keypair::from_secret(&hex::decode(&config.private_key)?)?,
            last_seq: 0,
            asked: watch::Sender::new(None),
        })
    }

    fn next_seq(&mut self) -> i64 {
        let now = SystemTime::UNIX_EPOCH
            .elapsed()
            .map_or(0, |d| d.as_micros() as i64);
        self.last_seq = now.max(self.last_seq + 1);
        self.last_seq
    }

    /// `Ok(200)` means the server proved it holds its private key and accepted.
    async fn post<T: Serialize>(&self, path: &str, value: &T) -> Result<u16> {
        let (body, key) = seal_request(&self.server_key, &self.key, path, value)?;
        let response = self
            .http
            .post(format!("{}{path}", self.server_url))
            .body(body)
            .send()
            .await?;
        let status = response.status().as_u16();
        if status == 200 {
            let ack = key
                .open::<Ack>(&response.bytes().await?)
                .context("response is not from the pinned server")?;
            if ack.checks.is_some() {
                self.asked.send_if_modified(|now| {
                    let new = *now != ack.checks;
                    *now = ack.checks;
                    new
                });
            }
        }
        Ok(status)
    }

    /// `state` goes along once and is cleared when delivered: only the latest counts,
    /// so it is not worth queueing.
    async fn flush(&mut self, queue: &queue::Queue, state: &mut State) -> Result<()> {
        for file in queue.list()?.into_iter().take(FLUSH_PER_TICK) {
            let Ok(batch) = serde_json::from_slice::<queue::Stored>(&fs::read(&file)?) else {
                tracing::warn!("dropping unreadable batch {}", file.display());
                fs::remove_file(file)?;
                continue;
            };
            let request = IngestRequest {
                sent_at_us: self.next_seq(),
                samples: batch.samples,
                logs: batch.logs,
                state: std::mem::take(state),
            };
            let result = self.post(INGEST_PATH, &request).await;
            if !matches!(result, Ok(200 | 422)) {
                *state = request.state;
            }
            match result? {
                200 => {}
                422 => tracing::warn!("server refused a batch for good, dropping it"),
                status => bail!("server answered {status}, will retry"),
            }
            fs::remove_file(file)?;
        }
        Ok(())
    }
}

fn key_bytes(hex_key: &str) -> Result<[u8; 32]> {
    hex::decode(hex_key)?
        .try_into()
        .ok()
        .context("server key must be 64 hex characters")
}

/// Where to connect to, if it is safe.
fn check_url(url: &str) -> Result<collect::ServerLatency> {
    let insecure = env::var("LIGHTMON_INSECURE_HTTP").is_ok_and(|v| v == "1");
    let parsed = reqwest::Url::parse(url).context("the server URL is not a URL")?;
    // Nobody listens in on the way to this machine itself.
    let here = matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(parsed.scheme() == "https" || parsed.scheme() == "http" && (insecure || here)) {
        bail!("server URL must be https:// (LIGHTMON_INSECURE_HTTP=1 allows http for testing)")
    }
    let host = parsed.host_str().context("the server URL has no host")?;
    Ok(collect::ServerLatency {
        host: host.trim_matches(['[', ']']).into(),
        port: parsed.port_or_known_default().unwrap_or(443),
    })
}

async fn enroll(
    path: &Path,
    os: String,
    server_url: String,
    server_key: String,
    token: String,
) -> Result<()> {
    check_url(&server_url)?;
    if path.exists() {
        bail!(
            "already enrolled, remove {} to enroll again",
            path.display()
        );
    }
    let key = Keypair::generate();
    let config = Config {
        server_url,
        server_key,
        private_key: hex::encode(key.secret_bytes()),
    };
    let mut agent = Agent::new(&config)?;
    let request = EnrollRequest {
        sent_at_us: agent.next_seq(),
        token,
        hostname: env::var("LIGHTMON_NAME")
            .or_else(|_| System::host_name())
            .unwrap_or_else(|_| "unknown".into()),
        os,
        kernel: System::kernel_version().unwrap_or_default(),
    };
    let status = agent.post(ENROLL_PATH, &request).await?;
    if status != 200 {
        bail!("enrollment refused ({status}): check the token, server key and clock");
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(&serde_json::to_vec(&config)?)?;
    Ok(())
}

/// From the host's files: in a container the usual place names the image.
fn os_name(root: &collect::Root) -> String {
    let release = root.text("etc/os-release").unwrap_or_default();
    let name = release.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="));
    match name.filter(|_| root.0 != Path::new("/")) {
        Some(name) => name.trim_matches('"').into(),
        None => System::long_os_version().unwrap_or_default(),
    }
}

/// In Kubernetes there is nobody to run `enroll`: the settings are in a Secret.
async fn enroll_from_env(path: &Path, cluster: bool) -> Result<()> {
    let get = |name: &str| env::var(name).with_context(|| format!("not enrolled, and no {name}"));
    let (url, key) = (get("LIGHTMON_SERVER_URL")?, get("LIGHTMON_SERVER_KEY")?);
    let os = match cluster {
        true => "Kubernetes".into(),
        false => os_name(&root()),
    };
    enroll(path, os, url, key, get("LIGHTMON_ENROLL_TOKEN")?).await
}

/// Where the host's `/proc` and `/sys` are; another path when run in a container.
fn root() -> collect::Root {
    let root = env::var_os("LIGHTMON_HOST_ROOT").unwrap_or_else(|| "/".into());
    collect::Root(root.into())
}

async fn run(path: &Path, state: &Path, cluster: bool) -> Result<()> {
    if !path.exists() {
        enroll_from_env(path, cluster).await?;
    }
    let config: Config = serde_json::from_slice(
        &fs::read(path).with_context(|| format!("not enrolled: {}", path.display()))?,
    )?;
    let server = check_url(&config.server_url)?;
    let mut agent = Agent::new(&config)?;
    let queue = queue::Queue::open(state.join("queue"))?;
    let mut collectors = match cluster {
        true => collect::Collectors::cluster(state)?,
        false => collect::Collectors::new(
            root(),
            &settings::Settings::load()?,
            state,
            server,
            agent.asked.subscribe(),
        )?,
    };
    let mut latest = State::default();
    let mut ticks = tokio::time::interval(INTERVAL);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // CPU usage needs a gap between two readings.
    tokio::time::sleep(Duration::from_secs(1)).await;
    loop {
        ticks.tick().await;
        let batch = collectors.collect();
        latest.merge(batch.state);
        let batch = queue::Stored {
            samples: batch.samples,
            logs: batch.logs,
        };
        if let Err(e) = queue.push(&batch, queue::LIMIT) {
            tracing::error!("cannot buffer a batch: {e}");
        }
        if let Err(e) = agent.flush(&queue, &mut latest).await {
            tracing::warn!("{e:#}");
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    // A failed check is reported as a check, not every minute in the log as well.
    let quiet = Targets::new()
        .with_default(tracing::Level::INFO)
        .with_target("rustls_platform_verifier", LevelFilter::OFF);
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(quiet))
        .init();
    let args: Vec<String> = env::args().skip(1).collect();
    if args == ["--version"] {
        println!("lightmon-agent {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args == ["probe"] {
        return Ok(collect::probe::write(&root()).await?);
    }
    let state: PathBuf = env::var_os("LIGHTMON_STATE_DIR")
        .unwrap_or_else(|| "/var/lib/lightmon".into())
        .into();
    fs::create_dir_all(&state)?;
    let config = state.join("agent.json");

    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["enroll", url, server_key, token] => {
            let os = os_name(&root());
            enroll(&config, os, url.into(), server_key.into(), token.into()).await?;
            println!("enrolled");
            Ok(())
        }
        ["run"] => run(&config, &state, false).await,
        // One per Kubernetes cluster, for its objects and events.
        ["cluster"] => run(&config, &state, true).await,
        _ => bail!(
            "usage: lightmon-agent run | cluster | probe | enroll <server-url> <server-key> <token>"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_only_to_this_machine() {
        for good in [
            "https://monitor.example.com",
            "http://localhost:8080",
            "http://127.0.0.1:8080",
            "http://[::1]:8080",
        ] {
            assert!(check_url(good).is_ok(), "{good}");
        }
        for bad in [
            "http://monitor.example.com",
            "http://localhost.example.com",
            "http://localhost@example.com",
            "ftp://localhost",
            "localhost:8080",
            "",
        ] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
    }
}
