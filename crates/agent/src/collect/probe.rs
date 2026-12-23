//! The few readings that need root. `lightmon-agent probe` runs from a systemd
//! timer, takes no input, runs fixed commands and writes one JSON file. The agent
//! itself runs without privileges and only reads that file.

use std::{
    collections::BTreeMap,
    env, fs, io,
    path::PathBuf,
    time::{Duration, SystemTime},
};

use lightmon_protocol::state::{DiskHealth, Fail2ban, Jail, Sensor, SensorKind, Status};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Root, clip, run};

const DISKS_EVERY: u64 = 1_700;
/// A probe older than this says nothing about the disks any more.
const FRESH: Duration = Duration::from_secs(3 * 3_600);

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Probe {
    pub serial: Option<String>,
    /// Program name by socket inode, for every listening socket.
    pub sockets: BTreeMap<u64, String>,
    pub disks: Vec<DiskHealth>,
    /// Unix time the disks were read; they are asked less often than the rest.
    pub disks_read: u64,
    /// From the server's management controller (IPMI).
    pub sensors: Vec<Sensor>,
    /// The few settings of the SSH server that matter here, as it uses them.
    pub sshd: BTreeMap<String, String>,
    /// `None` when it is not installed.
    pub fail2ban: Option<Fail2ban>,
}

const SSHD: [&str; 3] = [
    "permitrootlogin",
    "passwordauthentication",
    "permitemptypasswords",
];
const MAX_JAILS: usize = 50;
const MAX_BANNED: usize = 200;

fn path() -> PathBuf {
    env::var_os("LIGHTMON_PROBE_FILE")
        .unwrap_or_else(|| "/run/lightmon-probe/probe.json".into())
        .into()
}

pub fn load() -> Option<Probe> {
    let path = path();
    let age = fs::metadata(&path).ok()?.modified().ok()?.elapsed();
    if age.is_ok_and(|a| a > FRESH) {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

pub async fn write(root: &Root) -> io::Result<()> {
    let last = load().unwrap_or_default();
    let now = SystemTime::UNIX_EPOCH.elapsed().map_or(0, |d| d.as_secs());
    let mut probe = Probe {
        serial: root.text("sys/class/dmi/id/product_serial"),
        sockets: sockets(root),
        ..Probe::default()
    };
    if now.saturating_sub(last.disks_read) < DISKS_EVERY {
        probe.disks = last.disks;
        probe.disks_read = last.disks_read;
    } else if let Some(scan) = run("smartctl", &["--json", "--scan"]).await {
        probe.disks_read = now;
        for (device, kind) in scanned(&scan).into_iter().take(200) {
            // The scan calls SATA disks `scsi`; asking that way hides their attributes.
            let kind = if kind == "scsi" { "auto" } else { &kind };
            // `-n standby` leaves sleeping disks asleep; their last reading stands.
            let args = ["--json", "-a", "-n", "standby", "-d", kind, &device];
            let report = run("smartctl", &args).await;
            let asleep = || {
                last.disks
                    .iter()
                    .find(|d| device.ends_with(&d.device))
                    .cloned()
            };
            let read = report.and_then(|r| disk_health(&device, &r));
            probe.disks.extend(read.or_else(asleep));
        }
    }
    if root.exists("dev/ipmi0")
        && let Some(text) = run("ipmitool", &["-c", "sdr", "list", "full"]).await
    {
        probe.sensors = text.lines().filter_map(ipmi).take(300).collect();
    }
    if root.exists("usr/sbin/sshd")
        && let Some(text) = run("/usr/sbin/sshd", &["-T"]).await
    {
        let lines = text.lines().filter_map(|l| l.split_once(' '));
        probe.sshd = lines
            .filter(|(key, _)| SSHD.contains(key))
            .map(|(key, value)| (key.into(), clip(value, 40)))
            .collect();
    }
    probe.fail2ban = fail2ban(root).await;
    let path = path();
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(&probe)?)?;
    fs::rename(tmp, path)
}

async fn fail2ban(root: &Root) -> Option<Fail2ban> {
    if !root.exists("usr/bin/fail2ban-client") {
        return None;
    }
    let client = "/usr/bin/fail2ban-client";
    let status = run(client, &["status"]).await.unwrap_or_default();
    let Some(names) = after(&status, "Jail list:") else {
        return Some(Fail2ban::default());
    };
    let mut found = Fail2ban {
        running: true,
        jails: Vec::new(),
    };
    for name in names.split(',').map(str::trim).take(MAX_JAILS) {
        // It becomes an argument: nothing that looks like an option.
        let fine = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
        if name.is_empty() || name.starts_with('-') || !name.bytes().all(fine) {
            continue;
        }
        let text = run(client, &["status", name]).await.unwrap_or_default();
        found.jails.push(jail(name, &text));
    }
    Some(found)
}

/// What follows `label` on its line.
fn after<'a>(text: &'a str, label: &str) -> Option<&'a str> {
    let line = text.lines().find_map(|l| l.split_once(label))?;
    Some(line.1.trim())
}

fn jail(name: &str, text: &str) -> Jail {
    let number = |label: &str| after(text, label).and_then(|n| n.parse().ok());
    let addresses = after(text, "Banned IP list:").unwrap_or_default();
    Jail {
        name: clip(name, 60),
        failing: number("Currently failed:").unwrap_or(0),
        failed_total: number("Total failed:").unwrap_or(0),
        banned: number("Currently banned:").unwrap_or(0),
        banned_total: number("Total banned:").unwrap_or(0),
        addresses: addresses
            .split_whitespace()
            // Most often an address or a network; a jail can also ban other names.
            .map(|a| clip(a, 60))
            .take(MAX_BANNED)
            .collect(),
    }
}

/// Which program holds each listening socket. Only root can see that for others.
fn sockets(root: &Root) -> BTreeMap<u64, String> {
    // Not `/proc/net`: the probe has a network namespace of its own.
    let listening: Vec<u64> = super::ports::listening(root, "proc/1/net")
        .into_iter()
        .map(|l| l.inode)
        .collect();
    let mut found = BTreeMap::new();
    for pid in root.names("proc") {
        if !pid.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        for fd in root.names(&format!("proc/{pid}/fd")) {
            let Some(target) = root.link(&format!("proc/{pid}/fd/{fd}")) else {
                continue;
            };
            let inode = target
                .strip_prefix("socket:[")
                .and_then(|t| t.strip_suffix(']')?.parse().ok());
            if let Some(inode) = inode.filter(|i| listening.contains(i)) {
                let name = root.text(&format!("proc/{pid}/comm")).unwrap_or_default();
                found.entry(inode).or_insert(clip(&name, 60));
            }
        }
    }
    found
}

/// `(device, type)` pairs; the type is needed for disks behind a RAID controller.
fn scanned(json: &str) -> Vec<(String, String)> {
    let Ok(scan) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let devices = scan["devices"].as_array().cloned().unwrap_or_default();
    devices
        .iter()
        .filter_map(|d| {
            let name = d["name"].as_str().filter(|n| n.starts_with("/dev/"))?;
            Some((name.into(), d["type"].as_str()?.into()))
        })
        .collect()
}

fn disk_health(device: &str, json: &str) -> Option<DiskHealth> {
    let report: Value = serde_json::from_str(json).ok()?;
    let text = |v: &Value| v.as_str().map_or(String::new(), |s| clip(s, 80));
    let model = ["model_name", "scsi_model_name", "device_model"]
        .iter()
        .map(|k| text(&report[*k]))
        .find(|m| !m.is_empty())
        .unwrap_or_default();
    let attribute = |id: u64| {
        let table = report["ata_smart_attributes"]["table"].as_array()?;
        table.iter().find(|a| a["id"] == id)
    };
    let raw = |id: u64| attribute(id)?["raw"]["value"].as_u64();
    let nvme = &report["nvme_smart_health_information_log"];
    let passed = report["smart_status"]["passed"].as_bool();
    // Vendors count down from 100 in the normalised value of these attributes.
    let left = [231, 202, 233, 177, 173]
        .iter()
        .find_map(|id| attribute(*id)?["value"].as_f64())
        .filter(|_| report["rotation_rate"] == 0);
    let mut disk = DiskHealth {
        device: clip(device.trim_start_matches("/dev/"), 60),
        model,
        serial: text(&report["serial_number"]),
        passed,
        // Zero is how a disk without a thermometer answers.
        celsius: report["temperature"]["current"]
            .as_f64()
            .filter(|c| *c != 0.0),
        wear_percent: nvme["percentage_used"]
            .as_f64()
            .or(report["scsi_percentage_used_endurance_indicator"].as_f64())
            .or(left.map(|v| (100.0 - v).max(0.0))),
        reallocated: raw(5).or(report["scsi_grown_defect_list"].as_u64()),
        pending: raw(197),
        media_errors: nvme["media_errors"].as_u64(),
        power_on_hours: report["power_on_time"]["hours"].as_u64(),
        status: Status::Ok,
    };
    // Virtual disks and card readers have nothing to say.
    if passed.is_none() && disk.celsius.is_none() && disk.power_on_hours.is_none() {
        return None;
    }
    let spare_low = nvme["critical_warning"].as_u64().is_some_and(|w| w != 0);
    let bad = |n: Option<u64>| n.is_some_and(|n| n > 0);
    let worn = |limit: f64| disk.wear_percent.is_some_and(|w| w >= limit);
    disk.status = if passed == Some(false) || worn(100.0) || spare_low {
        Status::Crit
    } else if bad(disk.reallocated) || bad(disk.pending) || bad(disk.media_errors) || worn(80.0) {
        Status::Warn
    } else {
        Status::Ok
    };
    Some(disk)
}

/// `name,value,unit,status` of `ipmitool -c sdr list full`.
fn ipmi(line: &str) -> Option<Sensor> {
    let f: Vec<&str> = line.split(',').collect();
    let kind = match *f.get(2)? {
        "degrees C" => SensorKind::Celsius,
        "RPM" => SensorKind::Rpm,
        "Volts" => SensorKind::Volt,
        "Watts" => SensorKind::Watt,
        "Amps" => SensorKind::Ampere,
        "percent" => SensorKind::Percent,
        _ => return None,
    };
    Some(Sensor {
        name: clip(&format!("BMC {}", f[0]), 120),
        kind,
        value: f[1].parse().ok()?,
        limit: None,
        status: match f.get(3).map(|s| s.trim()) {
            Some("ok") => Status::Ok,
            // nc: non-critical, cr: critical, nr: non-recoverable
            Some("cr" | "nr") => Status::Crit,
            Some("nc") => Status::Warn,
            _ => return None,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvme_report() {
        let json = r#"{"model_name":"Samsung SSD 980 PRO 1TB","serial_number":"S5GXNX0R","smart_status":{"passed":true},
            "nvme_smart_health_information_log":{"critical_warning":0,"temperature":41,"percentage_used":83,"media_errors":0},
            "temperature":{"current":41},"power_on_time":{"hours":1234}}"#;
        let disk = disk_health("/dev/nvme0", json).unwrap();
        assert_eq!(disk.device, "nvme0");
        assert_eq!(disk.wear_percent, Some(83.0));
        assert_eq!(disk.celsius, Some(41.0));
        assert_eq!(disk.status, Status::Warn, "worn past 80%");
    }

    #[test]
    fn ata_reports() {
        let report = |passed: bool, moved: u32| {
            format!(
                r#"{{"model_name":"WDC WD40EFRX","rotation_rate":5400,"smart_status":{{"passed":{passed}}},
                "ata_smart_attributes":{{"table":[{{"id":5,"value":200,"raw":{{"value":{moved}}}}},{{"id":197,"value":200,"raw":{{"value":0}}}}]}}}}"#
            )
        };
        let status = |passed, moved| {
            disk_health("/dev/sda", &report(passed, moved))
                .unwrap()
                .status
        };
        assert_eq!(status(true, 0), Status::Ok);
        assert_eq!(status(true, 8), Status::Warn);
        assert_eq!(status(false, 0), Status::Crit);
        let ssd = r#"{"rotation_rate":0,"smart_status":{"passed":true},
            "ata_smart_attributes":{"table":[{"id":177,"value":97,"raw":{"value":40}}]}}"#;
        assert_eq!(
            disk_health("/dev/sdb", ssd).unwrap().wear_percent,
            Some(3.0)
        );
    }

    #[test]
    fn a_disk_that_says_nothing() {
        let asleep = r#"{"serial_number":"SATA0000","temperature":{"current":0},"smartctl":{"exit_status":2}}"#;
        assert_eq!(disk_health("/dev/sda", asleep), None);
    }

    #[test]
    fn nonsense_is_no_disk() {
        assert_eq!(
            disk_health("/dev/vda", r#"{"smartctl":{"exit_status":2}}"#),
            None
        );
        assert_eq!(disk_health("/dev/vda", "not json"), None);
        assert!(scanned("{}").is_empty());
        let scan = r#"{"devices":[{"name":"/dev/sda","type":"sat"},{"name":"--evil","type":"scsi"},{"name":"/dev/bus/0","type":"megaraid,3"}]}"#;
        let found = scanned(scan);
        assert_eq!(found.len(), 2);
        assert_eq!(found[1].1, "megaraid,3");
    }

    #[test]
    fn fail2ban_jails() {
        let text = "Status for the jail: sshd\n|- Filter\n|  |- Currently failed:\t2\n|  |- Total failed:\t31\n\
            |  `- File list:\t/var/log/auth.log\n`- Actions\n   |- Currently banned:\t2\n   |- Total banned:\t5\n\
            `- Banned IP list:\t203.0.113.9 2001:db8::1\n";
        let found = jail("sshd", text);
        assert_eq!((found.failing, found.failed_total), (2, 31));
        assert_eq!((found.banned, found.banned_total), (2, 5));
        assert_eq!(found.addresses, ["203.0.113.9", "2001:db8::1"]);
        assert_eq!(jail("x", "nonsense").banned, 0);
        let status = "Status\n|- Number of jail:\t2\n`- Jail list:\tsshd, nginx-http-auth\n";
        assert_eq!(after(status, "Jail list:"), Some("sshd, nginx-http-auth"));
    }

    #[test]
    fn ipmi_rows() {
        let fan = ipmi("Fan1 RPM,4800,RPM,ok").unwrap();
        assert_eq!((fan.name.as_str(), fan.value), ("BMC Fan1 RPM", 4800.0));
        let hot = ipmi("Inlet Temp,52,degrees C,cr").unwrap();
        assert_eq!(hot.status, Status::Crit);
        assert_eq!(ipmi("Fan Redundancy,0x01,discrete,ok"), None);
        assert_eq!(ipmi("Fan2,,RPM,ns"), None);
    }
}
