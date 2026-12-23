//! systemd services, through `systemctl show`, which needs no privileges.

use std::{collections::HashMap, time::Duration};

use lightmon_protocol::state::{Service, Status};

use super::{Batch, Rates, Source, clip, run};

const MAX_SERVICES: usize = 500;

#[derive(Default)]
pub struct Services(Rates);

impl Source for Services {
    const EVERY: Duration = Duration::from_secs(30);

    async fn read(&mut self, out: &mut Batch) {
        let args = [
            "show",
            // Without it a stopped service is left out.
            "--all",
            "--no-pager",
            "--property=Id,LoadState,TriggeredBy,Description,Type,ActiveState,SubState,UnitFileState,ConditionResult,NRestarts,MemoryCurrent,CPUUsageNSec",
            "*.service",
        ];
        let Some(text) = run("systemctl", &args).await else {
            return;
        };
        let services = self.parse(&text, out.seconds);
        // No systemd: say nothing instead of "no services".
        if services.is_empty() {
            return;
        }
        let failed = services.iter().filter(|s| s.active == "failed").count();
        out.push("services_failed", failed as f64);
        for s in &services {
            if s.status != Status::Off {
                let ok = f64::from(s.status == Status::Ok);
                out.push_labeled("service_ok", "service", &s.name, ok);
            }
            out.push_some("service_cpu_percent", "service", &s.name, s.cpu_percent);
            out.push_some("service_memory_bytes", "service", &s.name, s.memory_bytes);
        }
        out.state.services = Some(services);
    }
}

impl Services {
    fn parse(&mut self, text: &str, seconds: f64) -> Vec<Service> {
        let mut services: Vec<Service> = text
            .split("\n\n")
            .filter_map(|block| {
                let f: HashMap<&str, &str> =
                    block.lines().filter_map(|l| l.split_once('=')).collect();
                let get = |key: &str| f.get(key).copied().unwrap_or_default();
                let name = clip(get("Id").strip_suffix(".service")?, 200);
                // Mentioned by another unit, but not installed.
                if get("LoadState") == "not-found" {
                    return None;
                }
                let (active, sub) = (get("ActiveState"), get("SubState"));
                let running = sub == "running";
                let enabled = get("UnitFileState").starts_with("enabled");
                // Enabled, yet not running: it stopped. One-shot and boot (idle) jobs, units
                // whose conditions do not apply here and those started on demand by a
                // socket or timer are meant to be idle.
                let stopped = active == "inactive"
                    && enabled
                    && !matches!(get("Type"), "oneshot" | "idle")
                    && get("TriggeredBy").is_empty()
                    && get("ConditionResult") == "yes";
                let cpu = get("CPUUsageNSec").parse::<f64>().ok().filter(|_| running);
                let percent = cpu.and_then(|ns| {
                    self.0
                        .per_second(name.clone(), ns / 1e9, seconds)
                        .map(|cores| cores * 100.0)
                });
                Some(Service {
                    description: clip(get("Description"), 200),
                    active: clip(active, 40),
                    sub: clip(sub, 40),
                    enabled,
                    restarts: get("NRestarts").parse().unwrap_or(0),
                    cpu_percent: percent,
                    memory_bytes: get("MemoryCurrent")
                        .parse()
                        .ok()
                        // u64::MAX: accounting is off
                        .filter(|m| running && *m < 1e18),
                    status: match (active, sub) {
                        ("failed", _) => Status::Crit,
                        (_, "auto-restart" | "auto-restart-queued") => Status::Crit,
                        ("active" | "activating" | "reloading", _) => Status::Ok,
                        _ if stopped => Status::Warn,
                        _ => Status::Off,
                    },
                    name,
                })
            })
            .collect();
        services.sort_by(|a, b| b.status.cmp(&a.status).then(a.name.cmp(&b.name)));
        services.truncate(MAX_SERVICES);
        services
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(id: &str, active: &str, sub: &str, extra: &str) -> String {
        format!("Id={id}.service\nDescription=d\nActiveState={active}\nSubState={sub}\n{extra}\n\n")
    }

    #[test]
    fn states() {
        let enabled = "UnitFileState=enabled\nConditionResult=yes";
        let text = [
            unit(
                "web",
                "active",
                "running",
                "NRestarts=3\nMemoryCurrent=4096\nCPUUsageNSec=1000000000",
            ),
            unit("job", "active", "exited", "MemoryCurrent=[not set]"),
            unit("bad", "failed", "failed", ""),
            unit("loop", "activating", "auto-restart", ""),
            unit(
                "stopped",
                "inactive",
                "dead",
                &format!("Type=simple\n{enabled}"),
            ),
            unit(
                "once",
                "inactive",
                "dead",
                &format!("Type=oneshot\n{enabled}"),
            ),
            unit(
                "at-boot",
                "inactive",
                "dead",
                &format!("Type=idle\n{enabled}"),
            ),
            unit(
                "skipped",
                "inactive",
                "dead",
                "Type=simple\nUnitFileState=enabled\nConditionResult=no",
            ),
            unit("unused", "inactive", "dead", "UnitFileState=disabled"),
            unit(
                "on-demand",
                "inactive",
                "dead",
                &format!("Type=exec\nTriggeredBy=on-demand.socket\n{enabled}"),
            ),
            unit("missing", "inactive", "dead", "LoadState=not-found"),
        ]
        .concat();
        let mut services = Services::default();
        services.parse(&text, 10.0);
        let later = text.replace("CPUUsageNSec=1000000000", "CPUUsageNSec=6000000000");
        let got = services.parse(&later, 10.0);
        let find = |name: &str| got.iter().find(|s| s.name == name).unwrap();
        assert_eq!(find("web").status, Status::Ok);
        assert_eq!(find("web").cpu_percent, Some(50.0));
        assert_eq!(
            (find("web").restarts, find("web").memory_bytes),
            (3, Some(4096.0))
        );
        assert_eq!(find("job").memory_bytes, None);
        assert_eq!(find("bad").status, Status::Crit);
        assert_eq!(find("loop").status, Status::Crit);
        assert_eq!(find("stopped").status, Status::Warn);
        for idle in ["once", "at-boot", "skipped", "unused", "on-demand"] {
            assert_eq!(find(idle).status, Status::Off, "{idle}");
        }
        assert!(!got.iter().any(|s| s.name == "missing"));
        assert_eq!(got[0].status, Status::Crit, "worst first");
        assert!(
            services
                .parse("System has not been booted\n", 1.0)
                .is_empty()
        );
    }
}
