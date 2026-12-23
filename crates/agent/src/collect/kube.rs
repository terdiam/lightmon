//! Kubernetes. One agent in the cluster asks the API server about its objects and
//! events; the agent on each node asks its own kubelet about usage. Both only read,
//! and neither may read Secrets (see deploy/kubernetes.yml).

use std::{
    collections::{BTreeMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result, ensure};
use lightmon_protocol::{
    LogLine,
    state::{Claim, Cluster, Container, Node, Pod, Status, Workload},
};
use serde_json::Value;

use super::{Batch, Collector, Source, clip, logs};

const ACCOUNT: &str = "/var/run/secrets/kubernetes.io/serviceaccount";
/// Sent to the server of each kind, the ones in trouble first.
const MAX_ITEMS: usize = 1_000;
const MAX_EVENTS: usize = 500;
const MAX_PAGE: usize = 64 * 1024 * 1024;
/// How long something may take to start before it counts as a problem.
const PATIENCE_MS: i64 = 5 * 60 * 1_000;

struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    fn new(host: &str, port: &str, insecure: bool) -> Result<Self> {
        let ca = fs::read(format!("{ACCOUNT}/ca.crt")).context("not in a Kubernetes pod")?;
        let ca = reqwest::Certificate::from_pem_bundle(&ca)?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .tls_certs_only(ca)
            .tls_danger_accept_invalid_certs(insecure)
            .build()?;
        let host = match host.contains(':') {
            true => format!("[{host}]"),
            false => host.to_string(),
        };
        let base = format!("https://{host}:{port}");
        Ok(Self { http, base })
    }

    async fn get(&self, path: &str) -> Result<Value> {
        // Kubernetes replaces the token about every hour.
        let token = fs::read_to_string(format!("{ACCOUNT}/token"))?;
        let url = format!("{}{path}", self.base);
        let request = self.http.get(url).bearer_auth(token.trim());
        let mut response = request.send().await?.error_for_status()?;
        let mut body = Vec::new();
        while let Some(part) = response.chunk().await? {
            body.extend_from_slice(&part);
            ensure!(body.len() <= MAX_PAGE, "answer too large: {path}");
        }
        Ok(serde_json::from_slice(&body)?)
    }

    /// Every object, page by page, so that a large cluster is never in memory whole.
    async fn each(&self, path: &str, mut take: impl FnMut(&Value)) -> Result<()> {
        let mut next = String::new();
        loop {
            let page = self.get(&format!("{path}?limit=250{next}")).await?;
            page["items"]
                .as_array()
                .into_iter()
                .flatten()
                .for_each(&mut take);
            match page["metadata"]["continue"].as_str() {
                Some(token) if !token.is_empty() => next = format!("&continue={token}"),
                _ => return Ok(()),
            }
        }
    }
}

fn text(value: &Value) -> String {
    clip(value.as_str().unwrap_or_default(), 200)
}

fn time_ms(value: &Value) -> Option<i64> {
    logs::rfc3339(value.as_str()?)
}

/// `500m`, `2`, `128Mi`, `1e3` as a plain number.
fn quantity(value: &Value) -> Option<f64> {
    let text = value.as_str()?;
    let units = [
        ("Ki", 1024.0),
        ("Mi", 1024f64.powi(2)),
        ("Gi", 1024f64.powi(3)),
        ("Ti", 1024f64.powi(4)),
        ("Pi", 1024f64.powi(5)),
        ("n", 1e-9),
        ("u", 1e-6),
        ("m", 1e-3),
        ("k", 1e3),
        ("M", 1e6),
        ("G", 1e9),
        ("T", 1e12),
        ("P", 1e15),
    ];
    let unit = units.iter().find(|(unit, _)| text.ends_with(unit));
    let (unit, factor) = unit.copied().unwrap_or(("", 1.0));
    Some(text.strip_suffix(unit)?.parse::<f64>().ok()? * factor)
}

fn node(object: &Value) -> Node {
    let status = &object["status"];
    let on = |kind: &str| {
        let all = status["conditions"].as_array().into_iter().flatten();
        let found = all.into_iter().find(|c| c["type"] == kind);
        found.is_some_and(|c| c["status"] == "True")
    };
    let pressure = [
        "MemoryPressure",
        "DiskPressure",
        "PIDPressure",
        "NetworkUnavailable",
    ];
    let mut problems: Vec<&str> = pressure.into_iter().filter(|c| on(c)).collect();
    let ready = on("Ready");
    if !ready {
        problems.insert(0, "Not ready");
    }
    let state = match (ready, problems.is_empty()) {
        (false, _) => Status::Crit,
        (true, false) => Status::Warn,
        (true, true) => Status::Ok,
    };
    if object["spec"]["unschedulable"] == true {
        problems.push("Closed for new pods");
    }
    let detail = match problems.is_empty() {
        true => "Ready".into(),
        false => problems.join(", "),
    };
    let labels = object["metadata"]["labels"].as_object();
    let roles = labels.into_iter().flat_map(|l| l.keys());
    let roles = roles.filter_map(|k| k.strip_prefix("node-role.kubernetes.io/"));
    Node {
        name: text(&object["metadata"]["name"]),
        roles: clip(&roles.collect::<Vec<_>>().join(", "), 200),
        version: text(&status["nodeInfo"]["kubeletVersion"]),
        cpu: quantity(&status["allocatable"]["cpu"]).unwrap_or(0.0),
        memory_bytes: quantity(&status["allocatable"]["memory"]).unwrap_or(0.0),
        status: state,
        detail,
        ..Node::default()
    }
}

/// `(pod, containers that ran out of memory within the last hour)`
fn pod(object: &Value, now_ms: i64) -> (Pod, usize) {
    let status = &object["status"];
    let containers = || {
        ["initContainerStatuses", "containerStatuses"]
            .into_iter()
            .flat_map(|list| status[list].as_array().into_iter().flatten())
    };
    let started = time_ms(&object["metadata"]["creationTimestamp"]).unwrap_or(now_ms);
    let late = now_ms - started > PATIENCE_MS;
    let killed = |end: &Value| {
        let recent = time_ms(&end["finishedAt"]).is_some_and(|t| now_ms - t < 3_600_000);
        end["reason"] == "OOMKilled" && recent
    };
    let oom = containers()
        .filter(|c| killed(&c["lastState"]["terminated"]) || killed(&c["state"]["terminated"]))
        .count();
    // What keeps a container from running, unless that is only the usual start.
    // Between two attempts a crashing one is "terminated" for a moment.
    let stuck = containers().find_map(|c| {
        let (waiting, ended) = (&c["state"]["waiting"], &c["state"]["terminated"]);
        let reason = match ended["exitCode"].as_i64() {
            Some(code) if code != 0 => ended["reason"].as_str().unwrap_or("Error"),
            _ => waiting["reason"].as_str()?,
        };
        let usual = ["ContainerCreating", "PodInitializing"].contains(&reason);
        (!usual).then(|| clip(reason, 100))
    });
    let phase = text(&status["phase"]);
    let ready = status["conditions"].as_array().into_iter().flatten();
    let ready = ready
        .into_iter()
        .any(|c| c["type"] == "Ready" && c["status"] == "True");
    let unplaced = status["conditions"].as_array().into_iter().flatten();
    let unplaced = unplaced
        .into_iter()
        .find(|c| c["type"] == "PodScheduled" && c["status"] == "False");

    let (mut detail, state) = if object["metadata"]["deletionTimestamp"].is_string() {
        ("Ending".to_string(), Status::Off)
    } else if phase == "Succeeded" {
        ("Completed".to_string(), Status::Off)
    } else if phase == "Failed" {
        let reason = text(&status["reason"]);
        let reason = if reason.is_empty() {
            "Failed".into()
        } else {
            reason
        };
        (reason, Status::Warn)
    } else if let Some(reason) = stuck {
        (reason, Status::Crit)
    } else if phase == "Pending" {
        let why = unplaced.map(|c| clip(c["message"].as_str().unwrap_or_default(), 300));
        let why = why
            .filter(|w| !w.is_empty())
            .map_or(String::new(), |w| format!(": {w}"));
        let state = if late { Status::Crit } else { Status::Off };
        (format!("Pending{why}"), state)
    } else if !ready {
        let state = if late { Status::Warn } else { Status::Off };
        ("Not ready".to_string(), state)
    } else {
        ("Running".to_string(), Status::Ok)
    };
    if oom > 0 {
        detail.push_str(", ran out of memory");
    }
    let restarts = containers()
        .filter_map(|c| c["restartCount"].as_u64())
        .sum::<u64>();
    let pod = Pod {
        namespace: text(&object["metadata"]["namespace"]),
        name: text(&object["metadata"]["name"]),
        node: text(&object["spec"]["nodeName"]),
        restarts: restarts.min(u64::from(u32::MAX)) as u32,
        since_ms: started,
        status: if oom > 0 {
            state.max(Status::Warn)
        } else {
            state
        },
        detail,
    };
    (pod, oom)
}

/// CPU and memory that a pod asked for, which is what the scheduler counts.
fn requested(object: &Value) -> (f64, f64) {
    let containers = object["spec"]["containers"]
        .as_array()
        .into_iter()
        .flatten();
    let mut sum = (0.0, 0.0);
    for container in containers {
        let requests = &container["resources"]["requests"];
        sum.0 += quantity(&requests["cpu"]).unwrap_or(0.0);
        sum.1 += quantity(&requests["memory"]).unwrap_or(0.0);
    }
    sum
}

fn workload(kind: &str, object: &Value) -> Workload {
    let number = |value: &Value| value.as_u64().unwrap_or(0).min(u64::from(u32::MAX)) as u32;
    let status = &object["status"];
    let (ready, wanted) = match kind {
        "DaemonSet" => (&status["numberReady"], &status["desiredNumberScheduled"]),
        _ => (&status["readyReplicas"], &object["spec"]["replicas"]),
    };
    let (ready, wanted) = (number(ready), number(wanted));
    Workload {
        namespace: text(&object["metadata"]["namespace"]),
        kind: kind.into(),
        name: text(&object["metadata"]["name"]),
        ready,
        wanted,
        status: match (ready, wanted) {
            (_, 0) => Status::Off,
            (0, _) => Status::Crit,
            (r, w) if r < w => Status::Warn,
            _ => Status::Ok,
        },
    }
}

fn claim(object: &Value) -> Claim {
    let phase = text(&object["status"]["phase"]);
    Claim {
        namespace: text(&object["metadata"]["namespace"]),
        name: text(&object["metadata"]["name"]),
        class: text(&object["spec"]["storageClassName"]),
        size_bytes: quantity(&object["status"]["capacity"]["storage"])
            .or_else(|| quantity(&object["spec"]["resources"]["requests"]["storage"]))
            .unwrap_or(0.0),
        // Pending is normal until a pod asks for the volume.
        status: match phase.as_str() {
            "Bound" => Status::Ok,
            "Lost" => Status::Crit,
            _ => Status::Off,
        },
        phase,
    }
}

/// `(time, key, line)`; the key tells a repeated event from one already sent.
fn event(object: &Value) -> Option<(i64, String, LogLine)> {
    let count = object["series"]["count"]
        .as_u64()
        .or(object["count"].as_u64());
    let t_ms = time_ms(&object["series"]["lastObservedTime"])
        .or_else(|| time_ms(&object["lastTimestamp"]))
        .or_else(|| time_ms(&object["eventTime"]))
        .or_else(|| time_ms(&object["metadata"]["creationTimestamp"]))?;
    let about = &object["involvedObject"];
    let times = count
        .filter(|n| *n > 1)
        .map_or(String::new(), |n| format!(" ({n} times)"));
    let line = LogLine {
        t_ms,
        source: clip(
            &format!(
                "{}/{}/{}",
                about["namespace"].as_str().unwrap_or("cluster"),
                about["kind"].as_str().unwrap_or_default(),
                about["name"].as_str().unwrap_or_default()
            ),
            200,
        ),
        level: if object["type"] == "Warning" { 4 } else { 6 },
        message: logs::clean(&format!(
            "{}: {}{times}",
            object["reason"].as_str().unwrap_or("Event"),
            object["message"].as_str().unwrap_or_default()
        )),
    };
    let key = format!("{} {t_ms} {count:?}", object["metadata"]["uid"]);
    Some((t_ms, key, line))
}

/// Tells the server that the agent lives, also between two readings.
pub struct Alive;

impl Collector for Alive {
    fn collect(&mut self, out: &mut Batch) {
        out.push("agent_up", 1.0);
    }
}

pub struct ClusterSource {
    api: Api,
    place: PathBuf,
    /// Events before this were sent.
    since: i64,
    sent: HashSet<String>,
}

impl ClusterSource {
    pub fn new(keep: &Path) -> Result<Self> {
        let host = env::var("KUBERNETES_SERVICE_HOST").context("not in a Kubernetes pod")?;
        let port = env::var("KUBERNETES_SERVICE_PORT").unwrap_or_else(|_| "443".into());
        let place = keep.join("events.json");
        let since = match logs::load::<i64>(&place) {
            0 => logs::now_ms(),
            saved => saved,
        };
        Ok(Self {
            api: Api::new(&host, &port, false)?,
            place,
            since,
            sent: HashSet::new(),
        })
    }

    async fn objects(&self, out: &mut Batch) -> Result<()> {
        let mut cluster = Cluster {
            version: text(&self.api.get("/version").await?["gitVersion"]),
            ..Cluster::default()
        };
        let mut nodes = BTreeMap::new();
        self.api
            .each("/api/v1/nodes", |o| {
                let node = node(o);
                nodes.insert(node.name.clone(), node);
            })
            .await?;

        let now_ms = logs::now_ms();
        // Zeros too, so that a problem that is over also ends its alert.
        let mut namespaces: BTreeMap<String, (usize, usize)> = BTreeMap::new();
        self.api
            .each("/api/v1/pods", |o| {
                let (pod, oom) = pod(o, now_ms);
                let counts = namespaces.entry(pod.namespace.clone()).or_default();
                counts.0 += usize::from(pod.status == Status::Crit);
                counts.1 += oom;
                let ended = ["Succeeded", "Failed"].map(Value::from);
                if let Some(node) = nodes.get_mut(&pod.node)
                    && !ended.contains(&o["status"]["phase"])
                {
                    let (cpu, memory) = requested(o);
                    node.pods += 1;
                    node.cpu_requested += cpu;
                    node.memory_requested_bytes += memory;
                }
                cluster.pods.push(pod);
            })
            .await?;
        for (kind, path) in [
            ("Deployment", "/apis/apps/v1/deployments"),
            ("StatefulSet", "/apis/apps/v1/statefulsets"),
            ("DaemonSet", "/apis/apps/v1/daemonsets"),
        ] {
            let take = |o: &Value| cluster.workloads.push(workload(kind, o));
            self.api.each(path, take).await?;
        }
        let take = |o: &Value| cluster.claims.push(claim(o));
        self.api
            .each("/api/v1/persistentvolumeclaims", take)
            .await?;

        for node in nodes.values() {
            let ok = f64::from(node.status == Status::Ok);
            out.push_labeled("kube_node_ok", "node", &node.name, ok);
            for (name, part, all) in [
                ("kube_cpu_requested_percent", node.cpu_requested, node.cpu),
                (
                    "kube_memory_requested_percent",
                    node.memory_requested_bytes,
                    node.memory_bytes,
                ),
            ] {
                // Without a size this is a division by zero, which `push` leaves out.
                out.push_labeled(name, "node", &node.name, part / all * 100.0);
            }
        }
        for (namespace, (failing, oom)) in namespaces {
            out.push_labeled("kube_pods_failing", "namespace", &namespace, failing as f64);
            out.push_labeled("kube_oom_kills", "namespace", &namespace, oom as f64);
        }
        for w in cluster.workloads.iter().filter(|w| w.wanted > 0) {
            let name = format!("{}/{} {}", w.namespace, w.kind, w.name);
            let ok = f64::from(w.status == Status::Ok);
            out.push_labeled("kube_workload_ok", "workload", &name, ok);
        }

        cluster.nodes = nodes.into_values().collect();
        cluster.pods_total = cluster.pods.len() as u32;
        cluster
            .nodes
            .sort_by(|a, b| b.status.cmp(&a.status).then(a.name.cmp(&b.name)));
        // Workloads that are switched off come last, not before the healthy ones.
        let order = |s: Status| match s {
            Status::Crit => 0,
            Status::Warn => 1,
            Status::Ok => 2,
            Status::Off => 3,
        };
        cluster
            .pods
            .sort_by_cached_key(|p| (order(p.status), p.namespace.clone(), p.name.clone()));
        cluster
            .workloads
            .sort_by_cached_key(|w| (order(w.status), w.namespace.clone(), w.name.clone()));
        cluster
            .claims
            .sort_by_cached_key(|c| (order(c.status), c.namespace.clone(), c.name.clone()));
        cluster.pods.truncate(MAX_ITEMS);
        cluster.workloads.truncate(MAX_ITEMS);
        cluster.claims.truncate(MAX_ITEMS);
        out.state.kubernetes = Some(cluster);
        Ok(())
    }

    async fn events(&mut self, out: &mut Batch) -> Result<()> {
        let mut seen = HashSet::new();
        let mut lines = Vec::new();
        let (since, sent) = (self.since, &self.sent);
        let mut latest = since;
        self.api
            .each("/api/v1/events", |o| {
                let Some((t_ms, key, line)) = event(o) else {
                    return;
                };
                latest = latest.max(t_ms);
                // Events have whole seconds: several share the last one.
                if t_ms >= since && !sent.contains(&key) {
                    lines.push(line);
                }
                seen.insert(key);
            })
            .await?;
        lines.sort_by_key(|l| l.t_ms);
        // Of a flood, the newest.
        out.logs
            .extend(lines.split_off(lines.len().saturating_sub(MAX_EVENTS)));
        self.sent = seen;
        // A clock that runs ahead must not silence the events after it.
        self.since = latest.min(logs::now_ms());
        logs::save(&self.place, &self.since);
        Ok(())
    }
}

impl Source for ClusterSource {
    const EVERY: Duration = Duration::from_secs(30);

    async fn read(&mut self, out: &mut Batch) {
        let mut result = self.objects(out).await;
        if result.is_ok() {
            result = self.events(out).await;
        }
        out.push("kube_api_ok", f64::from(result.is_ok()));
        if let Err(e) = result {
            tracing::warn!("the Kubernetes API: {e:#}");
        }
    }
}

/// Usage of the pods on this node, from its kubelet.
pub struct Kubelet(Api);

impl Kubelet {
    /// `None` outside Kubernetes. `LIGHTMON_NODE_IP` comes from deploy/kubernetes.yml.
    pub fn found() -> Result<Option<Self>> {
        let Ok(ip) = env::var("LIGHTMON_NODE_IP") else {
            return Ok(None);
        };
        // kubeadm gives kubelets certificates that nobody signed, unless told otherwise.
        let insecure = env::var("LIGHTMON_KUBELET_INSECURE").is_ok_and(|v| v == "1");
        Ok(Some(Self(Api::new(&ip, "10250", insecure)?)))
    }
}

fn usage(summary: &Value, out: &mut Batch) {
    let mut containers = Vec::new();
    // A volume used by several pods is in the list of each.
    let mut volumes = BTreeMap::new();
    for pod in summary["pods"].as_array().into_iter().flatten() {
        let about = &pod["podRef"];
        let of = format!("{}/{}", text(&about["namespace"]), text(&about["name"]));
        for c in pod["containers"].as_array().into_iter().flatten() {
            let name = format!("{of}/{}", text(&c["name"]));
            let cpu = c["cpu"]["usageNanoCores"].as_f64().map(|n| n / 1e7);
            let memory = c["memory"]["workingSetBytes"].as_f64();
            out.push_some("container_cpu_percent", "container", &name, cpu);
            out.push_some("container_memory_bytes", "container", &name, memory);
            containers.push(Container {
                name,
                runtime: "kubernetes".into(),
                state: "running".into(),
                cpu_percent: cpu,
                memory_bytes: memory,
                memory_limit_bytes: None,
                ..Container::default()
            });
        }
        for v in pod["volume"].as_array().into_iter().flatten() {
            let claim = &v["pvcRef"];
            if let (Some(name), Some(used), Some(all)) = (
                claim["name"].as_str(),
                v["usedBytes"].as_f64(),
                v["capacityBytes"].as_f64(),
            ) {
                let name = format!("{}/{name}", text(&claim["namespace"]));
                volumes.insert(name, used / all * 100.0);
            }
        }
    }
    for (claim, percent) in volumes {
        out.push_labeled("volume_used_percent", "claim", &claim, percent);
    }
    containers.sort_by(|a, b| a.name.cmp(&b.name));
    containers.truncate(300);
    out.state.containers = Some(containers);
}

impl Source for Kubelet {
    const EVERY: Duration = Duration::from_secs(15);

    async fn read(&mut self, out: &mut Batch) {
        match self.0.get("/stats/summary").await {
            Ok(summary) => usage(&summary, out),
            Err(e) => tracing::warn!("the kubelet: {e:#}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const NOW: i64 = 1_797_969_600_000; // 2026-12-22T20:00:00Z
    const OLD: &str = "2026-12-22T19:00:00Z";
    const NEW: &str = "2026-12-22T19:59:00Z";

    #[test]
    fn quantities() {
        for (text, number) in [
            ("500m", 0.5),
            ("2", 2.0),
            ("128Mi", 134_217_728.0),
            ("1Gi", 1_073_741_824.0),
            ("1e3", 1000.0),
            ("250M", 250e6),
            ("16361032Ki", 16_753_696_768.0),
        ] {
            let got = quantity(&json!(text)).unwrap();
            assert!((got - number).abs() < 1e-6, "{text}: {got}");
        }
        assert_eq!(quantity(&json!("lots")), None);
        assert_eq!(quantity(&json!(null)), None);
    }

    #[test]
    fn states_of_a_pod() {
        let make = |created: &str, status: Value| json!({ "metadata": { "namespace": "shop", "name": "p", "creationTimestamp": created }, "status": status });
        let ready = json!([{ "type": "Ready", "status": "True" }]);
        let waiting = |reason: &str| {
            json!([{ "restartCount": 4, "state": { "waiting": { "reason": reason } },
                "lastState": { "terminated": { "reason": "OOMKilled", "finishedAt": NEW } } }])
        };
        let unplaced = json!([{ "type": "PodScheduled", "status": "False", "message": "0/1 nodes are available" }]);
        for (object, detail, status) in [
            (
                make(OLD, json!({ "phase": "Running", "conditions": ready })),
                "Running",
                Status::Ok,
            ),
            (
                make(OLD, json!({ "phase": "Succeeded" })),
                "Completed",
                Status::Off,
            ),
            (
                make(OLD, json!({ "phase": "Failed", "reason": "Evicted" })),
                "Evicted",
                Status::Warn,
            ),
            (
                make(
                    NEW,
                    json!({ "phase": "Running", "containerStatuses": waiting("CrashLoopBackOff") }),
                ),
                "CrashLoopBackOff, ran out of memory",
                Status::Crit,
            ),
            (
                make(OLD, json!({ "phase": "Pending", "conditions": unplaced })),
                "Pending: 0/1 nodes are available",
                Status::Crit,
            ),
            (
                make(
                    NEW,
                    json!({ "phase": "Running", "containerStatuses": [{ "state": { "terminated": { "exitCode": 1, "reason": "Error" } } }] }),
                ),
                "Error",
                Status::Crit,
            ),
            (
                make(NEW, json!({ "phase": "Pending" })),
                "Pending",
                Status::Off,
            ),
            (
                make(NEW, json!({ "phase": "Running" })),
                "Not ready",
                Status::Off,
            ),
            (
                make(OLD, json!({ "phase": "Running" })),
                "Not ready",
                Status::Warn,
            ),
        ] {
            let (pod, _) = pod(&object, NOW);
            assert_eq!(
                (pod.detail.as_str(), pod.status),
                (detail, status),
                "{object}"
            );
        }
        let crashed = make(
            NEW,
            json!({ "phase": "Running", "containerStatuses": waiting("CrashLoopBackOff") }),
        );
        let (crashed, oom) = pod(&crashed, NOW);
        assert_eq!((crashed.restarts, oom), (4, 1));
    }

    #[test]
    fn workloads_and_nodes() {
        let of = |kind: &str, object: Value| {
            let w = workload(kind, &object);
            (w.ready, w.wanted, w.status)
        };
        let some = json!({ "spec": { "replicas": 3 }, "status": { "readyReplicas": 2 } });
        assert_eq!(of("Deployment", some), (2, 3, Status::Warn));
        let none = json!({ "spec": { "replicas": 1 }, "status": {} });
        assert_eq!(of("StatefulSet", none), (0, 1, Status::Crit));
        let off = json!({ "spec": { "replicas": 0 }, "status": {} });
        assert_eq!(of("Deployment", off), (0, 0, Status::Off));
        let all = json!({ "status": { "numberReady": 2, "desiredNumberScheduled": 2 } });
        assert_eq!(of("DaemonSet", all), (2, 2, Status::Ok));

        let full = node(&json!({
            "metadata": { "name": "n1", "labels": { "node-role.kubernetes.io/control-plane": "true" } },
            "spec": { "unschedulable": true },
            "status": { "allocatable": { "cpu": "4", "memory": "1Gi" }, "conditions": [
                { "type": "Ready", "status": "True" }, { "type": "DiskPressure", "status": "True" }] }
        }));
        assert_eq!(full.status, Status::Warn);
        assert_eq!(full.detail, "DiskPressure, Closed for new pods");
        assert_eq!((full.roles.as_str(), full.cpu), ("control-plane", 4.0));
        assert_eq!(
            node(&json!({ "metadata": { "name": "n2" } })).status,
            Status::Crit
        );
    }

    #[test]
    fn events_are_lines() {
        let object = json!({ "metadata": { "uid": "u1" }, "type": "Warning", "reason": "BackOff",
            "message": "restarting with password=hunter2", "count": 3, "lastTimestamp": NEW,
            "involvedObject": { "kind": "Pod", "namespace": "shop", "name": "cart-1" } });
        let (t_ms, key, line) = event(&object).unwrap();
        assert_eq!(t_ms, NOW - 60_000);
        assert_eq!((line.source.as_str(), line.level), ("shop/Pod/cart-1", 4));
        assert_eq!(
            line.message,
            "BackOff: restarting with password=[redacted] (3 times)"
        );
        let mut again = object.clone();
        again["count"] = json!(4);
        assert_ne!(event(&again).unwrap().1, key);
    }

    #[test]
    fn kubelet_summary() {
        let volume = json!([{ "name": "data", "usedBytes": 25, "capacityBytes": 100, "pvcRef": { "name": "db", "namespace": "shop" } },
            { "name": "tmp", "usedBytes": 1, "capacityBytes": 2 }]);
        let summary = json!({ "pods": [{ "podRef": { "name": "cart-1", "namespace": "shop" }, "volume": volume,
            "containers": [{ "name": "app", "cpu": { "usageNanoCores": 250_000_000u64 }, "memory": { "workingSetBytes": 1000 } }] }] });
        let mut out = Batch::new(15.0);
        usage(&summary, &mut out);
        let got: Vec<_> = out
            .samples
            .iter()
            .map(|s| {
                (
                    s.name.as_str(),
                    s.labels.values().next().unwrap().as_str(),
                    s.value,
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("container_cpu_percent", "shop/cart-1/app", 25.0),
                ("container_memory_bytes", "shop/cart-1/app", 1000.0),
                ("volume_used_percent", "shop/db", 25.0),
            ]
        );
    }
}
