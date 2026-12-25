//! ICMP echo, and the time to the lightmon server.

use std::{
    io,
    net::{IpAddr, SocketAddr, UdpSocket as StdUdpSocket},
    time::{Duration, Instant},
};

use rustix::{
    io::{Errno, FdFlags, fcntl_setfd},
    net::{AddressFamily, SocketType, ipproto, socket},
};
use tokio::{
    net::{TcpStream, UdpSocket, lookup_host},
    time::{sleep, timeout},
};

use super::{Batch, Source};

const PINGS: u16 = 5;
const GAP: Duration = Duration::from_millis(200);
const PATIENCE: Duration = Duration::from_secs(1);
const CONNECT_PATIENCE: Duration = Duration::from_secs(5);

pub enum Ping {
    /// Average time of the replies, and how many of [`PINGS`] got none.
    Sent { ms: Option<f64>, lost: u16 },
    /// Neither a kind of socket this user may open.
    NotAllowed,
}

impl Ping {
    pub fn loss_percent(lost: u16) -> f64 {
        f64::from(lost) * 100.0 / f64::from(PINGS)
    }
}

/// The first address of `host`, without its time in what is measured.
pub async fn resolve(host: &str, port: u16) -> io::Result<SocketAddr> {
    let found = timeout(CONNECT_PATIENCE, lookup_host((host, port))).await;
    let mut all = found.map_err(|_| io::Error::other("the name server does not answer"))??;
    all.next()
        .ok_or(io::Error::other("no address for this name"))
}

pub async fn connect_ms(host: &str, port: u16) -> io::Result<f64> {
    let address = resolve(host, port).await?;
    let start = Instant::now();
    let connected = timeout(CONNECT_PATIENCE, TcpStream::connect(address)).await;
    connected.map_err(|_| io::Error::other("no answer in time"))??;
    Ok(start.elapsed().as_secs_f64() * 1000.0)
}

/// The image gives the program this right without using it; it is on only while a socket
/// is opened.
#[cfg(target_os = "linux")]
fn use_raw_sockets(on: bool) {
    use rustix::thread::{CapabilitySet, capabilities, set_capabilities};
    if let Ok(mut sets) = capabilities(None)
        && sets.permitted.contains(CapabilitySet::NET_RAW)
    {
        sets.effective.set(CapabilitySet::NET_RAW, on);
        let _ = set_capabilities(None, sets);
    }
}

#[cfg(not(target_os = "linux"))]
fn use_raw_sockets(_: bool) {}

/// The kernel lets some groups ping (`net.ipv4.ping_group_range`), and `CAP_NET_RAW` all.
fn open(ip: IpAddr) -> io::Result<Option<UdpSocket>> {
    let (family, protocol) = match ip {
        IpAddr::V4(_) => (AddressFamily::INET, ipproto::ICMP),
        IpAddr::V6(_) => (AddressFamily::INET6, ipproto::ICMPV6),
    };
    for kind in [SocketType::DGRAM, SocketType::RAW] {
        use_raw_sockets(kind == SocketType::RAW);
        let opened = socket(family, kind, Some(protocol));
        use_raw_sockets(false);
        match opened {
            Ok(fd) => {
                fcntl_setfd(&fd, FdFlags::CLOEXEC)?;
                // Not UDP, but connect, send and receive are the same calls.
                let socket = StdUdpSocket::from(fd);
                socket.set_nonblocking(true)?;
                socket.connect((ip, 0))?;
                return UdpSocket::from_std(socket).map(Some);
            }
            Err(Errno::ACCESS | Errno::PERM) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(None)
}

/// Type, code, checksum, identifier (the kernel may set its own), number, `mark`.
fn request(v6: bool, number: u16, mark: [u8; 8]) -> [u8; 16] {
    let mut packet = [0; 16];
    packet[0] = if v6 { 128 } else { 8 };
    packet[6..8].copy_from_slice(&number.to_be_bytes());
    packet[8..].copy_from_slice(&mark);
    // For IPv6 the kernel fills it in, as it covers the addresses too.
    if !v6 {
        let sum: u32 = packet
            .chunks(2)
            .map(|c| u32::from(u16::from_be_bytes([c[0], c[1]])))
            .sum();
        let folded = (sum & 0xffff) + (sum >> 16);
        let folded = (folded & 0xffff) + (folded >> 16);
        packet[2..4].copy_from_slice(&(!(folded as u16)).to_be_bytes());
    }
    packet
}

/// A raw socket also gets the pings of others, and an IPv4 header in front.
fn is_reply(v6: bool, received: &[u8], sent: &[u8; 16]) -> bool {
    let header = match received.first() {
        Some(first) if !v6 && first >> 4 == 4 => usize::from(first & 15) * 4,
        _ => 0,
    };
    let Some(packet) = received.get(header..) else {
        return false;
    };
    let kind = if v6 { 129 } else { 0 };
    packet.first() == Some(&kind) && packet.get(6..16) == Some(&sent[6..])
}

pub async fn ping(host: &str) -> io::Result<Ping> {
    let ip = resolve(host, 0).await?.ip();
    let Some(socket) = open(ip)? else {
        return Ok(Ping::NotAllowed);
    };
    let v6 = ip.is_ipv6();
    // Tells our replies from those of other pings to the same host.
    let now = std::time::SystemTime::UNIX_EPOCH.elapsed();
    let clock = now.map_or(0, |d| d.as_nanos() as u64);
    let mark = (clock ^ (u64::from(std::process::id()) << 48)).to_be_bytes();
    let mut times = Vec::new();
    for number in 0..PINGS {
        if number > 0 {
            sleep(GAP).await;
        }
        let packet = request(v6, number, mark);
        let start = Instant::now();
        // "No route" and "unreachable" are lost pings too.
        let answered = timeout(PATIENCE, async {
            socket.send(&packet).await.ok()?;
            let mut buffer = [0; 256];
            loop {
                let n = socket.recv(&mut buffer).await.ok()?;
                if is_reply(v6, &buffer[..n], &packet) {
                    return Some(start.elapsed().as_secs_f64() * 1000.0);
                }
            }
        });
        times.extend(answered.await.ok().flatten());
    }
    let got = times.len();
    Ok(Ping::Sent {
        ms: (got > 0).then(|| times.iter().sum::<f64>() / got as f64),
        lost: PINGS - got as u16,
    })
}

/// Time to open a connection to the lightmon server, or to the proxy in front of it.
pub struct ServerLatency {
    pub host: String,
    pub port: u16,
}

impl Source for ServerLatency {
    const EVERY: Duration = Duration::from_secs(30);

    async fn read(&mut self, out: &mut Batch) {
        if let Ok(ms) = connect_ms(&self.host, self.port).await {
            out.push("server_latency_ms", ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets() {
        let sent = request(false, 3, *b"lightmon");
        // The sum over a packet with a right checksum is all ones.
        let sum: u32 = sent
            .chunks(2)
            .map(|c| u32::from(u16::from_be_bytes([c[0], c[1]])))
            .sum();
        assert_eq!((sum & 0xffff) + (sum >> 16), 0xffff);

        let mut reply = sent;
        reply[0] = 0;
        reply[4..6].copy_from_slice(&[9, 9]); // the kernel's own identifier
        assert!(is_reply(false, &reply, &sent));
        let mut raw = vec![0x45; 20];
        raw.extend(reply);
        assert!(is_reply(false, &raw, &sent));
        assert!(!is_reply(false, &sent, &sent), "our own request");
        assert!(!is_reply(false, &request(false, 4, *b"lightmon"), &sent));
        for cut in 0..reply.len() {
            assert!(!is_reply(false, &reply[..cut], &sent));
        }
        assert!(!is_reply(false, &[0x4f; 8], &sent));
    }

    #[tokio::test]
    async fn this_machine_answers() {
        match ping("127.0.0.1").await.unwrap() {
            Ping::Sent { ms, lost } => {
                assert_eq!(lost, 0);
                assert!(ms.unwrap() < 1_000.0);
            }
            // Some build machines do not let users ping.
            Ping::NotAllowed => {}
        }
        assert!(ping("no-such-host.invalid").await.is_err());
    }
}
