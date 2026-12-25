//! `/etc/lightmon/agent.toml`, all of it optional. Only an admin of the host can
//! change it. The server may ask for checks of addresses, unless this says no.

use std::{env, fs, io::ErrorKind};

use anyhow::{Context, Result, ensure};
use serde::Deserialize;

#[derive(Deserialize, Debug, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    /// Addresses of nginx `stub_status`. Unset: the usual ones are tried.
    pub nginx: Option<Vec<String>>,
    /// Addresses of Caddy's `/metrics`. Unset: `http://127.0.0.1:2019/metrics`.
    pub caddy: Option<Vec<String>>,
    /// PHP-FPM status pages, `http://...` or `fcgi:<socket or host:port>/<path>`.
    /// Unset: the pools in the PHP configuration.
    pub php_fpm: Option<Vec<String>>,
    /// Addresses that should answer, with a valid certificate if `https://`.
    pub checks: Vec<String>,
    /// Also check the addresses that admins of the server choose.
    pub remote_checks: bool,
    /// Log files, with `*` allowed in the file name. Unset: those of web servers.
    pub logs: Option<Vec<String>>,
    /// Least important level to send.
    pub log_level: LogLevel,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            nginx: None,
            caddy: None,
            php_fpm: None,
            checks: Vec::new(),
            remote_checks: true,
            logs: None,
            log_level: LogLevel::default(),
        }
    }
}

#[derive(Deserialize, Default, Debug, PartialEq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum LogLevel {
    /// Send no logs at all.
    Off = -1,
    Error = 3,
    Warning = 4,
    Notice = 5,
    #[default]
    Info = 6,
    Debug = 7,
}

impl Settings {
    pub fn load() -> Result<Self> {
        let path = env::var("LIGHTMON_CONFIG");
        let path = path.unwrap_or_else(|_| "/etc/lightmon/agent.toml".into());
        match fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text).with_context(|| path),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e).with_context(|| path),
        }
    }

    fn parse(text: &str) -> Result<Self> {
        let settings: Self = toml::from_str(text)?;
        let http = |url: &str| {
            reqwest::Url::parse(url)
                .is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
        };
        let pages = settings.nginx.iter().chain(&settings.caddy).flatten();
        for url in pages.chain(&settings.checks) {
            ensure!(http(url), "not an http address: {url}");
        }
        for url in settings.php_fpm.iter().flatten() {
            let fcgi = url.strip_prefix("fcgi:").is_some_and(|u| u.contains('/'));
            ensure!(fcgi || http(url), "not a PHP-FPM status address: {url}");
        }
        for file in settings.logs.iter().flatten() {
            ensure!(file.starts_with('/'), "not a full path: {file}");
        }
        ensure!(settings.checks.len() <= 100, "more than 100 checks");
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_refuses() {
        assert_eq!(Settings::parse("").unwrap(), Settings::default());
        let text = r#"
            nginx = []
            php_fpm = ["fcgi:/run/php/fpm.sock/status", "http://127.0.0.1/fpm"]
            checks = ["https://example.com/"]
            remote_checks = false
        "#;
        let settings = Settings::parse(text).unwrap();
        assert_eq!(settings.nginx, Some(vec![]));
        assert_eq!(settings.caddy, None);
        assert_eq!(settings.checks.len(), 1);
        assert!(!settings.remote_checks);
        for bad in [
            r#"checks = ["file:///etc/passwd"]"#,
            r#"php_fpm = ["/run/php.sock"]"#,
            r#"chekcs = []"#,
            r#"logs = ["app.log"]"#,
            r#"log_level = "loud""#,
        ] {
            assert!(Settings::parse(bad).is_err(), "{bad}");
        }
    }
}
