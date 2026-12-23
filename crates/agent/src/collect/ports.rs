//! Ports that programs listen on.

use std::{collections::BTreeMap, time::Duration};

use lightmon_protocol::state::Port;

use super::{Batch, Root, Source, clip, probe};

pub struct Ports(pub Root);

pub struct Listening {
    protocol: &'static str,
    address: String,
    port: u16,
    uid: u32,
    pub inode: u64,
    public: bool,
}

impl Source for Ports {
    const EVERY: Duration = Duration::from_secs(30);

    async fn read(&mut self, out: &mut Batch) {
        let sockets = probe::load().unwrap_or_default().sockets;
        let users = users(&self.0);
        let mut found = BTreeMap::new();
        for l in listening(&self.0, "proc/net") {
            // Several workers can share one port.
            found
                .entry((l.port, l.protocol, l.address.clone()))
                .or_insert(Port {
                    protocol: l.protocol.into(),
                    address: l.address,
                    port: l.port,
                    process: sockets.get(&l.inode).cloned().unwrap_or_default(),
                    user: users.get(&l.uid).cloned().unwrap_or(l.uid.to_string()),
                    public: l.public,
                });
        }
        if !self.0.exists("proc/net/tcp") {
            return;
        }
        out.push("ports_listening", found.len() as f64);
        out.state.ports = Some(found.into_values().take(1_000).collect());
    }
}

pub fn users(root: &Root) -> BTreeMap<u32, String> {
    let passwd = root.text("etc/passwd").unwrap_or_default();
    let users = passwd.lines().filter_map(|l| {
        let mut f = l.split(':');
        let name = f.next()?;
        Some((f.nth(1)?.parse().ok()?, clip(name, 60)))
    });
    users.collect()
}

pub fn listening(root: &Root, dir: &str) -> Vec<Listening> {
    let mut all = Vec::new();
    for (file, protocol) in [
        ("tcp", "tcp"),
        ("tcp6", "tcp"),
        ("udp", "udp"),
        ("udp6", "udp"),
    ] {
        let text = root.text(&format!("{dir}/{file}")).unwrap_or_default();
        all.extend(text.lines().skip(1).filter_map(|l| parse(l, protocol)));
    }
    all
}

fn parse(line: &str, protocol: &'static str) -> Option<Listening> {
    let f: Vec<&str> = line.split_whitespace().collect();
    // 0A is LISTEN. UDP has no such state: 07 with no peer is a server.
    let listens = match protocol {
        "tcp" => *f.get(3)? == "0A",
        _ => *f.get(3)? == "07" && f.get(2)?.ends_with(":0000"),
    };
    let (address, port) = f.get(1)?.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    // Clients of UDP services use a random high port.
    if !listens || (protocol == "udp" && port >= 32_768) {
        return None;
    }
    let ip = address_of(address)?;
    Some(Listening {
        protocol,
        port,
        uid: f.get(7)?.parse().ok()?,
        inode: f.get(9)?.parse().ok()?,
        public: !ip.to_canonical().is_loopback(),
        address: ip.to_string(),
    })
}

/// The kernel prints addresses as 32-bit words in the byte order of the machine.
fn address_of(hex: &str) -> Option<std::net::IpAddr> {
    let words: Vec<u8> = hex
        .as_bytes()
        .chunks(8)
        .filter_map(|w| u32::from_str_radix(std::str::from_utf8(w).ok()?, 16).ok())
        .flat_map(u32::to_ne_bytes)
        .collect();
    if let Ok(v4) = <[u8; 4]>::try_from(words.as_slice()) {
        return Some(v4.into());
    }
    Some(<[u8; 16]>::try_from(words.as_slice()).ok()?.into())
}

#[cfg(test)]
mod tests {
    use super::{super::fs::Tree, *};

    #[tokio::test]
    async fn listening_sockets_only() {
        let tree = Tree::new(&[
            (
                "proc/net/tcp",
                "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:1538 00000000:0000 0A 00000000:00000000 00:00000000 00000000   107        0 915 1 0 100 0 0 10 0\n   1: 00000000:0016 00000000:0000 0A 00000000:00000000 00:00000000 00000000     0        0 901 1 0 100 0 0 10 0\n   2: 0100007F:9C40 0100007F:1538 01 00000000:00000000 00:00000000 00000000     0        0 950 1 0 100 0 0 10 0\ngarbage\n",
            ),
            (
                "proc/net/tcp6",
                "head\n   0: 00000000000000000000000001000000:0277 00000000000000000000000000000000:0000 0A 0:0 0:0 0 0 0 902 1\n",
            ),
            (
                "proc/net/udp",
                "head\n   0: 00000000:0044 00000000:0000 07 0:0 0:0 0 101 0 903 1\n   1: 00000000:C001 00000000:0000 07 0:0 0:0 0 101 0 904 1\n",
            ),
            (
                "etc/passwd",
                "root:x:0:0::/root:/bin/sh\npostgres:x:107:1::/:/bin/sh\n",
            ),
        ]);
        let mut out = Batch::new(1.0);
        Ports(tree.0.clone()).read(&mut out).await;
        let got: Vec<_> = out
            .state
            .ports
            .unwrap()
            .into_iter()
            .map(|p| (p.port, p.protocol, p.address, p.user, p.public))
            .collect();
        let row = |port, protocol: &str, address: &str, user: &str, public| {
            (port, protocol.into(), address.into(), user.into(), public)
        };
        assert_eq!(
            got,
            [
                row(22, "tcp", "0.0.0.0", "root", true),
                row(68, "udp", "0.0.0.0", "101", true),
                row(631, "tcp", "::1", "root", false),
                row(5432, "tcp", "127.0.0.1", "postgres", false),
            ]
        );
    }
}
