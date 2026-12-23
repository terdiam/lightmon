//! What the machine is made of. Changes rarely, so it is read once an hour.

use std::time::Duration;

use lightmon_protocol::state::{BlockDevice, Interface, Inventory};

use super::{Batch, Root, Source, clip, probe, run};

pub struct InventorySource(pub Root);

impl Source for InventorySource {
    const EVERY: Duration = Duration::from_secs(3_600);

    async fn read(&mut self, out: &mut Batch) {
        let mut inventory = read(&self.0);
        if let Some(serial) = probe::load().and_then(|p| p.serial) {
            inventory.serial = clip(&serial, 80);
        }
        // `lspci` knows the names behind the numeric ids.
        if let Some(text) = run("lspci", &[]).await {
            let pci = text.lines().filter_map(|l| l.split_once(' '));
            inventory
                .devices
                .extend(pci.map(|(_, device)| clip(device, 160)));
        }
        inventory.devices.truncate(200);
        out.state.inventory = Some(inventory);
    }
}

fn read(root: &Root) -> Inventory {
    let dmi = |f: &str| {
        root.text(&format!("sys/class/dmi/id/{f}"))
            .map_or(String::new(), |t| clip(&t, 80))
    };
    let cpuinfo = root.text("proc/cpuinfo").unwrap_or_default();
    let field = |name: &str| {
        cpuinfo.lines().find_map(|l| {
            let (key, value) = l.split_once(':')?;
            (key.trim() == name).then(|| clip(value, 80))
        })
    };
    let cores = cpuinfo
        .lines()
        .filter(|l| l.starts_with("processor"))
        .count();
    let meminfo = root.text("proc/meminfo").unwrap_or_default();
    let memory = meminfo.lines().find_map(|l| {
        let kib = l.strip_prefix("MemTotal:")?.trim().strip_suffix(" kB")?;
        kib.trim().parse::<u64>().ok()
    });

    let mut disks = Vec::new();
    for name in root.names("sys/block") {
        let virtual_ = ["loop", "ram", "zram", "nbd", "dm-", "md", "sr", "zd"];
        if virtual_.iter().any(|p| name.starts_with(p)) {
            continue;
        }
        let text = |f: &str| root.text(&format!("sys/block/{name}/{f}"));
        let size = text("size").and_then(|s| s.parse::<u64>().ok());
        if let Some(sectors) = size.filter(|s| *s > 0) {
            disks.push(BlockDevice {
                model: text("device/model")
                    .or_else(|| text("device/name"))
                    .map_or(String::new(), |m| clip(&m, 80)),
                size_bytes: sectors.saturating_mul(512),
                rotational: text("queue/rotational").as_deref() == Some("1"),
                name,
            });
        }
    }

    let mut interfaces = Vec::new();
    for name in root.names("sys/class/net") {
        if name == "lo" || name.starts_with("veth") {
            continue;
        }
        let text = |f: &str| root.text(&format!("sys/class/net/{name}/{f}"));
        interfaces.push(Interface {
            mac: text("address").map_or(String::new(), |m| clip(&m, 40)),
            up: text("operstate").as_deref() == Some("up"),
            // -1 when there is no link.
            speed_mbps: text("speed").and_then(|s| s.parse().ok()),
            name,
        });
    }
    disks.truncate(200);
    interfaces.truncate(100);

    let usb = root.names("sys/bus/usb/devices").into_iter();
    let devices = usb
        .filter_map(|d| {
            let text = |f: &str| root.text(&format!("sys/bus/usb/devices/{d}/{f}"));
            let maker = text("manufacturer").unwrap_or_default();
            Some(clip(&format!("USB {maker} {}", text("product")?), 160))
        })
        .collect();

    Inventory {
        vendor: dmi("sys_vendor"),
        product: dmi("product_name"),
        board: dmi("board_name"),
        bios: dmi("bios_version"),
        serial: String::new(),
        cpu: field("model name")
            .or_else(|| field("Model"))
            .or_else(|| {
                let model = root.text("proc/device-tree/model")?;
                Some(clip(&model, 80))
            })
            .unwrap_or_default(),
        cores: cores as u32,
        memory_bytes: memory.unwrap_or(0).saturating_mul(1024),
        disks,
        interfaces,
        devices,
    }
}

#[cfg(test)]
mod tests {
    use super::{super::fs::Tree, *};

    #[test]
    fn reads_what_is_there() {
        let tree = Tree::new(&[
            ("sys/class/dmi/id/sys_vendor", "Dell Inc.\n"),
            ("sys/class/dmi/id/product_name", "PowerEdge R740\n"),
            (
                "proc/cpuinfo",
                "processor\t: 0\nmodel name\t: Intel(R) Xeon(R) Gold 6130\nprocessor\t: 1\nmodel name\t: Intel(R) Xeon(R) Gold 6130\n",
            ),
            ("proc/meminfo", "MemTotal:       16384 kB\nMemFree: 1 kB\n"),
            ("sys/block/sda/size", "2048\n"),
            ("sys/block/sda/device/model", "PERC H740P\n"),
            ("sys/block/sda/queue/rotational", "1\n"),
            ("sys/block/loop0/size", "8\n"),
            ("sys/block/sr0/size", "8\n"),
            ("sys/class/net/eno1/address", "aa:bb:cc:dd:ee:ff\n"),
            ("sys/class/net/eno1/operstate", "up\n"),
            ("sys/class/net/eno1/speed", "10000\n"),
            ("sys/class/net/eno2/speed", "-1\n"),
            ("sys/class/net/lo/speed", "1\n"),
            ("sys/bus/usb/devices/1-1/product", "Keyboard\n"),
            ("sys/bus/usb/devices/1-1/manufacturer", "Logitech\n"),
        ]);
        let got = read(&tree.0);
        assert_eq!(got.vendor, "Dell Inc.");
        assert_eq!(got.cpu, "Intel(R) Xeon(R) Gold 6130");
        assert_eq!((got.cores, got.memory_bytes), (2, 16 * 1024 * 1024));
        assert_eq!(got.disks.len(), 1);
        assert_eq!(got.disks[0].size_bytes, 1024 * 1024);
        assert_eq!(got.interfaces[0].speed_mbps, Some(10_000));
        assert_eq!(got.interfaces[1].speed_mbps, None);
        assert_eq!(got.devices, ["USB Logitech Keyboard"]);
    }
}
