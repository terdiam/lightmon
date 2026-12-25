//! nginx, Caddy and PHP-FPM, through the status pages they have for this.

use std::{collections::BTreeMap, time::Duration};

use anyhow::{Context, Result, bail, ensure};
use lightmon_protocol::state::{Status, WebServer};
use serde_json::Value;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpStream, UnixStream},
    time::timeout,
};

use super::{Batch, Rates, Root, Source, clip};
use crate::settings::Settings;

const LATE: &str = "no answer in time";
const PATIENCE: Duration = Duration::from_secs(5);
const MAX_ANSWER: usize = 8 * 1024 * 1024;
/// A guessed address that does not answer is tried again after this many readings,
/// not to fill the server's log.
const GUESS_AGAIN: u32 = 40;

const NGINX: [&str; 3] = [
    "http://127.0.0.1/nginx_status",
    "http://127.0.0.1/stub_status",
    "http://127.0.0.1/basic_status",
];
const CADDY: [&str; 1] = ["http://127.0.0.1:2019/metrics"];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Nginx,
    Caddy,
}

struct Page {
    kind: Kind,
    url: String,
    /// Not configured: say nothing when it does not answer.
    guess: bool,
    wait: u32,
}

pub struct WebServers {
    root: Root,
    http: reqwest::Client,
    pages: Vec<Page>,
    php: Option<Vec<String>>,
    rates: Rates,
}

/// `(name, status page)` of a PHP-FPM pool; no page if the pool has none.
type Pool = (String, Option<String>);

impl WebServers {
    pub fn new(root: Root, settings: &Settings) -> reqwest::Result<Self> {
        let pages = |kind, chosen: &Option<Vec<String>>, usual: &[&str]| -> Vec<Page> {
            let guess = chosen.is_none();
            let urls = chosen.clone();
            let urls = urls.unwrap_or_else(|| usual.iter().map(|u| u.to_string()).collect());
            let page = |url| Page {
                kind,
                url,
                guess,
                wait: 0,
            };
            urls.into_iter().map(page).collect()
        };
        let mut all = pages(Kind::Nginx, &settings.nginx, &NGINX);
        all.extend(pages(Kind::Caddy, &settings.caddy, &CADDY));
        let builder = reqwest::Client::builder()
            .timeout(PATIENCE)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none());
        Ok(Self {
            root,
            http: crate::http::build(builder)?,
            pages: all,
            php: settings.php_fpm.clone(),
            rates: Rates::default(),
        })
    }

    async fn get(&self, url: &str) -> Result<String> {
        let response = self.http.get(url).send().await;
        let mut response = response.map_err(|e| anyhow::anyhow!(reason(&e)))?;
        ensure!(response.status() == 200, "answered {}", response.status());
        let mut body = Vec::new();
        while let Some(part) = response.chunk().await? {
            body.extend_from_slice(&part);
            ensure!(body.len() <= MAX_ANSWER, "answer too long");
        }
        Ok(String::from_utf8(body)?)
    }

    /// Unset sockets come from the PHP configuration, read again every time.
    fn pools(&self) -> Vec<Pool> {
        match &self.php {
            Some(urls) => urls.iter().map(|u| (u.clone(), Some(u.clone()))).collect(),
            None => pools(&self.root),
        }
    }
}

impl Source for WebServers {
    const EVERY: Duration = Duration::from_secs(15);

    async fn read(&mut self, out: &mut Batch) {
        let mut servers = Vec::new();
        for at in 0..self.pages.len() {
            let page = &mut self.pages[at];
            if page.wait > 0 {
                page.wait -= 1;
                continue;
            }
            let (kind, url, guess) = (page.kind, page.url.clone(), page.guess);
            let name = short(&url);
            let read = self.get(&url).await.and_then(|text| match kind {
                Kind::Nginx => nginx(&name, &text, &mut self.rates, out),
                Kind::Caddy => caddy(&name, &text, &mut self.rates, out),
            });
            if guess && read.is_err() {
                self.pages[at].wait = GUESS_AGAIN;
                continue;
            }
            let label = if kind == Kind::Nginx {
                "nginx"
            } else {
                "Caddy"
            };
            // Once seen, going quiet is news.
            self.pages[at].guess = false;
            servers.push(entry(label, name, read));
        }
        for (name, page) in self.pools() {
            let read = match &page {
                None => Err(anyhow::anyhow!("no pm.status_path set in this pool")),
                Some(page) => match page.strip_prefix("fcgi:") {
                    Some(address) => fastcgi(address).await,
                    None => {
                        let mark = if page.contains('?') { '&' } else { '?' };
                        self.get(&format!("{page}{mark}json")).await
                    }
                },
            };
            let pool = short(&name);
            let read = read.and_then(|text| php(&text, &mut self.rates, out));
            // The status page waits for a free process like any other request.
            let full = read.as_ref().is_err_and(|e| e.to_string() == LATE);
            if full || read.is_ok() {
                let ok = f64::from(!full);
                out.push_labeled("php_fpm_ok", "pool", &pool, ok);
            }
            let mut server = entry("PHP-FPM", pool, read);
            if full {
                server.status = Status::Crit;
                server.detail = "no answer: every process is busy".into();
            }
            servers.push(server);
        }
        out.state.web = Some(servers);
    }
}

fn entry(kind: &str, name: String, read: Result<String>) -> WebServer {
    let (status, detail) = match read {
        Ok(detail) => (Status::Ok, detail),
        Err(e) => (Status::Warn, format!("{e:#}")),
    };
    WebServer {
        kind: kind.into(),
        name,
        status,
        detail: clip(&detail, 200),
    }
}

/// An address without what may be secret in it: user, password and query.
pub fn short(url: &str) -> String {
    let Ok(mut parsed) = reqwest::Url::parse(url) else {
        return clip(url, 200);
    };
    if parsed.has_host() {
        let _ = parsed.set_username("");
        let _ = parsed.set_password(None);
    }
    parsed.set_query(None);
    parsed.set_fragment(None);
    clip(parsed.as_str(), 200)
}

/// The innermost cause, without the address.
pub fn reason(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return LATE.into();
    }
    let mut cause: &dyn std::error::Error = error;
    while let Some(next) = cause.source() {
        cause = next;
    }
    clip(&cause.to_string(), 200)
}

/// <https://nginx.org/en/docs/http/ngx_http_stub_status_module.html>
fn nginx(name: &str, text: &str, rates: &mut Rates, out: &mut Batch) -> Result<String> {
    ensure!(text.starts_with("Active connections:"), "not stub_status");
    let numbers: Vec<f64> = text
        .split_whitespace()
        .filter_map(|word| word.parse().ok())
        .collect();
    let [
        active,
        accepts,
        handled,
        requests,
        _reading,
        _writing,
        waiting,
    ] = numbers[..]
    else {
        bail!("not stub_status");
    };
    let mut per_second = |metric: &str, value: f64| {
        let rate = rates.per_second(format!("{metric} {name}"), value, out.seconds);
        out.push_some(metric, "server", name, rate);
    };
    per_second("nginx_requests_per_second", requests);
    per_second("nginx_dropped_per_second", accepts - handled);
    out.push_labeled("nginx_connections", "server", name, active);
    out.push_labeled("nginx_connections_idle", "server", name, waiting);
    Ok(format!("{active} connections, {waiting} idle"))
}

/// One line of the Prometheus text format: name, labels, value.
fn prometheus(line: &str) -> Option<(&str, BTreeMap<&str, &str>, f64)> {
    let (name, rest) = line.split_once('{')?;
    let (labels, value) = rest.rsplit_once('}')?;
    // Values with a comma or quote in them are cut short, which does no harm here.
    let labels = labels
        .split("\",")
        .filter_map(|pair| pair.split_once("=\""))
        .map(|(key, value)| (key.trim(), value.trim_end_matches('"')))
        .collect();
    let value = value.split_whitespace().next()?.parse().ok()?;
    Some((name, labels, value))
}

/// <https://caddyserver.com/docs/metrics>
fn caddy(name: &str, text: &str, rates: &mut Rates, out: &mut Batch) -> Result<String> {
    ensure!(text.contains("# HELP"), "not Prometheus metrics");
    // Every handler a request passes is counted, so the busiest one of each server
    // stands for all of its requests: requests, timed ones, their seconds, 5xx answers.
    let mut handlers: BTreeMap<(String, String), [f64; 4]> = BTreeMap::new();
    let mut upstreams = (0, 0);
    for (metric, labels, value) in text.lines().filter_map(prometheus) {
        let label = |key| labels.get(key).copied().unwrap_or_default();
        let sum = match metric {
            "caddy_http_requests_total" => 0,
            "caddy_http_request_duration_seconds_count" => 1,
            "caddy_http_request_duration_seconds_sum" => 2,
            "caddy_reverse_proxy_upstreams_healthy" => {
                out.push_labeled("caddy_upstream_ok", "upstream", label("upstream"), value);
                upstreams.0 += 1;
                upstreams.1 += usize::from(value > 0.0);
                continue;
            }
            _ => continue,
        };
        let key = (label("server").to_string(), label("handler").to_string());
        let handler = handlers.entry(key).or_default();
        handler[sum] += value;
        if sum == 1 && label("code").starts_with('5') {
            handler[3] += value;
        }
    }
    let mut servers: BTreeMap<String, [f64; 4]> = BTreeMap::new();
    for ((server, _), seen) in handlers {
        let busiest = servers.entry(server).or_default();
        if seen[0] > busiest[0] {
            *busiest = seen;
        }
    }
    let sum = |at: usize| servers.values().map(|server| server[at]).sum::<f64>();
    let (total, timed, seconds) = (sum(0), sum(1), sum(2));
    // Caddy 2.6 does not time a request it failed itself, like a 502.
    let failed = sum(3) + (total - timed).max(0.0);
    let mut rate = |key: &str, value| rates.per_second(format!("{key} {name}"), value, out.seconds);
    let requests = rate("caddy requests", total);
    let errors = rate("caddy errors", failed);
    let answered = rate("caddy timed", timed);
    let busy = rate("caddy seconds", seconds);
    out.push_some("caddy_requests_per_second", "server", name, requests);
    out.push_some("caddy_errors_per_second", "server", name, errors);
    if let (Some(busy), Some(answered)) = (busy, answered.filter(|r| *r > 0.0)) {
        out.push_labeled("caddy_latency_ms", "server", name, busy / answered * 1000.0);
    }
    Ok(match (total, upstreams) {
        (0.0, _) if !text.contains("caddy_http_request") => {
            "no request figures: turn on `metrics` in the Caddyfile".into()
        }
        (requests, (0, _)) => format!("{requests} requests since start"),
        (requests, (all, up)) => {
            format!("{requests} requests since start, {up} of {all} upstreams healthy")
        }
    })
}

/// <https://www.php.net/manual/en/fpm.status.php>
fn php(text: &str, rates: &mut Rates, out: &mut Batch) -> Result<String> {
    let status: Value = serde_json::from_str(text).context("not a PHP-FPM status page")?;
    let pool = status["pool"]
        .as_str()
        .context("not a PHP-FPM status page")?;
    let number = |key: &str| status[key].as_f64().unwrap_or(0.0);
    let mut per_second = |metric: &str, key: &str| {
        let rate = rates.per_second(format!("{metric} {pool}"), number(key), out.seconds);
        out.push_some(metric, "pool", pool, rate);
        rate
    };
    per_second("php_fpm_requests_per_second", "accepted conn");
    per_second("php_fpm_slow_per_second", "slow requests");
    // A counter: any rise means requests had to wait for a free process.
    let full = per_second("php_fpm_full_per_second", "max children reached");
    out.push_labeled("php_fpm_active", "pool", pool, number("active processes"));
    out.push_labeled("php_fpm_idle", "pool", pool, number("idle processes"));
    out.push_labeled("php_fpm_queue", "pool", pool, number("listen queue"));
    Ok(format!(
        "{} of {} processes busy, {} waiting{}",
        number("active processes"),
        number("total processes"),
        number("listen queue"),
        if full > Some(0.0) {
            ", process limit reached"
        } else {
            ""
        }
    ))
}

/// The pools in Debian's and Red Hat's configuration directories.
fn pools(root: &Root) -> Vec<Pool> {
    let mut files: Vec<String> = root
        .names("/etc/php-fpm.d")
        .into_iter()
        .map(|file| format!("/etc/php-fpm.d/{file}"))
        .collect();
    for version in root.names("/etc/php") {
        let dir = format!("/etc/php/{version}/fpm/pool.d");
        // Installed is not running: no socket directory, no pool to miss.
        if root.exists(&format!("/run/php/php{version}-fpm.pid")) {
            files.extend(root.names(&dir).into_iter().map(|f| format!("{dir}/{f}")));
        }
    }
    // A bare port, or every address: reach it on this host.
    let local = |at: String| match at.parse::<u16>() {
        Ok(port) => format!("127.0.0.1:{port}"),
        Err(_) => at
            .replace("0.0.0.0:", "127.0.0.1:")
            .replace("[::]:", "[::1]:"),
    };
    let mut pools = Vec::new();
    for file in files.iter().filter(|file| file.ends_with(".conf")) {
        let mut sections: Vec<(String, BTreeMap<String, String>)> = Vec::new();
        for line in root.text(file).unwrap_or_default().lines() {
            let line = line.split(';').next().unwrap_or_default().trim();
            if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                sections.push((name.to_string(), BTreeMap::new()));
            } else if let (Some((key, value)), Some((name, pool))) =
                (line.split_once('='), sections.last_mut())
            {
                let value = value.trim().trim_matches('"').replace("$pool", name);
                pool.insert(key.trim().to_string(), value);
            }
        }
        for (name, mut pool) in sections {
            let Some(listen) = pool.remove("listen") else {
                continue;
            };
            // Its own listener answers even when every process is busy (PHP 8).
            let at = local(pool.remove("pm.status_listen").unwrap_or(listen));
            let path = pool.remove("pm.status_path").filter(|p| p.starts_with('/'));
            pools.push((name, path.map(|path| format!("fcgi:{at}{path}"))));
        }
    }
    pools
}

/// Asks PHP-FPM itself, so its status page need not be open in the web server.
/// `address`: `/run/php/fpm.sock/status` or `127.0.0.1:9000/status`.
async fn fastcgi(address: &str) -> Result<String> {
    let (at, page) = address.rsplit_once('/').context("no status path")?;
    let page = format!("/{page}");
    let ask = async {
        if at.starts_with('/') {
            fastcgi_get(UnixStream::connect(at).await?, &page).await
        } else {
            fastcgi_get(TcpStream::connect(at).await?, &page).await
        }
    };
    let answer = timeout(PATIENCE, ask).await;
    answer.ok().context(LATE)?
}

/// One GET request, <https://fastcgi-archives.github.io/FastCGI_Specification.html>.
async fn fastcgi_get(
    mut stream: impl AsyncRead + AsyncWrite + Unpin,
    page: &str,
) -> Result<String> {
    const BEGIN: u8 = 1;
    const END: u8 = 3;
    const PARAMS: u8 = 4;
    const STDIN: u8 = 5;
    const STDOUT: u8 = 6;
    let record = |kind: u8, content: &[u8]| {
        let length = (content.len() as u16).to_be_bytes();
        let mut record = vec![1, kind, 0, 1, length[0], length[1], 0, 0];
        record.extend_from_slice(content);
        record
    };
    let mut params = Vec::new();
    for (key, value) in [
        ("SCRIPT_NAME", page),
        ("SCRIPT_FILENAME", page),
        ("REQUEST_METHOD", "GET"),
        ("QUERY_STRING", "json"),
    ] {
        ensure!(value.len() < 128, "status path too long");
        params.extend([key.len() as u8, value.len() as u8]);
        params.extend(key.bytes().chain(value.bytes()));
    }
    // Role 1: responder. No flags: PHP closes the connection.
    let mut request = record(BEGIN, &[0, 1, 0, 0, 0, 0, 0, 0]);
    request.extend(record(PARAMS, &params));
    request.extend(record(PARAMS, &[]));
    request.extend(record(STDIN, &[]));
    stream.write_all(&request).await?;

    let mut answer = Vec::new();
    loop {
        let mut head = [0; 8];
        stream.read_exact(&mut head).await?;
        let length = u16::from_be_bytes([head[4], head[5]]) as usize;
        let mut content = vec![0; length + head[6] as usize];
        stream.read_exact(&mut content).await?;
        match head[1] {
            STDOUT => answer.extend_from_slice(&content[..length]),
            END => break,
            _ => {}
        }
        ensure!(answer.len() <= MAX_ANSWER, "answer too long");
    }
    let answer = String::from_utf8(answer)?;
    let (head, body) = answer.split_once("\r\n\r\n").context("no answer")?;
    let refused = head.lines().find_map(|l| l.strip_prefix("Status: "));
    if let Some(status) = refused {
        bail!("answered {status}");
    }
    Ok(body.to_string())
}

#[cfg(test)]
mod tests {
    use super::{super::fs::Tree, *};

    fn value(out: &Batch, name: &str) -> Option<f64> {
        out.samples.iter().find(|s| s.name == name).map(|s| s.value)
    }

    #[test]
    fn nginx_page() {
        let page = |accepts, handled, requests| {
            format!(
                "Active connections: 291 \nserver accepts handled requests\n {accepts} {handled} {requests} \nReading: 6 Writing: 179 Waiting: 106 \n"
            )
        };
        let mut rates = Rates::default();
        let mut out = Batch::new(10.0);
        nginx("a", &page(100, 100, 1000), &mut rates, &mut out).unwrap();
        assert_eq!(value(&out, "nginx_requests_per_second"), None);
        let mut out = Batch::new(10.0);
        let detail = nginx("a", &page(130, 120, 1500), &mut rates, &mut out).unwrap();
        assert_eq!(detail, "291 connections, 106 idle");
        assert_eq!(value(&out, "nginx_requests_per_second"), Some(50.0));
        assert_eq!(value(&out, "nginx_dropped_per_second"), Some(1.0));
        assert!(nginx("a", "<html>404 7 1 2 3 4 5 6</html>", &mut rates, &mut out).is_err());
    }

    #[test]
    fn caddy_counts_each_request_once() {
        let page = |requests: u32, errors: u32| {
            // Half of the errors are Caddy's own, which have no duration.
            let (own, ok) = (errors / 2, requests - errors);
            format!(
                r#"# HELP caddy_http_request_duration_seconds Histogram of round-trip request durations.
caddy_http_request_duration_seconds_bucket{{code="200",handler="subroute",method="GET",server="srv0",le="0.005"}} 1
caddy_http_request_duration_seconds_sum{{code="200",handler="subroute",method="GET",server="srv0"}} {}
caddy_http_request_duration_seconds_count{{code="200",handler="subroute",method="GET",server="srv0"}} {ok}
caddy_http_request_duration_seconds_count{{code="502",handler="subroute",method="GET",server="srv0"}} {own}
caddy_http_requests_total{{handler="subroute",server="srv0"}} {requests}
caddy_http_requests_total{{handler="reverse_proxy",server="srv0"}} {}
caddy_reverse_proxy_upstreams_healthy{{upstream="127.0.0.1:3000"}} 1
caddy_reverse_proxy_upstreams_healthy{{upstream="127.0.0.1:3001"}} 0
"#,
                f64::from(requests - own) * 0.02,
                ok / 2,
            )
        };
        let mut rates = Rates::default();
        caddy("a", &page(100, 0), &mut rates, &mut Batch::new(10.0)).unwrap();
        let mut out = Batch::new(10.0);
        let detail = caddy("a", &page(300, 20), &mut rates, &mut out).unwrap();
        assert_eq!(value(&out, "caddy_requests_per_second"), Some(20.0));
        assert_eq!(value(&out, "caddy_errors_per_second"), Some(2.0));
        assert!((value(&out, "caddy_latency_ms").unwrap() - 20.0).abs() < 1e-6);
        assert_eq!(detail, "300 requests since start, 1 of 2 upstreams healthy");
    }

    #[test]
    fn php_pools_from_configuration() {
        let tree = Tree::new(&[
            ("run/php/php8.4-fpm.pid", "1"),
            (
                "etc/php/8.4/fpm/pool.d/www.conf",
                "[www]\nlisten = /run/php/$pool.sock\n;pm.status_path = /no\n[shop]\nlisten = 9001 ; tcp\npm.status_path = /status\n[busy]\nlisten = 9002\npm.status_listen = 9003\npm.status_path = /status\n",
            ),
            ("etc/php/8.4/fpm/pool.d/www.conf.bak", "[old]\nlisten = 1\n"),
            ("etc/php/7.4/fpm/pool.d/www.conf", "[gone]\nlisten = 9000\n"),
            (
                "etc/php-fpm.d/api.conf",
                "[api]\nlisten = /run/$pool.sock\npm.status_path = /fpm/$pool\n",
            ),
        ]);
        assert_eq!(
            pools(&tree.0),
            [
                (
                    "api".to_string(),
                    Some("fcgi:/run/api.sock/fpm/api".to_string())
                ),
                ("www".to_string(), None),
                (
                    "shop".to_string(),
                    Some("fcgi:127.0.0.1:9001/status".to_string())
                ),
                (
                    "busy".to_string(),
                    Some("fcgi:127.0.0.1:9003/status".to_string())
                ),
            ]
        );
    }

    #[test]
    fn addresses_are_shown_without_secrets() {
        assert_eq!(
            short("https://me:secret@example.com/health?token=abc#x"),
            "https://example.com/health"
        );
        assert_eq!(
            short("fcgi:/run/php/fpm.sock/status"),
            "fcgi:/run/php/fpm.sock/status"
        );
    }
}
