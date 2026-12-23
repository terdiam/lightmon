//! Writes messages and hands them to Telegram, email, Slack, Discord or a webhook.

use std::{collections::BTreeMap, time::Duration};

use hmac::{Hmac, KeyInit, Mac};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message as Email, Tokio1Executor, message::Mailbox,
    transport::smtp::authentication::Credentials,
};
// The version single sign-on already brings along.
use openidconnect::reqwest;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::Sha256;
use url::Url;

use crate::{unix_us, vault::Vault};

const TIMEOUT: Duration = Duration::from_secs(20);

pub struct Channel {
    pub id: i64,
    pub config: Value,
    pub secret: Option<Vec<u8>>,
}

pub struct Message {
    /// `None`: about the lightmon server itself.
    pub host: Option<String>,
    pub events: Vec<Event>,
}

#[derive(Serialize)]
pub struct Event {
    pub kind: String,
    pub severity: String,
    pub title: String,
    pub detail: String,
    pub labels: BTreeMap<String, String>,
    pub metric: Option<String>,
    pub value: Option<f64>,
    pub started: i64,
}

/// Settings of a channel, checked before they are stored. Unknown fields are refused.
#[derive(Deserialize, Serialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Settings {
    Telegram {
        chat_id: String,
        /// Empty: Telegram's own. Others are self-hosted Bot API servers.
        #[serde(default)]
        api_url: String,
    },
    Email {
        server: String,
        port: u16,
        security: Security,
        #[serde(default)]
        username: String,
        from: String,
        /// Separated by commas.
        to: String,
    },
    Slack {},
    Discord {},
    Webhook {},
}

#[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Security {
    Tls,
    Starttls,
    None,
}

/// What is encrypted at rest.
#[derive(Deserialize, Serialize, Default, Clone)]
#[serde(deny_unknown_fields)]
pub struct Secret {
    /// Bot token, SMTP password or webhook signing key.
    #[serde(default)]
    pub token: String,
    /// Slack, Discord and other webhooks: whoever knows the address can post.
    #[serde(default)]
    pub url: String,
}

fn web_url(url: &str) -> Option<Url> {
    let url = Url::parse(url).ok()?;
    let web = matches!(url.scheme(), "https" | "http") && url.has_host();
    (web && url.as_str().len() <= 2_000).then_some(url)
}

fn recipients(to: &str) -> Option<Vec<Mailbox>> {
    let all: Vec<Mailbox> = to
        .split(',')
        .map(|a| a.trim().parse().ok())
        .collect::<Option<_>>()?;
    (1..=20).contains(&all.len()).then_some(all)
}

impl Settings {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Telegram { .. } => "telegram",
            Self::Email { .. } => "email",
            Self::Slack {} => "slack",
            Self::Discord {} => "discord",
            Self::Webhook {} => "webhook",
        }
    }

    /// Where the stored secret would be sent. If this changes, it must be typed again:
    /// otherwise anyone who may edit the channel could read it with a server of theirs.
    pub fn destination(&self) -> String {
        match self {
            Self::Telegram { api_url, .. } => api_url.clone(),
            Self::Email {
                server,
                port,
                security,
                ..
            } => format!("{server}:{port}:{}", *security == Security::None),
            _ => String::new(),
        }
    }

    pub fn valid(&self, secret: &Secret) -> bool {
        let short = |s: &str| s.len() <= 256 && !s.chars().any(char::is_control);
        short(&secret.token)
            && match self {
                Self::Telegram { chat_id, api_url } => {
                    let id = chat_id.strip_prefix(['-', '@']).unwrap_or(chat_id);
                    let (bot, key) = secret.token.split_once(':').unwrap_or_default();
                    // The token goes into a URL path.
                    let word = |s: &str| {
                        !s.is_empty()
                            && s.bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    };
                    id.len() <= 64
                        && word(id)
                        && word(bot)
                        && word(key)
                        && (api_url.is_empty() || web_url(api_url).is_some())
                }
                Self::Email {
                    server,
                    port,
                    username,
                    from,
                    to,
                    ..
                } => {
                    let host = !server.is_empty()
                        && server
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b".-:".contains(&b));
                    host && short(server)
                        && *port > 0
                        && short(username)
                        && from.parse::<Mailbox>().is_ok()
                        && recipients(to).is_some()
                }
                Self::Slack {} | Self::Discord {} | Self::Webhook {} => {
                    web_url(&secret.url).is_some()
                }
            }
    }
}

type Outcome = Result<(), String>;

#[derive(Clone)]
pub struct Sender {
    vault: Vault,
    http: reqwest::Client,
    link: Option<Url>,
}

impl Sender {
    pub fn new(vault: Vault, link: Option<Url>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(TIMEOUT)
            // A redirect could carry the message, or a token, somewhere else.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("lightmon")
            .build()
            .expect("fixed client settings");
        Self { vault, http, link }
    }

    /// Channel ids are negated, so that a channel's secret and a user's (vault.rs)
    /// never have the same owner.
    pub fn seal(&self, channel: i64, secret: &Secret) -> Vec<u8> {
        let plain = serde_json::to_vec(secret).expect("two strings");
        self.vault.seal(-channel, &plain)
    }

    pub fn open(&self, channel: i64, sealed: &[u8]) -> Option<Secret> {
        serde_json::from_slice(&self.vault.open(-channel, sealed)?).ok()
    }

    /// The error is safe to show: it never holds a token or a webhook address.
    pub async fn send(&self, channel: &Channel, message: &Message) -> Outcome {
        let settings: Settings = serde_json::from_value(channel.config.clone())
            .map_err(|_| "the channel settings are damaged")?;
        let secret = match &channel.secret {
            Some(sealed) => self
                .open(channel.id, sealed)
                .ok_or("the stored secret cannot be decrypted; enter it again")?,
            None => Secret::default(),
        };
        let (title, text) = message.write(self.link.as_ref());
        match settings {
            Settings::Telegram { chat_id, api_url } => {
                let base = match api_url.trim_end_matches('/') {
                    "" => "https://api.telegram.org",
                    url => url,
                };
                let url = format!("{base}/bot{}/sendMessage", secret.token);
                let body = json!({
                    "chat_id": chat_id,
                    "text": cut(&format!("{title}\n\n{text}"), 4_000),
                    "link_preview_options": {"is_disabled": true},
                });
                self.post(&url, body.to_string(), None).await
            }
            Settings::Slack {} => {
                let text = format!("*{title}*\n{text}");
                let text = text
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                let body = json!({ "text": cut(&text, 10_000) });
                self.post(&secret.url, body.to_string(), None).await
            }
            Settings::Discord {} => {
                let body = json!({
                    "content": cut(&format!("**{title}**\n{text}"), 1_900),
                    "allowed_mentions": {"parse": []},
                });
                self.post(&secret.url, body.to_string(), None).await
            }
            Settings::Webhook {} => {
                let body = json!({
                    "title": title, "text": text, "host": message.host, "events": message.events,
                });
                self.post(&secret.url, body.to_string(), Some(&secret.token))
                    .await
            }
            Settings::Email {
                server,
                port,
                security,
                username,
                from,
                to,
            } => {
                let mut email = Email::builder()
                    .from(
                        from.parse()
                            .map_err(|_| "the sender address is not valid")?,
                    )
                    .subject(title);
                for to in recipients(&to).ok_or("a recipient address is not valid")? {
                    email = email.to(to);
                }
                let email = email.body(text).map_err(|e| e.to_string())?;
                type Smtp = AsyncSmtpTransport<Tokio1Executor>;
                let builder = match security {
                    Security::Tls => Smtp::relay(&server),
                    Security::Starttls => Smtp::starttls_relay(&server),
                    Security::None => Ok(Smtp::builder_dangerous(&server)),
                };
                let mut builder = builder
                    .map_err(|e| e.to_string())?
                    .port(port)
                    .timeout(Some(TIMEOUT));
                if !username.is_empty() {
                    builder = builder.credentials(Credentials::new(username, secret.token));
                }
                let sent = builder.build().send(email).await;
                sent.map(|_| ()).map_err(|e| format!("mail server: {e}"))
            }
        }
    }

    async fn post(&self, url: &str, body: String, sign: Option<&str>) -> Outcome {
        let mut request = self
            .http
            .post(url)
            .header("content-type", "application/json");
        if let Some(key) = sign.filter(|k| !k.is_empty()) {
            // The time is signed too, so that a receiver can refuse old messages.
            let time = (unix_us() / 1_000_000).to_string();
            let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).expect("any length");
            mac.update(format!("{time}.{body}").as_bytes());
            request = request.header("x-lightmon-timestamp", time).header(
                "x-lightmon-signature",
                format!("sha256={}", hex::encode(mac.finalize().into_bytes())),
            );
        }
        let response = request.body(body).send().await.map_err(|e| {
            if e.is_timeout() {
                "no answer within 20 seconds".to_string()
            } else if e.is_connect() {
                "cannot connect".to_string()
            } else {
                e.without_url().to_string()
            }
        })?;
        let status = response.status();
        match status.is_success() {
            true => Ok(()),
            false => Err(format!("answered with status {status}")),
        }
    }
}

fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

/// A value with the unit its metric name says.
fn reading(metric: &str, value: f64) -> Option<String> {
    let unit = |u: &str| Some(format!("{value:.1}{u}"));
    if metric == "offline" {
        return Some(format!("no data for {} min", (value / 60.0).ceil()));
    }
    // Those only say yes or no.
    if metric.ends_with("_ok") {
        return None;
    }
    if metric.contains("percent") {
        return unit("%");
    }
    if metric.ends_with("celsius") {
        return unit(" °C");
    }
    if metric.contains("bytes") {
        let power = (value.max(1.0).log2() / 10.0).floor().clamp(0.0, 5.0);
        let names = ["B", "KiB", "MiB", "GiB", "TiB", "PiB"];
        let per = if metric.ends_with("per_second") {
            "/s"
        } else {
            ""
        };
        return Some(format!(
            "{:.1} {}{per}",
            value / 1024f64.powf(power),
            names[power as usize]
        ));
    }
    Some(format!("{}", (value * 100.0).round() / 100.0))
}

impl Message {
    fn write(&self, link: Option<&Url>) -> (String, String) {
        let host = self.host.as_deref().unwrap_or("lightmon");
        let worst = |e: &&Event| e.severity == "crit" && e.kind != "resolved";
        let title = match self.events.as_slice() {
            [one] => format!("{}: {host}: {}", one.word(), one.name()),
            many => {
                let state = match (
                    many.iter().find(worst),
                    many.iter().all(|e| e.kind == "resolved"),
                ) {
                    (Some(_), _) => "CRITICAL",
                    (None, true) => "Resolved",
                    (None, false) => "Warning",
                };
                format!("{state}: {host}: {} alerts", many.len())
            }
        };
        let mut lines = Vec::new();
        for event in &self.events {
            if self.events.len() > 1 {
                lines.push(format!("{}: {}", event.word(), event.name()));
            }
            let value = event
                .metric
                .as_deref()
                .zip(event.value)
                .and_then(|(m, v)| reading(m, v));
            if let Some(value) = value.filter(|_| event.kind != "resolved") {
                lines.push(format!("Now: {value}"));
            }
            if !event.detail.is_empty() {
                lines.push(event.detail.clone());
            }
            lines.push(format!("Since {}", utc(event.started)));
            lines.push(String::new());
        }
        if let Some(link) = link.and_then(|l| l.join("/alerts").ok()) {
            lines.push(link.to_string());
        }
        // Nothing an agent reports may start a new line in a header.
        let title = title.chars().filter(|c| !c.is_control()).collect();
        (title, lines.join("\n").trim_end().to_string())
    }
}

impl Event {
    fn word(&self) -> &'static str {
        match (self.kind.as_str(), self.severity.as_str()) {
            ("resolved", _) => "Resolved",
            (_, "crit") => "CRITICAL",
            _ => "Warning",
        }
    }

    fn name(&self) -> String {
        let labels: Vec<_> = self.labels.values().map(String::as_str).collect();
        let still = match self.kind.as_str() {
            "repeat" => ", still open",
            "escalated" => ", open for an hour and not acknowledged",
            _ => "",
        };
        match labels.as_slice() {
            [] => format!("{}{still}", self.title),
            labels => format!("{} ({}){still}", self.title, labels.join(", ")),
        }
    }
}

/// `2026-12-23 02:07 UTC`, by the days-from-civil algorithm.
pub(crate) fn utc(epoch: i64) -> String {
    let days = epoch.div_euclid(86_400) + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let year = yoe + era * 400 + i64::from(month <= 2);
    let second = epoch.rem_euclid(86_400);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        second / 3_600,
        second % 3_600 / 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, metric: &str, value: f64) -> Event {
        Event {
            kind: kind.into(),
            severity: "crit".into(),
            title: "Disk above 90%".into(),
            detail: String::new(),
            labels: BTreeMap::from([("mount".into(), "/data\nBcc: x".into())]),
            metric: Some(metric.into()),
            value: Some(value),
            started: 1_797_966_097,
        }
    }

    #[test]
    fn wording() {
        let mut message = Message {
            host: Some("db".into()),
            events: vec![event("firing", "disk_percent", 93.44)],
        };
        let link = Url::parse("https://m.example").unwrap();
        let (title, text) = message.write(Some(&link));
        assert_eq!(
            title, "CRITICAL: db: Disk above 90% (/dataBcc: x)",
            "one line"
        );
        assert_eq!(
            text,
            "Now: 93.4%\nSince 2026-12-22 19:01 UTC\n\nhttps://m.example/alerts"
        );
        message.events.push(event("resolved", "service_ok", 1.0));
        assert_eq!(message.write(None).0, "CRITICAL: db: 2 alerts");
        assert_eq!(reading("offline", 61.0).unwrap(), "no data for 2 min");
        assert_eq!(
            reading("net_rx_bytes_per_second", 2048.0).unwrap(),
            "2.0 KiB/s"
        );
        assert_eq!(reading("array_ok", 0.0), None);
        assert_eq!(utc(951_782_400), "2000-02-29 00:00 UTC");
    }

    #[test]
    fn channel_settings_are_checked() {
        let check = |config: Value, secret: Value| {
            let secret: Secret = serde_json::from_value(secret).unwrap();
            serde_json::from_value::<Settings>(config).is_ok_and(|s| s.valid(&secret))
        };
        let telegram = |chat: &str, token: &str| {
            check(
                json!({"kind": "telegram", "chat_id": chat}),
                json!({"token": token}),
            )
        };
        assert!(telegram("-1001234", "123:abc_DEF"));
        assert!(!telegram("-1001234", ""));
        assert!(
            !telegram("-1001234", "123:abc/../x"),
            "would change the path"
        );
        assert!(!telegram("a b", "123:abc"));
        for kind in ["slack", "discord", "webhook"] {
            let url = |url: &str| check(json!({"kind": kind}), json!({"url": url}));
            assert!(url("https://hooks.example/x"));
            for bad in ["", "ftp://x/y", "file:///etc/passwd", "hooks.example"] {
                assert!(!url(bad), "{kind} {bad}");
            }
        }
        let email = |server: &str, to: &str| {
            check(
                json!({"kind": "email", "server": server, "port": 587, "security": "starttls",
                    "from": "a@example.com", "to": to}),
                json!({}),
            )
        };
        assert!(email("smtp.example.com", "a@example.com, b@example.com"));
        assert!(!email("smtp.example.com", "nobody"));
        assert!(!email("smtp.example.com/x", "a@example.com"));
        assert!(!check(
            json!({"kind": "slack", "extra": 1}),
            json!({"url": "https://a.b"})
        ));
    }
}
