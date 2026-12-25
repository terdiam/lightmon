//! What a host looks like right now: lists that make no sense as time series.
//! The server keeps only the latest of each section. Numbers worth a history
//! or an alert are sent as samples as well.

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Ok,
    /// Known but not in use.
    Off,
    Warn,
    Crit,
}

/// Only the sections that were read this time are set.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(default, deny_unknown_fields)]
pub struct State {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inventory: Option<Inventory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sensors: Option<Vec<Sensor>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gpus: Option<Vec<Gpu>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batteries: Option<Vec<Battery>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disks: Option<Vec<DiskHealth>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arrays: Option<Vec<RaidArray>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pools: Option<Vec<Pool>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub services: Option<Vec<Service>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub processes: Option<Processes>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ports: Option<Vec<Port>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub containers: Option<Vec<Container>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web: Option<Vec<WebServer>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks: Option<Vec<Check>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kubernetes: Option<Cluster>,
    /// What the system's package manager installed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub packages: Option<PackageSet>,
    /// The same for the images of running containers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub images: Option<Vec<PackageSet>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub security: Option<Security>,
}

impl State {
    /// Sections of `newer` replace the same ones here.
    pub fn merge(&mut self, newer: State) {
        macro_rules! take {
            ($($field:ident),*) => { $(if newer.$field.is_some() { self.$field = newer.$field; })* };
        }
        take!(
            inventory, sensors, gpus, batteries, disks, arrays, pools, services, processes, ports,
            containers, web, checks, kubernetes, packages, images, security
        );
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct PackageSet {
    /// The image; empty for the host itself.
    pub image: String,
    /// `ID` and `VERSION_ID` of `/etc/os-release`.
    pub os: String,
    pub version: String,
    pub packages: Vec<Package>,
    /// Why there is no list.
    pub problem: String,
}

/// Named as advisories name it: Debian and Alpine by source package, the Red Hat family by both.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Package {
    pub name: String,
    pub version: String,
    /// The source package, when it has another name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Security {
    pub checks: Vec<SecurityCheck>,
    /// `None` when it is not installed.
    pub fail2ban: Option<Fail2ban>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct SecurityCheck {
    /// `ssh_root`, `ssh_password`, `ssh_empty`, `firewall`, `updates` or `reboot`.
    pub id: String,
    pub status: Status,
    pub detail: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Fail2ban {
    pub running: bool,
    pub jails: Vec<Jail>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Jail {
    pub name: String,
    /// Addresses with failures that are not banned yet.
    pub failing: u64,
    pub failed_total: u64,
    pub banned: u64,
    pub banned_total: u64,
    /// The banned addresses, as many as fit.
    pub addresses: Vec<String>,
}

/// A Kubernetes cluster, as one agent in it sees all of it.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Cluster {
    pub version: String,
    /// `pods` can be a part: the ones in trouble first.
    pub pods_total: u32,
    pub nodes: Vec<Node>,
    pub workloads: Vec<Workload>,
    pub pods: Vec<Pod>,
    pub claims: Vec<Claim>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Node {
    pub name: String,
    pub roles: String,
    pub version: String,
    pub pods: u32,
    /// Cores that pods can have, and that they asked for.
    pub cpu: f64,
    pub cpu_requested: f64,
    pub memory_bytes: f64,
    pub memory_requested_bytes: f64,
    pub status: Status,
    pub detail: String,
}

/// A Deployment, StatefulSet or DaemonSet.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Workload {
    pub namespace: String,
    pub kind: String,
    pub name: String,
    pub ready: u32,
    pub wanted: u32,
    pub status: Status,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Pod {
    pub namespace: String,
    pub name: String,
    pub node: String,
    pub restarts: u32,
    pub since_ms: i64,
    pub status: Status,
    /// `Running`, or what is wrong: `CrashLoopBackOff`.
    pub detail: String,
}

/// A PersistentVolumeClaim.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Claim {
    pub namespace: String,
    pub name: String,
    pub class: String,
    pub size_bytes: f64,
    pub phase: String,
    pub status: Status,
}

/// A web server or PHP pool with a status page.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct WebServer {
    /// nginx, Caddy or PHP-FPM.
    pub kind: String,
    pub name: String,
    pub status: Status,
    /// Its state in words, or why it could not be read.
    pub detail: String,
}

/// An address that should answer.
#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Check {
    /// Of the server's list; `None` for one from the host's own `agent.toml`.
    pub id: Option<i64>,
    pub name: String,
    pub kind: Option<crate::check::Kind>,
    pub address: String,
    pub status: Status,
    pub detail: String,
    /// Time to answer; the average for pings.
    pub ms: Option<f64>,
    pub loss_percent: Option<f64>,
    pub certificate_days: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
#[serde(default)]
pub struct Inventory {
    pub vendor: String,
    pub product: String,
    pub board: String,
    pub bios: String,
    pub serial: String,
    pub cpu: String,
    pub cores: u32,
    pub memory_bytes: u64,
    pub disks: Vec<BlockDevice>,
    pub interfaces: Vec<Interface>,
    /// PCI and USB devices, as the system names them.
    pub devices: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct BlockDevice {
    pub name: String,
    pub model: String,
    pub size_bytes: u64,
    pub rotational: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Interface {
    pub name: String,
    pub mac: String,
    pub up: bool,
    pub speed_mbps: Option<u32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Sensor {
    pub name: String,
    pub kind: SensorKind,
    pub value: f64,
    /// The limit the hardware itself reports, if any.
    pub limit: Option<f64>,
    pub status: Status,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SensorKind {
    Celsius,
    Rpm,
    Volt,
    Watt,
    Ampere,
    Percent,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Gpu {
    pub name: String,
    pub usage_percent: Option<f64>,
    pub memory_used_bytes: Option<f64>,
    pub memory_total_bytes: Option<f64>,
    pub celsius: Option<f64>,
    pub watts: Option<f64>,
    pub watts_limit: Option<f64>,
    pub mhz: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Battery {
    pub name: String,
    pub model: String,
    pub percent: Option<f64>,
    /// As the kernel says it: Charging, Discharging, Full, ...
    pub charge: String,
    pub health_percent: Option<f64>,
    pub cycles: Option<u32>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct DiskHealth {
    pub device: String,
    pub model: String,
    pub serial: String,
    pub passed: Option<bool>,
    pub celsius: Option<f64>,
    /// Endurance used; can exceed 100.
    pub wear_percent: Option<f64>,
    pub reallocated: Option<u64>,
    pub pending: Option<u64>,
    pub media_errors: Option<u64>,
    pub power_on_hours: Option<u64>,
    pub status: Status,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct RaidArray {
    pub name: String,
    pub level: String,
    pub state: String,
    pub disks: u32,
    pub missing: u32,
    /// What it is doing now, with progress: `resync 42%`.
    pub activity: String,
    pub status: Status,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Pool {
    pub name: String,
    pub health: String,
    pub size_bytes: u64,
    pub used_bytes: u64,
    pub fragmentation_percent: Option<f64>,
    /// The scrub or resilver line of `zpool status`.
    pub scan: String,
    pub errors: String,
    pub datasets: Vec<Dataset>,
    pub status: Status,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Dataset {
    pub name: String,
    pub used_bytes: u64,
    pub available_bytes: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Service {
    pub name: String,
    pub description: String,
    /// `active`, `failed`, `inactive`, ...
    pub active: String,
    pub sub: String,
    pub enabled: bool,
    pub restarts: u32,
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<f64>,
    pub status: Status,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Processes {
    pub total: u32,
    pub zombies: u32,
    /// The busiest by CPU or memory.
    pub top: Vec<Process>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub user: String,
    /// Passwords and tokens are blanked out by the agent.
    pub command: String,
    pub cpu_percent: f64,
    pub memory_bytes: f64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Port {
    pub protocol: String,
    pub address: String,
    pub port: u16,
    /// Empty when the probe has not seen it.
    pub process: String,
    pub user: String,
    /// Reachable from other machines, as far as the socket goes.
    pub public: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq)]
pub struct Container {
    pub name: String,
    pub image: String,
    /// `docker` or `podman`.
    pub runtime: String,
    pub state: String,
    /// The engine's words: `Up 3 hours (healthy)`.
    pub detail: String,
    pub restarts: u32,
    /// 100 is one full core, as `docker stats` counts.
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<f64>,
    pub memory_limit_bytes: Option<f64>,
    pub status: Status,
}
