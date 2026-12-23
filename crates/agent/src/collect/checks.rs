//! Does an address answer, how fast, and how long is its certificate valid?

use std::time::{Duration, Instant, SystemTime};

use lightmon_protocol::state::{Check, Status};
use reqwest::{Client, Response, tls::TlsInfo};

use super::{
    Batch, Source,
    web::{reason, short},
};

const PATIENCE: Duration = Duration::from_secs(10);
/// Renewal usually happens 30 days before the end.
const SOON_DAYS: f64 = 14.0;

pub struct Checks {
    urls: Vec<String>,
    http: Client,
    /// Accepts any certificate. Only to read a bad one: nothing it answers is used.
    lax: Client,
}

impl Checks {
    pub fn new(urls: &[String]) -> reqwest::Result<Self> {
        let client = |lax| {
            Client::builder()
                .timeout(PATIENCE)
                .redirect(reqwest::redirect::Policy::none())
                // A new connection each time, or an old one hides a new certificate.
                .pool_max_idle_per_host(0)
                .user_agent("lightmon-check")
                .tls_info(true)
                .tls_danger_accept_invalid_certs(lax)
                .build()
        };
        Ok(Self {
            urls: urls.to_vec(),
            http: client(false)?,
            lax: client(true)?,
        })
    }

    async fn check(&self, url: &str) -> Check {
        let start = Instant::now();
        let answer = self.http.get(url).send().await;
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
            name: short(url),
            status,
            detail,
            ms: answer.is_ok().then_some(ms),
            certificate_days,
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

impl Source for Checks {
    const EVERY: Duration = Duration::from_secs(60);

    async fn read(&mut self, out: &mut Batch) {
        let mut checks = Vec::new();
        // shortcut: one after the other, so 6 dead ones take a minute; join them when
        // somebody has that many.
        for url in &self.urls {
            let check = self.check(url).await;
            let answered = f64::from(check.status != Status::Crit);
            out.push_labeled("check_ok", "url", &check.name, answered);
            out.push_some("check_ms", "url", &check.name, check.ms);
            let days = check.certificate_days;
            out.push_some("certificate_days", "url", &check.name, days);
            checks.push(check);
        }
        out.state.checks = Some(checks);
    }
}

#[cfg(test)]
mod tests {
    use tokio::{io::AsyncWriteExt, net::TcpListener};

    use super::*;

    #[tokio::test]
    async fn good_bad_and_absent() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = listener.local_addr().unwrap();
        let served = tokio::spawn(async move {
            for code in ["204 No Content", "503 Service Unavailable"] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let answer = format!("HTTP/1.1 {code}\r\ncontent-length: 0\r\n\r\n");
                stream.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        let urls = vec![
            format!("http://{at}/a?key=secret"),
            format!("http://{at}/b"),
        ];
        let mut out = Batch::new(1.0);
        Checks::new(&urls).unwrap().read(&mut out).await;
        let checks = out.state.checks.take().unwrap();
        assert_eq!(checks[0].status, Status::Ok);
        assert_eq!(checks[0].name, format!("http://{at}/a"));
        assert_eq!(checks[1].status, Status::Crit);
        assert!(checks[1].detail.contains("503"), "{}", checks[1].detail);

        // The listener is gone now.
        served.await.unwrap();
        Checks::new(&urls).unwrap().read(&mut out).await;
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
}
