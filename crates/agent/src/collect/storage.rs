//! Health of disks, RAID arrays and ZFS pools.

use std::{collections::BTreeMap, time::Duration};

use lightmon_protocol::state::{Dataset, DiskHealth, Pool, RaidArray, Status};

use super::{Batch, Rates, Root, Source, clip, probe, run, sensors, system::kstat};

pub struct Storage {
    root: Root,
    rates: Rates,
}

impl Storage {
    pub fn new(root: Root) -> Self {
        Self {
            root,
            rates: Rates::default(),
        }
    }
}

impl Source for Storage {
    const EVERY: Duration = Duration::from_secs(30);

    async fn read(&mut self, out: &mut Batch) {
        let probe = probe::load().unwrap_or_default();
        sensors::push(&probe.sensors, out);
        let mut disks = probe.disks;
        disks.extend(emmc(&self.root));
        if !disks.is_empty() {
            for d in &disks {
                let ok = f64::from(d.status < Status::Warn);
                out.push_labeled("disk_health_ok", "device", &d.device, ok);
                out.push_some("disk_celsius", "device", &d.device, d.celsius);
                out.push_some("disk_wear_percent", "device", &d.device, d.wear_percent);
            }
            out.state.disks = Some(disks);
        }

        let arrays = arrays(&self.root);
        if !arrays.is_empty() {
            for a in &arrays {
                let ok = f64::from(a.missing == 0);
                out.push_labeled("array_ok", "array", &a.name, ok);
            }
            out.state.arrays = Some(arrays);
        }

        if self.root.exists("proc/spl/kstat/zfs") {
            self.zfs(out).await;
        }
    }
}

impl Storage {
    async fn zfs(&mut self, out: &mut Batch) {
        let list = "name,size,allocated,fragmentation,health";
        let Some(pools) = run("zpool", &["list", "-Hp", "-o", list]).await else {
            return;
        };
        let status = run("zpool", &["status"]).await.unwrap_or_default();
        let columns = ["list", "-Hp", "-o", "name,used,available"];
        let datasets = run("zfs", &columns).await.unwrap_or_default();
        let pools = pools_from(&pools, &status, &datasets);
        for p in &pools {
            out.push_labeled(
                "pool_ok",
                "pool",
                &p.name,
                f64::from(p.status < Status::Warn),
            );
            out.push_labeled("pool_used_bytes", "pool", &p.name, p.used_bytes as f64);
            out.push_labeled("pool_total_bytes", "pool", &p.name, p.size_bytes as f64);
            if p.size_bytes > 0 {
                let share = p.used_bytes as f64 / p.size_bytes as f64;
                out.push_labeled("pool_percent", "pool", &p.name, share * 100.0);
            }
            let (mut read, mut written) = (0.0, 0.0);
            let dir = format!("proc/spl/kstat/zfs/{}", p.name);
            for file in self.root.names(&dir) {
                if file.starts_with("objset-")
                    && let Some(text) = self.root.text(&format!("{dir}/{file}"))
                {
                    read += kstat(&text, "nread").unwrap_or(0.0);
                    written += kstat(&text, "nwritten").unwrap_or(0.0);
                }
            }
            for (name, total) in [
                ("pool_read_bytes_per_second", read),
                ("pool_write_bytes_per_second", written),
            ] {
                let rate = self
                    .rates
                    .per_second(format!("{} {name}", p.name), total, out.seconds);
                out.push_some(name, "pool", &p.name, rate);
            }
        }
        out.state.pools = Some(pools);
    }
}

/// Soldered flash reports its wear in steps of 10%.
fn emmc(root: &Root) -> Vec<DiskHealth> {
    let mut disks = Vec::new();
    for name in root.names("sys/block") {
        let text = |f: &str| root.text(&format!("sys/block/{name}/device/{f}"));
        let hex = |t: &str| u8::from_str_radix(t.trim_start_matches("0x"), 16).ok();
        if !name.starts_with("mmcblk") || name.contains("boot") || name.contains("rpmb") {
            continue;
        }
        let Some(life) = text("life_time") else {
            continue;
        };
        let steps = life.split_whitespace().filter_map(hex).max().unwrap_or(0);
        // 1: normal, 2: 80% of the reserve used, 3: 90%
        let reserve = text("pre_eol_info").and_then(|t| hex(&t)).unwrap_or(0);
        disks.push(DiskHealth {
            model: text("name").map_or(String::new(), |t| clip(&t, 80)),
            serial: text("serial").map_or(String::new(), |t| clip(&t, 80)),
            passed: (reserve > 0).then_some(reserve < 3),
            wear_percent: (steps > 0).then(|| f64::from(steps.min(11)) * 10.0),
            status: match (reserve, steps) {
                (3, _) | (_, 11..) => Status::Crit,
                (2, _) | (_, 8..) => Status::Warn,
                _ => Status::Ok,
            },
            device: name,
            ..DiskHealth::default()
        });
    }
    disks
}

fn arrays(root: &Root) -> Vec<RaidArray> {
    let mut arrays = Vec::new();
    for name in root.names("sys/block") {
        let text = |f: &str| root.text(&format!("sys/block/{name}/md/{f}"));
        let (Some(level), Some(state)) = (text("level"), text("array_state")) else {
            continue;
        };
        let missing: u32 = text("degraded").and_then(|d| d.parse().ok()).unwrap_or(0);
        let action = text("sync_action").filter(|a| a != "idle" && a != "frozen");
        // `done / total` in sectors, or `none`.
        let progress = text("sync_completed").and_then(|t| {
            let (done, total) = t.split_once('/')?;
            let done: f64 = done.trim().parse().ok()?;
            let total: f64 = total.trim().parse().ok()?;
            (total > 0.0).then_some(done / total * 100.0)
        });
        let activity = match (action, progress) {
            (Some(action), Some(p)) => format!("{action} {p:.0}%"),
            (Some(action), None) => action,
            _ => String::new(),
        };
        arrays.push(RaidArray {
            level: clip(&level, 40),
            state: clip(&state, 40),
            disks: text("raid_disks")
                .and_then(|d| d.split(' ').next()?.parse().ok())
                .unwrap_or(0),
            missing,
            status: if missing > 0 || ["broken", "inactive"].contains(&state.as_str()) {
                Status::Crit
            } else if activity.is_empty() || activity.starts_with("check") {
                Status::Ok
            } else {
                Status::Warn
            },
            activity: clip(&activity, 80),
            name,
        });
    }
    arrays.truncate(100);
    arrays
}

fn pools_from(list: &str, status: &str, datasets: &str) -> Vec<Pool> {
    // `zpool status` prints one block per pool, starting with `  pool: name`.
    let mut details: BTreeMap<&str, (String, String)> = BTreeMap::new();
    let mut current = None;
    for line in status.lines() {
        let Some((key, value)) = line.trim().split_once(": ") else {
            continue;
        };
        match key {
            "pool" => current = Some(value.trim()),
            "scan" => {
                let pool = details.entry(current.unwrap_or_default()).or_default();
                pool.0 = clip(value, 160);
            }
            "errors" => {
                let pool = details.entry(current.unwrap_or_default()).or_default();
                pool.1 = clip(value, 160);
            }
            _ => {}
        }
    }
    let mut pools: Vec<Pool> = list
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            let [name, size, used, fragmentation, health] = f[..] else {
                return None;
            };
            let (scan, errors) = details.get(name).cloned().unwrap_or_default();
            let clean = errors.is_empty() || errors == "No known data errors";
            Some(Pool {
                name: clip(name, 120),
                health: clip(health, 40),
                size_bytes: size.parse().ok()?,
                used_bytes: used.parse().ok()?,
                fragmentation_percent: fragmentation.trim_end_matches('%').parse().ok(),
                scan,
                errors,
                datasets: datasets
                    .lines()
                    .filter_map(|line| {
                        let f: Vec<&str> = line.split('\t').collect();
                        let own = f[0].split('/').next() == Some(name);
                        (own && f.len() == 3).then(|| Dataset {
                            name: clip(f[0], 200),
                            used_bytes: f[1].parse().unwrap_or(0),
                            available_bytes: f[2].parse().unwrap_or(0),
                        })
                    })
                    .take(200)
                    .collect(),
                status: match health {
                    "ONLINE" if clean => Status::Ok,
                    "ONLINE" | "DEGRADED" => Status::Warn,
                    _ => Status::Crit,
                },
            })
        })
        .collect();
    pools.truncate(50);
    pools
}

#[cfg(test)]
mod tests {
    use super::{super::fs::Tree, *};

    #[test]
    fn emmc_wear() {
        let d = "sys/block/mmcblk0/device";
        let tree = Tree::new(&[
            (&format!("{d}/life_time"), "0x01 0x09\n"),
            (&format!("{d}/pre_eol_info"), "0x01\n"),
            (&format!("{d}/name"), "DG4064\n"),
            ("sys/block/mmcblk0boot0/device/life_time", "0x01 0x01\n"),
            ("sys/block/mmcblk1/device/name", "SD32G\n"),
        ]);
        let disks = emmc(&tree.0);
        assert_eq!(disks.len(), 1);
        assert_eq!(disks[0].wear_percent, Some(90.0));
        assert_eq!(disks[0].passed, Some(true));
        assert_eq!(disks[0].status, Status::Warn);
    }

    #[test]
    fn raid_states() {
        let md = |name: &str, f: &str| format!("sys/block/{name}/md/{f}");
        let tree = Tree::new(&[
            (&md("md0", "level"), "raid1\n"),
            (&md("md0", "array_state"), "clean\n"),
            (&md("md0", "raid_disks"), "2\n"),
            (&md("md0", "degraded"), "0\n"),
            (&md("md0", "sync_action"), "idle\n"),
            (&md("md1", "level"), "raid5\n"),
            (&md("md1", "array_state"), "active\n"),
            (&md("md1", "raid_disks"), "3\n"),
            (&md("md1", "degraded"), "1\n"),
            (&md("md1", "sync_action"), "recover\n"),
            (&md("md1", "sync_completed"), "250 / 1000\n"),
        ]);
        let got = arrays(&tree.0);
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].status, got[0].disks), (Status::Ok, 2));
        assert_eq!((got[1].status, got[1].missing), (Status::Crit, 1));
        assert_eq!(got[1].activity, "recover 25%");
    }

    #[test]
    fn zfs_pools() {
        let list = "tank\t1000\t400\t12\tONLINE\nold pool\t500\t490\t-\tDEGRADED\nbad line\n";
        let status = "  pool: old pool\n state: DEGRADED\nstatus: One or more devices could not be used\n  scan: scrub repaired 0B in 00:01:00 with 0 errors on Sun Dec 13 00:25:00 2026\nerrors: No known data errors\n\n  pool: tank\n state: ONLINE\n  scan: none requested\nerrors: 2 data errors, use '-v' for a list\n";
        let datasets = "old pool\t490\t10\ntank\t400\t600\ntank/home\t300\t600\ntank2/x\t1\t1\n";
        let pools = pools_from(list, status, datasets);
        assert_eq!(pools.len(), 2);
        assert_eq!(pools[0].status, Status::Warn, "data errors");
        assert_eq!(pools[0].datasets.len(), 2);
        assert_eq!(pools[1].status, Status::Warn);
        assert!(pools[1].scan.starts_with("scrub repaired"));
        assert_eq!(pools[1].fragmentation_percent, None);
    }
}
