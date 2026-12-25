//! What an admin asks agents to check. Both sides refuse what is not valid here: the
//! server when it is saved, the agent before it opens a connection.

use serde::{Deserialize, Serialize};
use url::{Host, Url};

/// Per host, and in total on the server.
pub const MAX_CHECKS: usize = 100;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// `http://` or `https://`: an answer below 400, with a valid certificate.
    Http,
    /// `host:port`: a connection.
    Tcp,
    /// A host: ICMP echo.
    Ping,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub id: i64,
    pub name: String,
    pub kind: Kind,
    pub address: String,
}

fn host(text: &str) -> bool {
    let name = |h: &str| match Host::parse(h) {
        // As typed: no other spelling, spaces or percent codes that become a host.
        Ok(Host::Domain(d)) => d == h.to_ascii_lowercase(),
        Ok(Host::Ipv4(ip)) => ip.to_string() == h,
        _ => false,
    };
    !text.is_empty() && (text.parse::<std::net::Ipv6Addr>().is_ok() || name(text))
}

/// `host:port`, or `[address]:port` for IPv6.
pub fn host_port(text: &str) -> Option<(&str, u16)> {
    let (name, port) = text.rsplit_once(':')?;
    let port = port.parse().ok().filter(|p| *p != 0)?;
    let bare = name.strip_prefix('[').and_then(|n| n.strip_suffix(']'));
    let fine = match bare {
        Some(ip) => ip.parse::<std::net::Ipv6Addr>().is_ok(),
        None => !name.contains(':') && host(name),
    };
    fine.then_some((bare.unwrap_or(name), port))
}

impl Kind {
    pub fn accepts(self, address: &str) -> bool {
        if address.len() > 500 || address.chars().any(|c| c.is_control() || c == ' ') {
            return false;
        }
        match self {
            // Credentials would be shown to everybody who sees the check.
            Self::Http => Url::parse(address).is_ok_and(|u| {
                matches!(u.scheme(), "http" | "https")
                    && u.has_host()
                    && u.username().is_empty()
                    && u.password().is_none()
            }),
            Self::Tcp => host_port(address).is_some(),
            Self::Ping => host(address),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for (kind, good) in [
            (Kind::Http, "http://127.0.0.1:3000/health?full=1"),
            (Kind::Http, "https://[::1]/"),
            (Kind::Tcp, "db.internal:5432"),
            (Kind::Tcp, "[::1]:22"),
            (Kind::Ping, "1.1.1.1"),
            (Kind::Ping, "Gateway"),
            (Kind::Ping, "fe80::1"),
        ] {
            assert!(kind.accepts(good), "{good}");
        }
        for (kind, bad) in [
            (Kind::Http, "ftp://example.com"),
            (Kind::Http, "file:///etc/passwd"),
            (Kind::Http, "example.com"),
            (Kind::Http, "https://user:secret@example.com"),
            (Kind::Http, "https://exam ple.com"),
            (Kind::Tcp, "example.com"),
            (Kind::Tcp, "example.com:0"),
            (Kind::Tcp, "example.com:70000"),
            (Kind::Tcp, "::1:22"),
            (Kind::Tcp, "http://example.com:80"),
            (Kind::Ping, ""),
            (Kind::Ping, "-c 1"),
            (Kind::Ping, "example.com:80"),
            (Kind::Ping, "a/b"),
            (Kind::Ping, "a\nb"),
            (Kind::Ping, "0x7f.1"),
        ] {
            assert!(!kind.accepts(bad), "{bad}");
        }
        assert!(!Kind::Http.accepts(&format!("http://a/{}", "x".repeat(500))));
    }
}
