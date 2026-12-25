//! Docker and Podman, which speak the same API over a local socket. Only read
//! requests are made. Access to the socket is as good as root, so the agent uses
//! it only when an admin added it to the socket's group.

use std::{path::Path, time::Duration};

use lightmon_protocol::state::{Container, Status};
use serde_json::Value;

use super::{Batch, Rates, Root, Source, clip};

const MAX_CONTAINERS: usize = 300;
const MAX_ANSWER: usize = 8 * 1024 * 1024;

pub struct Engine {
    runtime: &'static str,
    http: reqwest::Client,
    rates: Rates,
}

impl Engine {
    pub fn found(root: &Root) -> Vec<Self> {
        let sockets = [
            ("docker", "run/docker.sock"),
            ("podman", "run/podman/podman.sock"),
        ];
        let open = |(runtime, socket): (&'static str, &str)| {
            let path = root.0.join(socket);
            // Podman can answer on Docker's socket through a link: count it once.
            if !path.exists() || (runtime == "docker" && is_podman(&path)) {
                return None;
            }
            let builder = reqwest::Client::builder()
                .unix_socket(path)
                .timeout(Duration::from_secs(10));
            let http = crate::http::build(builder).ok()?;
            Some(Self {
                runtime,
                http,
                rates: Rates::default(),
            })
        };
        sockets.into_iter().filter_map(open).collect()
    }

    /// A second one for the logs, so neither waits for the other.
    pub fn again(&self) -> Self {
        Self {
            runtime: self.runtime,
            http: self.http.clone(),
            rates: Rates::default(),
        }
    }

    pub async fn get(&self, path: &str) -> Option<Value> {
        serde_json::from_slice(&self.bytes(path).await?).ok()
    }

    /// `None` for an error or more than `MAX_ANSWER`.
    pub async fn bytes(&self, path: &str) -> Option<Vec<u8>> {
        self.bytes_up_to(path, MAX_ANSWER).await
    }

    pub async fn bytes_up_to(&self, path: &str, max: usize) -> Option<Vec<u8>> {
        let response = self.http.get(format!("http://localhost{path}")).send();
        let mut response = response.await.ok()?.error_for_status().ok()?;
        let mut body = Vec::new();
        while let Some(part) = response.chunk().await.ok()? {
            body.extend_from_slice(&part);
            if body.len() > max {
                return None;
            }
        }
        Some(body)
    }
}

fn is_podman(path: &Path) -> bool {
    std::fs::canonicalize(path).is_ok_and(|p| p.to_string_lossy().contains("podman"))
}

impl Source for Engine {
    const EVERY: Duration = Duration::from_secs(15);

    async fn read(&mut self, out: &mut Batch) {
        let Some(Value::Array(list)) = self.get("/containers/json?all=1").await else {
            return;
        };
        let mut containers = Vec::new();
        for entry in list.iter().take(MAX_CONTAINERS) {
            // The id goes into a path: nothing but hex.
            let Some(id) = entry["Id"]
                .as_str()
                .filter(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit()))
            else {
                continue;
            };
            let details = self.get(&format!("/containers/{id}/json")).await;
            let mut container = describe(self.runtime, entry, &details.unwrap_or_default());
            if container.state == "running"
                && let Some(stats) = self
                    .get(&format!(
                        "/containers/{id}/stats?stream=false&one-shot=true"
                    ))
                    .await
            {
                self.usage(id, &stats, &mut container, out);
            }
            if container.status != Status::Off {
                let ok = f64::from(container.status == Status::Ok);
                out.push_labeled("container_ok", "container", &container.name, ok);
            }
            containers.push(container);
        }
        containers.sort_by(|a, b| b.status.cmp(&a.status).then(a.name.cmp(&b.name)));
        out.state.containers = Some(containers);
    }
}

impl Engine {
    fn usage(&mut self, id: &str, stats: &Value, container: &mut Container, out: &mut Batch) {
        let name = container.name.clone();
        let mut rate = |key: &str, value: Option<f64>| {
            self.rates
                .per_second(format!("{id} {key}"), value?, out.seconds)
        };
        let cpu = stats["cpu_stats"]["cpu_usage"]["total_usage"].as_f64();
        container.cpu_percent = rate("cpu", cpu.map(|ns| ns / 1e7));

        // Like `docker stats`: cache that can be dropped at any time is not usage.
        let memory = &stats["memory_stats"];
        let cache = memory["stats"]["inactive_file"].as_f64().unwrap_or(0.0);
        container.memory_bytes = memory["usage"].as_f64().map(|u| (u - cache).max(0.0));
        container.memory_limit_bytes = memory["limit"].as_f64().filter(|l| *l > 0.0);

        let network = |field: &str| {
            let all = stats["networks"].as_object()?.values();
            Some(all.filter_map(|n| n[field].as_f64()).sum())
        };
        let disk = |kind: &str| {
            let all = stats["blkio_stats"]["io_service_bytes_recursive"].as_array()?;
            let same = |e: &&Value| {
                e["op"]
                    .as_str()
                    .is_some_and(|o| o.eq_ignore_ascii_case(kind))
            };
            Some(
                all.iter()
                    .filter(same)
                    .filter_map(|e| e["value"].as_f64())
                    .sum(),
            )
        };
        for (metric, value) in [
            ("container_cpu_percent", container.cpu_percent),
            ("container_memory_bytes", container.memory_bytes),
            (
                "container_net_rx_bytes_per_second",
                rate("rx", network("rx_bytes")),
            ),
            (
                "container_net_tx_bytes_per_second",
                rate("tx", network("tx_bytes")),
            ),
            (
                "container_disk_read_bytes_per_second",
                rate("read", disk("read")),
            ),
            (
                "container_disk_write_bytes_per_second",
                rate("write", disk("write")),
            ),
        ] {
            out.push_some(metric, "container", &name, value);
        }
    }
}

fn describe(runtime: &str, entry: &Value, details: &Value) -> Container {
    let text = |v: &Value, max| v.as_str().map_or(String::new(), |t| clip(t, max));
    let state = text(&entry["State"], 40).to_lowercase();
    let health = details["State"]["Health"]["Status"]
        .as_str()
        .or(details["State"]["Healthcheck"]["Status"].as_str())
        .unwrap_or_default();
    let exit = details["State"]["ExitCode"].as_i64().unwrap_or(0);
    let killed = details["State"]["OOMKilled"].as_bool().unwrap_or(false);
    Container {
        name: text(&entry["Names"][0], 200)
            .trim_start_matches('/')
            .to_string(),
        image: text(&entry["Image"], 200),
        runtime: runtime.into(),
        detail: text(&entry["Status"], 120),
        restarts: details["RestartCount"].as_u64().unwrap_or(0) as u32,
        status: match state.as_str() {
            "running" if health == "unhealthy" => Status::Crit,
            "running" => Status::Ok,
            "restarting" | "dead" => Status::Crit,
            // 143 and 137 are how a normal `docker stop` ends.
            "exited" | "stopped" if killed || ![0, 137, 143].contains(&exit) => Status::Warn,
            _ => Status::Off,
        },
        state,
        cpu_percent: None,
        memory_bytes: None,
        memory_limit_bytes: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn container_states() {
        let status = |state: &str, details: Value| {
            let entry =
                json!({"Names": ["/app"], "Image": "app:1", "State": state, "Status": "Up"});
            describe("docker", &entry, &details).status
        };
        assert_eq!(status("running", json!({})), Status::Ok);
        let sick = json!({"State": {"Health": {"Status": "unhealthy"}}});
        assert_eq!(status("running", sick), Status::Crit);
        assert_eq!(status("restarting", json!({})), Status::Crit);
        let exit = |code| json!({"State": {"ExitCode": code}});
        assert_eq!(status("exited", exit(0)), Status::Off);
        assert_eq!(status("exited", exit(143)), Status::Off);
        assert_eq!(status("exited", exit(1)), Status::Warn);
        let oom = json!({"State": {"ExitCode": 137, "OOMKilled": true}});
        assert_eq!(status("exited", oom), Status::Warn);
    }

    #[test]
    fn usage_like_docker_stats() {
        let mut engine = Engine {
            runtime: "docker",
            http: reqwest::Client::new(),
            rates: Rates::default(),
        };
        let stats = |cpu: u64, rx: u64| {
            json!({
                "cpu_stats": {"cpu_usage": {"total_usage": cpu}},
                "memory_stats": {"usage": 1000, "limit": 4000, "stats": {"inactive_file": 400}},
                "networks": {"eth0": {"rx_bytes": rx, "tx_bytes": 0}, "eth1": {"rx_bytes": 0, "tx_bytes": 0}},
                "blkio_stats": {"io_service_bytes_recursive": null}
            })
        };
        let mut container = Container {
            name: "app".into(),
            ..Container::default()
        };
        engine.usage("ab", &stats(0, 0), &mut container, &mut Batch::new(10.0));
        let mut out = Batch::new(10.0);
        engine.usage("ab", &stats(15_000_000_000, 500), &mut container, &mut out);
        assert_eq!(container.cpu_percent, Some(150.0), "one and a half cores");
        assert_eq!(container.memory_bytes, Some(600.0));
        let names: Vec<_> = out
            .samples
            .iter()
            .map(|s| (s.name.as_str(), s.value))
            .collect();
        assert_eq!(names[2], ("container_net_rx_bytes_per_second", 50.0));
        assert_eq!(names.len(), 4, "no disk numbers when the engine has none");
    }
}
