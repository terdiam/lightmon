//! What the agent reads. Quick reads of `/proc` and `/sys` are [`Collector`]s and
//! run on every tick. Anything that starts a program or talks to a service is a
//! [`Source`]: it runs on its own, so a slow one never delays the others.

mod checks;
mod containers;
mod disk;
mod fs;
mod gpu;
mod inventory;
mod kube;
mod logs;
mod network;
mod packages;
mod ping;
mod ports;
pub mod probe;
mod processes;
mod security;
mod sensors;
mod services;
mod storage;
mod system;
mod web;

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    time::{Duration, Instant, SystemTime},
};

use lightmon_protocol::{LogLine, Sample, state::State};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub use checks::Asked;
pub use fs::Root;
pub use ping::ServerLatency;

use crate::settings::Settings;

pub trait Collector: Send {
    fn collect(&mut self, out: &mut Batch);
}

pub trait Source: Send + 'static {
    const EVERY: Duration;
    fn read(&mut self, out: &mut Batch) -> impl Future<Output = ()> + Send;
}

/// What was read in one go, all stamped with the same time.
pub struct Batch {
    t_ms: i64,
    /// Time since the previous reading, for turning counters into rates.
    pub seconds: f64,
    pub samples: Vec<Sample>,
    pub logs: Vec<LogLine>,
    pub state: State,
}

impl Batch {
    pub fn new(seconds: f64) -> Self {
        Self {
            t_ms: SystemTime::UNIX_EPOCH
                .elapsed()
                .map_or(0, |d| d.as_millis() as i64),
            seconds: seconds.max(0.001),
            samples: Vec::new(),
            logs: Vec::new(),
            state: State::default(),
        }
    }

    pub fn push(&mut self, name: &str, value: f64) {
        self.add(name, Default::default(), value);
    }

    pub fn push_labeled(&mut self, name: &str, label: &str, of: &str, value: f64) {
        self.add(name, [(label.into(), clip(of, 200))].into(), value);
    }

    /// Leaves out what the hardware does not report.
    pub fn push_some(&mut self, name: &str, label: &str, of: &str, value: Option<f64>) {
        if let Some(value) = value {
            self.push_labeled(name, label, of, value);
        }
    }

    fn add(&mut self, name: &str, labels: BTreeMap<String, String>, value: f64) {
        // JSON cannot carry NaN or infinity; one would poison the whole batch.
        if value.is_finite() {
            self.samples.push(Sample {
                t_ms: self.t_ms,
                name: name.into(),
                labels,
                value,
            });
        }
    }
}

/// At most `max` bytes, cut at a character, without control characters.
pub fn clip(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.trim().chars().filter(|c| !c.is_control()) {
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    out
}

/// Turns counters into rates. The first reading and a reset give nothing.
#[derive(Default)]
pub struct Rates(HashMap<String, f64>);

impl Rates {
    pub fn per_second(&mut self, key: String, value: f64, seconds: f64) -> Option<f64> {
        let before = self.0.insert(key, value)?;
        (value >= before).then_some((value - before) / seconds)
    }
}

/// Runs a program with fixed arguments. `None` if it is missing, slow or not text.
/// The exit code is ignored: `smartctl` uses it to report disk problems.
pub async fn run(program: &str, args: &[&str]) -> Option<String> {
    let child = tokio::process::Command::new(program)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = tokio::time::timeout(Duration::from_secs(20), child)
        .await
        .ok()?
        .ok()?;
    String::from_utf8(output.stdout).ok()
}

pub struct Collectors {
    quick: Vec<Box<dyn Collector>>,
    last: Instant,
    slow: UnboundedReceiver<Batch>,
}

fn spawn<S: Source>(mut source: S, to: &UnboundedSender<Batch>) {
    let to = to.clone();
    tokio::spawn(async move {
        let mut ticks = tokio::time::interval(S::EVERY);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut last = Instant::now();
        loop {
            ticks.tick().await;
            let mut batch = Batch::new(last.elapsed().as_secs_f64());
            last = Instant::now();
            source.read(&mut batch).await;
            if to.send(batch).is_err() {
                return;
            }
        }
    });
}

impl Collectors {
    pub fn new(
        root: Root,
        settings: &Settings,
        keep: &Path,
        server: ServerLatency,
        asked: Asked,
    ) -> anyhow::Result<Self> {
        let (to, slow) = unbounded_channel();
        let engines = containers::Engine::found(&root);
        let again = engines.iter().map(containers::Engine::again).collect();
        spawn(packages::Packages::new(root.clone(), again, keep), &to);
        spawn(security::SecuritySource(root.clone()), &to);
        for engine in engines {
            spawn(logs::Containers::new(engine.again(), settings), &to);
            spawn(engine, &to);
        }
        if let Some(kubelet) = kube::Kubelet::found()? {
            spawn(kubelet, &to);
            spawn(logs::Files::pods(root.clone(), keep, settings), &to);
        }
        spawn(logs::Journal::new(keep, settings), &to);
        spawn(logs::Files::new(root.clone(), keep, settings), &to);
        spawn(web::WebServers::new(root.clone(), settings)?, &to);
        spawn(checks::Checks::new(settings, asked)?, &to);
        spawn(server, &to);
        spawn(ports::Ports(root.clone()), &to);
        spawn(services::Services::default(), &to);
        spawn(gpu::Gpus(root.clone()), &to);
        spawn(inventory::InventorySource(root.clone()), &to);
        spawn(storage::Storage::new(root.clone()), &to);
        Ok(Self {
            quick: vec![
                Box::new(system::SystemCollector::new(root.clone())?),
                Box::new(disk::DiskCollector::new(root.clone())?),
                Box::new(network::NetworkCollector::new(root.clone())),
                Box::new(processes::ProcessCollector::new(root.clone())?),
                Box::new(sensors::SensorCollector::new(root)),
            ],
            last: Instant::now(),
            slow,
        })
    }

    /// Only what the Kubernetes API says about the cluster, nothing of this machine.
    pub fn cluster(keep: &Path) -> anyhow::Result<Self> {
        let (to, slow) = unbounded_channel();
        spawn(kube::ClusterSource::new(keep)?, &to);
        Ok(Self {
            quick: vec![Box::new(kube::Alive)],
            last: Instant::now(),
            slow,
        })
    }

    pub fn collect(&mut self) -> Batch {
        let mut batch = Batch::new(self.last.elapsed().as_secs_f64());
        self.last = Instant::now();
        for collector in &mut self.quick {
            collector.collect(&mut batch);
        }
        while let Ok(slow) = self.slow.try_recv() {
            batch.samples.extend(slow.samples);
            batch.logs.extend(slow.logs);
            // Docker and Podman side by side report into one list.
            if let (Some(all), Some(more)) = (&mut batch.state.containers, &slow.state.containers) {
                let runtime = more.first().map(|c| c.runtime.clone());
                let mut more = more.clone();
                all.retain(|c| Some(&c.runtime) != runtime.as_ref());
                all.append(&mut more);
                continue;
            }
            batch.state.merge(slow.state);
        }
        batch
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_finite_values_are_left_out() {
        let mut batch = Batch::new(1.0);
        batch.push("a", f64::NAN);
        batch.push("b", f64::INFINITY);
        batch.push_labeled("c", "core", "0", 1.0);
        assert_eq!(batch.samples.len(), 1);
        assert_eq!(batch.samples[0].labels["core"], "0");
    }

    #[test]
    fn rates_need_two_readings_and_survive_a_reset() {
        let mut rates = Rates::default();
        assert_eq!(rates.per_second("a".into(), 100.0, 10.0), None);
        assert_eq!(rates.per_second("a".into(), 150.0, 10.0), Some(5.0));
        assert_eq!(rates.per_second("a".into(), 10.0, 10.0), None);
        assert_eq!(rates.per_second("a".into(), 20.0, 10.0), Some(1.0));
    }

    #[test]
    fn clip_keeps_whole_characters() {
        assert_eq!(clip(" suhu °C\n", 7), "suhu °");
        assert_eq!(clip("a\0b", 9), "ab");
    }

    #[tokio::test]
    async fn a_missing_program_is_not_an_error() {
        assert_eq!(run("lightmon-no-such-program", &[]).await, None);
    }
}
