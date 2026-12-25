//! Does an address answer, how fast, and how long is its certificate valid?

use std::time::{Duration, Instant, SystemTime};

use lightmon_protocol::{
    check::{Kind, MAX_CHECKS, Target, host_port},
    state::{Check, Status},
};
use reqwest::{Client, Response, tls::TlsInfo};
use tokio::sync::watch;

use super::{
    Batch, Source, clip,
    ping::{Ping, connect_ms, ping},
    web::{reason, short},
};
use crate::{http, settings::Settings};

/// Holds what the server asks for.
pub type Asked = watch::Receiver<Option<Vec<Target>>>;

const CHECK_EVERY: Duration = Duration::from_secs(60);
const PATIENCE: Duration = Duration::from_secs(10);
/// Renewal usually happens 30 days before the end.
const SOON_DAYS: f64 = 14.0;

/// What to check, and which entry of the server's list it is.
struct Job {
    id: Option<i64>,
    kind: Kind,
    /// By `agent.toml` on this host.
    allowed: bool,
    name: String,
    address: String,
}

#[derive(Clone)]
struct Http {
    strict: Client,
    /// Accepts any certificate. Only to read a bad one: nothing it answers is used.
    lax: Client,
}

pub struct Checks {
    urls: Vec<String>,
    /// What the server asks for; `None` until it has said so.
    asked: Asked,
    allowed: bool,
    http: Http,
    last: Option<Instant>,
}

impl Checks {
    pub fn new(settings: &Settings, asked: Asked) -> reqwest::Result<Self> {
        let client = |lax| {
            let builder = Client::builder()
                .timeout(PATIENCE)
                .redirect(reqwest::redirect::Policy::none())
                // A new connection each time, or an old one hides a new certificate.
                .pool_max_idle_per_host(0)
                .user_agent("lightmon-check")
                .tls_info(true)
                .tls_danger_accept_invalid_certs(lax);
            http::build(builder)
        };
        Ok(Self {
            urls: settings.checks.clone(),
            asked,
            allowed: settings.remote_checks,
            http: Http {
                strict: client(false)?,
                lax: client(true)?,
            },
            last: None,
        })
    }

    /// `None`: nothing to say yet.
    fn jobs(&mut self) -> Option<Vec<Job>> {
        let asked = self.asked.borrow_and_update().clone();
        if asked.is_none() && self.urls.is_empty() {
            return None;
        }
        let own = self.urls.iter().map(|url| Job {
            id: None,
            kind: Kind::Http,
            allowed: true,
            name: short(url),
            address: url.clone(),
        });
        let targets = asked.into_iter().flatten().take(MAX_CHECKS);
        // The server has checked them; a host does not rely on that.
        let theirs = targets.filter(|t| t.kind.accepts(&t.address)).map(|t| Job {
            id: Some(t.id),
            kind: t.kind,
            allowed: self.allowed,
            name: clip(&t.name, 200),
            address: t.address,
        });
        Some(own.chain(theirs).collect())
    }
}

impl Http {
    async fn check(&self, url: &str) -> Check {
        let start = Instant::now();
        let answer = self.strict.get(url).send().await;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let (mut status, mut detail, certificate_days) = match &answer {
            Ok(response) => {
                let code = response.status();
                let good = code.as_u16() < 400;
                let status = if good { Status::Ok } else { Status::Crit };
                (status, format!("answered {code}"), days_left(response))
            }
            Err(error) => {
                let days = match reqwest::Url::parse(url) {
                    Ok(mut url) if url.scheme() == "https" => {
                        // Whoever this is does not get the credentials.
                        let _ = url.set_username("");
                        let _ = url.set_password(None);
                        url.set_path("/");
                        url.set_query(None);
                        let lax = self.lax.head(url).send().await.ok();
                        lax.as_ref().and_then(days_left)
                    }
                    _ => None,
                };
                let why = match days {
                    Some(days) if days < 0.0 => "certificate has expired".into(),
                    // It speaks TLS, so the certificate is what `strict` refused.
                    Some(_) if !http::has_roots() => {
                        "cannot tell if the certificate is valid: this host has no CA certificates"
                            .into()
                    }
                    _ => reason(error),
                };
                (Status::Crit, why, days)
            }
        };
        if let Some(days) = certificate_days.filter(|d| *d < SOON_DAYS)
            && status == Status::Ok
        {
            status = Status::Warn;
            detail = format!("{detail}, certificate ends in {days:.0} days");
        }
        Check {
            status,
            detail,
            ms: answer.is_ok().then_some(ms),
            certificate_days,
            ..Check::default()
        }
    }
}

fn days_left(response: &Response) -> Option<f64> {
    let der = response.extensions().get::<TlsInfo>()?.peer_certificate()?;
    let (_, certificate) = x509_parser::parse_x509_certificate(der).ok()?;
    let ends = certificate.validity().not_after.timestamp() as f64;
    let now = SystemTime::UNIX_EPOCH.elapsed().ok()?.as_secs_f64();
    Some((ends - now) / 86_400.0)
}

async fn tcp(address: &str) -> Check {
    let (host, port) = host_port(address).expect("accepted before");
    match connect_ms(host, port).await {
        Ok(ms) => Check {
            detail: "connected".into(),
            ms: Some(ms),
            ..Check::default()
        },
        Err(e) => failed(&e),
    }
}

async fn icmp(address: &str) -> Check {
    match ping(address).await {
        Ok(Ping::Sent { ms, lost }) => Check {
            status: match (ms, lost) {
                (None, _) => Status::Crit,
                (_, 0) => Status::Ok,
                _ => Status::Warn,
            },
            detail: match (ms, lost) {
                (None, _) => "no reply".into(),
                (_, 0) => "replies".into(),
                _ => format!("{lost} of 5 pings lost"),
            },
            ms,
            loss_percent: Some(Ping::loss_percent(lost)),
            ..Check::default()
        },
        // Says nothing about the address, so there is no value to raise an alert.
        Ok(Ping::NotAllowed) => Check {
            status: Status::Off,
            detail: "this host does not let the agent ping: set net.ipv4.ping_group_range".into(),
            ..Check::default()
        },
        Err(e) => failed(&e),
    }
}

fn failed(error: &std::io::Error) -> Check {
    Check {
        status: Status::Crit,
        detail: clip(&error.to_string(), 200),
        ..Check::default()
    }
}

async fn run(http: Http, job: Job) -> Check {
    let check = match job.kind {
        _ if !job.allowed => Check {
            status: Status::Off,
            detail: "turned off in agent.toml on this host".into(),
            ..Check::default()
        },
        Kind::Http => http.check(&job.address).await,
        Kind::Tcp => tcp(&job.address).await,
        Kind::Ping => icmp(&job.address).await,
    };
    Check {
        id: job.id,
        kind: Some(job.kind),
        name: job.name,
        // Those of the host itself may hold a password.
        address: match job.id {
            Some(_) => job.address,
            None => short(&job.address),
        },
        ..check
    }
}

impl Source for Checks {
    /// Short, so that a new check has its first answer soon.
    const EVERY: Duration = Duration::from_secs(5);

    async fn read(&mut self, out: &mut Batch) {
        let due = self.last.is_none_or(|last| last.elapsed() >= CHECK_EVERY);
        // An error means that nobody will change it any more.
        if !due && !self.asked.has_changed().unwrap_or(false) {
            return;
        }
        let Some(jobs) = self.jobs() else {
            return;
        };
        self.last = Some(Instant::now());
        // All at once: one that does not answer holds up nobody.
        let running: Vec<_> = jobs
            .into_iter()
            .map(|job| tokio::spawn(run(self.http.clone(), job)))
            .collect();
        let mut checks = Vec::new();
        for task in running {
            checks.push(task.await.expect("a check does not panic"));
        }
        for check in &checks {
            if check.status == Status::Off {
                continue;
            }
            let label = if check.id.is_some() { "check" } else { "url" };
            let ok = f64::from(check.status != Status::Crit);
            out.push_labeled("check_ok", label, &check.name, ok);
            out.push_some("check_ms", label, &check.name, check.ms);
            out.push_some("check_loss_percent", label, &check.name, check.loss_percent);
            out.push_some(
                "certificate_days",
                label,
                &check.name,
                check.certificate_days,
            );
        }
        out.state.checks = Some(checks);
    }
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    #[tokio::test]
    async fn good_bad_and_absent() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let served = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = [0; 1024];
                let n = stream.read(&mut request).await.unwrap();
                let code = match request[..n].starts_with(b"GET /a?key=secret ") {
                    true => "204 No Content",
                    false => "503 Service Unavailable",
                };
                let answer = format!("HTTP/1.1 {code}\r\ncontent-length: 0\r\n\r\n");
                stream.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        let urls = vec![
            format!("http://{at}/a?key=secret"),
            format!("http://{at}/b"),
        ];
        let mut out = Batch::new(1.0);
        let settings = Settings {
            checks: urls,
            ..Settings::default()
        };
        let (_, asked) = watch::channel(None);
        let new = || Checks::new(&settings, asked.clone()).unwrap();
        new().read(&mut out).await;
        let checks = out.state.checks.take().unwrap();
        assert_eq!(checks[0].status, Status::Ok);
        assert_eq!(checks[0].name, format!("http://{at}/a"));
        assert_eq!(checks[1].status, Status::Crit);
        assert!(checks[1].detail.contains("503"), "{}", checks[1].detail);

        // The listener is gone now.
        served.await.unwrap();
        new().read(&mut out).await;
        let checks = out.state.checks.unwrap();
        assert_eq!((checks[0].status, checks[0].ms), (Status::Crit, None));
        assert!(checks[0].detail.contains("refused"), "{}", checks[0].detail);
        let ok: Vec<f64> = out
            .samples
            .iter()
            .filter(|s| s.name == "check_ok")
            .map(|s| s.value)
            .collect();
        assert_eq!(ok, [1.0, 0.0, 0.0, 0.0]);
    }

    #[tokio::test]
    async fn what_the_server_asks_for() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let open = listener.local_addr().unwrap().to_string();
        let target = |id, kind, address: &str| Target {
            id,
            name: format!("check {id}"),
            kind,
            address: address.into(),
        };
        let (server, asked) = watch::channel(None);
        let mut checks = Checks::new(&Settings::default(), asked.clone()).unwrap();
        let mut out = Batch::new(1.0);
        checks.read(&mut out).await;
        assert!(out.state.checks.is_none(), "nothing to say yet");

        server.send_replace(Some(vec![
            target(1, Kind::Tcp, &open),
            target(2, Kind::Tcp, "127.0.0.1:1"),
            target(3, Kind::Http, "file:///etc/passwd"),
            target(4, Kind::Ping, "no-such-host.invalid"),
        ]));
        checks.read(&mut out).await;
        let found = out.state.checks.take().unwrap();
        let seen: Vec<_> = found.iter().map(|c| (c.id, c.status)).collect();
        // The third is not something to open, whoever asks.
        assert_eq!(
            seen,
            [
                (Some(1), Status::Ok),
                (Some(2), Status::Crit),
                (Some(4), Status::Crit)
            ]
        );
        assert_eq!(out.samples[0].labels["check"], "check 1");

        checks.read(&mut out).await;
        assert!(out.state.checks.is_none(), "not again before a minute");
        server.send_replace(Some(vec![]));
        checks.read(&mut out).await;
        assert_eq!(
            out.state.checks.take(),
            Some(vec![]),
            "a change is not late"
        );

        // An admin of the host can refuse.
        server.send_replace(Some(vec![target(1, Kind::Tcp, &open)]));
        let refusing = Settings {
            remote_checks: false,
            ..Settings::default()
        };
        let mut out = Batch::new(1.0);
        let mut checks = Checks::new(&refusing, asked).unwrap();
        checks.read(&mut out).await;
        assert_eq!(out.state.checks.unwrap()[0].status, Status::Off);
        assert!(out.samples.is_empty());
    }
}
