//! Process counts, the busiest processes and kills by the kernel.

use lightmon_protocol::state::{Process, Processes};
use sysinfo::{ProcessRefreshKind, ProcessStatus, ProcessesToUpdate, System, UpdateKind};

use super::{Batch, Collector, Rates, Root, clip, ports::users};
use crate::redact::redact;

const TOP: usize = 15;

pub struct ProcessCollector {
    system: System,
    root: Root,
    rates: Rates,
}

impl ProcessCollector {
    pub fn new(root: Root) -> Result<Self, sysinfo::Error> {
        Ok(Self {
            system: System::new()?,
            root,
            rates: Rates::default(),
        })
    }
}

impl Collector for ProcessCollector {
    fn collect(&mut self, out: &mut Batch) {
        self.system.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_cpu()
                .with_memory()
                .without_tasks()
                .with_cmd(UpdateKind::OnlyIfNotSet)
                .with_user(UpdateKind::OnlyIfNotSet),
        );
        // Threads are listed too; they are not processes.
        let mut all: Vec<_> = self
            .system
            .processes()
            .values()
            .filter(|p| p.thread_kind().is_none())
            .collect();
        let zombies = all
            .iter()
            .filter(|p| p.status() == ProcessStatus::Zombie)
            .count();
        let total = all.len();
        out.push("processes", total as f64);
        out.push("processes_zombie", zombies as f64);
        if let Some(kills) = self.root.text("proc/vmstat").and_then(|t| {
            let line = t.lines().find_map(|l| l.strip_prefix("oom_kill "))?;
            line.parse().ok()
        }) && let Some(rate) = self.rates.per_second("oom".into(), kills, 1.0)
        {
            // How many since the last reading.
            out.push("oom_kills", rate);
        }

        all.sort_by(|a, b| b.cpu_usage().total_cmp(&a.cpu_usage()));
        let mut top: Vec<_> = all.iter().take(TOP).copied().collect();
        all.sort_by_key(|p| std::cmp::Reverse(p.memory()));
        for p in all.into_iter().take(TOP) {
            if !top.iter().any(|t| t.pid() == p.pid()) {
                top.push(p);
            }
        }
        let users = users(&self.root);
        out.state.processes = Some(Processes {
            total: total as u32,
            zombies: zombies as u32,
            top: top
                .into_iter()
                .map(|p| {
                    let words: Vec<_> = p.cmd().iter().map(|w| w.to_string_lossy()).collect();
                    let uid = p.user_id().map(|u| **u);
                    Process {
                        pid: p.pid().as_u32(),
                        name: clip(&p.name().to_string_lossy(), 60),
                        user: uid.map_or(String::new(), |uid| {
                            users.get(&uid).cloned().unwrap_or(uid.to_string())
                        }),
                        command: clip(&redact(&words.join(" ")), 300),
                        cpu_percent: p.cpu_usage().into(),
                        memory_bytes: p.memory() as f64,
                    }
                })
                .collect(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_this_test() {
        let mut collector = ProcessCollector::new(Root("/".into())).unwrap();
        let mut out = Batch::new(1.0);
        collector.collect(&mut out);
        let state = out.state.processes.unwrap();
        assert!(state.total > 1);
        assert!(!state.top.is_empty() && state.top.len() <= 2 * TOP);
    }
}
