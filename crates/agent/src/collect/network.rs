//! Traffic, errors and drops per network interface.

use super::{Batch, Collector, Rates, Root};

pub struct NetworkCollector {
    root: Root,
    rates: Rates,
    /// Outside Linux, where there is no `/proc/net/dev`.
    fallback: Option<sysinfo::Networks>,
}

impl NetworkCollector {
    pub fn new(root: Root) -> Self {
        let fallback = (!root.exists("proc/net/dev"))
            .then(|| sysinfo::Networks::new_with_refreshed_list().ok())
            .flatten();
        Self {
            root,
            rates: Rates::default(),
            fallback,
        }
    }
}

/// `(name, [rx bytes, rx errors, rx drops, tx bytes, tx errors, tx drops])`
fn parse(line: &str) -> Option<(&str, [f64; 6])> {
    let (name, rest) = line.split_once(':')?;
    let n: Vec<f64> = rest
        .split_whitespace()
        .map_while(|f| f.parse().ok())
        .collect();
    let name = name.trim();
    // One end of each container's cable: its traffic is counted per container.
    let skip = name.starts_with("veth");
    (n.len() >= 16 && !skip).then(|| (name, [n[0], n[2], n[3], n[8], n[10], n[11]]))
}

impl Collector for NetworkCollector {
    fn collect(&mut self, out: &mut Batch) {
        if let Some(networks) = &mut self.fallback {
            networks.refresh(true);
            for (name, net) in &*networks {
                let iface = name.to_string_lossy();
                let rx = net.received() as f64 / out.seconds;
                let tx = net.transmitted() as f64 / out.seconds;
                out.push_labeled("net_rx_bytes_per_second", "iface", &iface, rx);
                out.push_labeled("net_tx_bytes_per_second", "iface", &iface, tx);
            }
            return;
        }
        let text = self.root.text("proc/net/dev").unwrap_or_default();
        for (iface, [rx, rx_errors, rx_drops, tx, tx_errors, tx_drops]) in
            text.lines().filter_map(parse)
        {
            for (name, value) in [
                ("net_rx_bytes_per_second", rx),
                ("net_tx_bytes_per_second", tx),
                ("net_errors_per_second", rx_errors + tx_errors),
                ("net_drops_per_second", rx_drops + tx_drops),
            ] {
                let rate = self
                    .rates
                    .per_second(format!("{iface} {name}"), value, out.seconds);
                out.push_some(name, "iface", iface, rate);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::fs::Tree, *};

    const HEAD: &str = "Inter-|   Receive                                                |  Transmit\n face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n";

    #[test]
    fn interface_rates() {
        let tree = Tree::new(&[(
            "proc/net/dev",
            &format!(
                "{HEAD}  eth0: 1000 10 1 2 0 0 0 0 2000 20 3 4 0 0 0 0\nveth12: 1 1 0 0 0 0 0 0 1 1 0 0 0 0 0 0\n"
            ),
        )]);
        let mut collector = NetworkCollector::new(tree.0.clone());
        collector.collect(&mut Batch::new(10.0));
        tree.write(
            "proc/net/dev",
            &format!("{HEAD}  eth0: 6000 10 11 2 0 0 0 0 2100 20 3 24 0 0 0 0\nveth12: 9 1 0 0 0 0 0 0 1 1 0 0 0 0 0 0\n"),
        );
        let mut out = Batch::new(10.0);
        collector.collect(&mut out);
        let got: Vec<_> = out
            .samples
            .iter()
            .map(|s| (s.name.as_str(), s.labels["iface"].as_str(), s.value))
            .collect();
        assert_eq!(
            got,
            [
                ("net_rx_bytes_per_second", "eth0", 500.0),
                ("net_tx_bytes_per_second", "eth0", 10.0),
                ("net_errors_per_second", "eth0", 1.0),
                ("net_drops_per_second", "eth0", 2.0),
            ]
        );
    }
}
