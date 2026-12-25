//! Space and inodes per mounted filesystem, traffic per block device.

use std::{collections::HashSet, fs, os::unix::fs::MetadataExt};

use sysinfo::Disks;

use super::{Batch, Collector, Rates, Root};

pub struct DiskCollector {
    disks: Disks,
    root: Root,
    rates: Rates,
}

impl DiskCollector {
    pub fn new(root: Root) -> Result<Self, sysinfo::Error> {
        Ok(Self {
            disks: Disks::new_with_refreshed_list()?,
            root,
            rates: Rates::default(),
        })
    }

    fn devices(&mut self, out: &mut Batch) {
        let Some(text) = self.root.text("proc/diskstats") else {
            return;
        };
        for line in text.lines() {
            let Some(device) = Device::parse(line) else {
                continue;
            };
            // Whole disks only: partitions would count the same bytes twice.
            if !self.root.exists(&format!("sys/block/{}", device.name)) {
                continue;
            }
            let name = device.name;
            let mut rate = |key: &str, value: f64| {
                self.rates
                    .per_second(format!("{name} {key}"), value, out.seconds)
            };
            // The kernel counts sectors of 512 bytes, whatever the disk uses.
            let read = rate("rb", device.sectors_read * 512.0);
            let written = rate("wb", device.sectors_written * 512.0);
            let reads = rate("r", device.reads);
            let writes = rate("w", device.writes);
            let waited = rate("ms", device.wait_ms);
            let busy = rate("busy", device.busy_ms);
            out.push_some("disk_io_read_bytes_per_second", "device", name, read);
            out.push_some("disk_io_write_bytes_per_second", "device", name, written);
            out.push_some("disk_io_reads_per_second", "device", name, reads);
            out.push_some("disk_io_writes_per_second", "device", name, writes);
            out.push_some(
                "disk_io_busy_percent",
                "device",
                name,
                busy.map(|ms| (ms / 10.0).min(100.0)),
            );
            if let (Some(ms), Some(r), Some(w)) = (waited, reads, writes) {
                let each = if r + w > 0.0 { ms / (r + w) } else { 0.0 };
                out.push_labeled("disk_io_latency_ms", "device", name, each);
            }
        }
    }
}

struct Device<'a> {
    name: &'a str,
    reads: f64,
    sectors_read: f64,
    writes: f64,
    sectors_written: f64,
    wait_ms: f64,
    busy_ms: f64,
}

impl<'a> Device<'a> {
    /// Fields as in the kernel's `Documentation/admin-guide/iostats.rst`.
    /// `None` for devices without traffic of their own.
    fn parse(line: &'a str) -> Option<Self> {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let name = *fields.get(2)?;
        let n = |i: usize| fields.get(i)?.parse::<f64>().ok();
        let device = Self {
            name,
            reads: n(3)?,
            sectors_read: n(5)?,
            writes: n(7)?,
            sectors_written: n(9)?,
            wait_ms: n(6)? + n(10)?,
            busy_ms: n(12)?,
        };
        let virtual_ = ["loop", "ram", "zram", "nbd", "sr", "fd"];
        let skip = virtual_.iter().any(|p| name.starts_with(p));
        (!skip && device.reads + device.writes > 0.0).then_some(device)
    }
}

impl Collector for DiskCollector {
    fn collect(&mut self, out: &mut Batch) {
        self.disks.refresh(true);
        // Bind mounts repeat a filesystem; report it once, at its shortest path.
        let mut disks: Vec<_> = self.disks.iter().collect();
        disks.sort_by_key(|d| d.mount_point().as_os_str().len());
        let mut seen = HashSet::new();
        disks.retain(|d| {
            let at = d.mount_point();
            // Below the root, an overlay is some container's view of a disk we have.
            let container = d.file_system() == "overlay" && at != self.root.0;
            let whole = |m: fs::Metadata| m.is_dir() && seen.insert(m.dev());
            at.starts_with(&self.root.0) && !container && fs::metadata(at).is_ok_and(whole)
        });

        for disk in disks {
            // In a container the host's disks are below the root we were given.
            let mount = disk.mount_point().strip_prefix(&self.root.0);
            let mount = mount.unwrap_or(disk.mount_point());
            let mount = std::path::Path::new("/").join(mount).display().to_string();
            let Ok(stat) = rustix::fs::statvfs(disk.mount_point()) else {
                continue;
            };
            // The kernel's own, such as debugfs: they hold no files.
            if stat.f_blocks == 0 {
                continue;
            }
            // Like `df`: space kept back for root is neither used nor usable.
            let block = stat.f_frsize as f64;
            let used = stat.f_blocks.saturating_sub(stat.f_bfree) as f64 * block;
            let usable = used + stat.f_bavail as f64 * block;
            out.push_labeled("disk_total_bytes", "mount", &mount, usable);
            out.push_labeled("disk_used_bytes", "mount", &mount, used);
            if usable > 0.0 {
                out.push_labeled("disk_percent", "mount", &mount, used / usable * 100.0);
            }
            // Filesystems without a fixed number of inodes report none.
            if stat.f_files > 0 {
                let used = stat.f_files.saturating_sub(stat.f_ffree);
                out.push_labeled(
                    "disk_inodes_percent",
                    "mount",
                    &mount,
                    used as f64 / stat.f_files as f64 * 100.0,
                );
            }
        }
        self.devices(out);
    }
}

#[cfg(test)]
mod tests {
    use super::{super::fs::Tree, *};

    #[test]
    fn device_rates() {
        let tree = Tree::new(&[
            (
                "proc/diskstats",
                " 254 0 vda 100 0 2000 50 10 0 400 30 0 40 80 0 0 0 0 0 0\n 254 1 vda1 90 0 1900 50 10 0 400 30 0 40 80\n 7 0 loop0 5 0 10 1 0 0 0 0 0 1 1\n garbage\n",
            ),
            ("sys/block/vda/size", "1"),
            ("sys/block/loop0/size", "1"),
        ]);
        let mut collector = DiskCollector::new(tree.0.clone()).unwrap();
        let mut first = Batch::new(10.0);
        collector.devices(&mut first);
        assert!(first.samples.is_empty(), "no rate from one reading");
        tree.write(
            "proc/diskstats",
            " 254 0 vda 200 0 4000 150 110 0 2400 230 0 5040 80\n 254 1 vda1 190 0 1900 50 10 0 400 30 0 40 80\n",
        );
        let mut out = Batch::new(10.0);
        collector.devices(&mut out);
        let got: Vec<_> = out
            .samples
            .iter()
            .map(|s| (s.name.as_str(), s.labels["device"].as_str(), s.value))
            .collect();
        assert_eq!(
            got,
            [
                ("disk_io_read_bytes_per_second", "vda", 102_400.0),
                ("disk_io_write_bytes_per_second", "vda", 102_400.0),
                ("disk_io_reads_per_second", "vda", 10.0),
                ("disk_io_writes_per_second", "vda", 10.0),
                ("disk_io_busy_percent", "vda", 50.0),
                ("disk_io_latency_ms", "vda", 1.5),
            ]
        );
    }
}
