//! Pretends to be many hosts: `load <url> <server key> <cluster token> <hosts> <seconds>`.
//! Each sends 100 values every 10 seconds, at its own moment, like the real agent.

use std::time::{Duration, Instant, SystemTime};

use lightmon_protocol::{
    ENROLL_PATH, EnrollRequest, INGEST_PATH, IngestRequest, Keypair, Sample, seal_request,
};
use tokio::{task::JoinSet, time};

const VALUES: usize = 100;
const EVERY: Duration = Duration::from_secs(10);

fn now_us() -> i64 {
    SystemTime::UNIX_EPOCH.elapsed().unwrap().as_micros() as i64
}

fn values(host: usize, round: usize) -> Vec<Sample> {
    let sample = |i: usize| {
        let (name, labels) = match i {
            0 => ("cpu_percent".to_string(), [].into()),
            1 => ("memory_percent".to_string(), [].into()),
            2 => ("load_1".to_string(), [].into()),
            3 => (
                "disk_percent".to_string(),
                [("mount".into(), "/".into())].into(),
            ),
            _ => (
                format!("load_test_{}", i % 20),
                [("part".into(), (i / 20).to_string())].into(),
            ),
        };
        Sample {
            t_ms: now_us() / 1_000,
            name,
            labels,
            value: 40.0 + 10.0 * ((host * 7 + round + i * 13) as f64 / 9.0).sin(),
        }
    };
    (0..VALUES).map(sample).collect()
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [url, key, token, hosts, seconds] = &args[..] else {
        panic!("usage: load <url> <server key> <cluster token> <hosts> <seconds>");
    };
    let key: [u8; 32] = hex::decode(key).unwrap().try_into().unwrap();
    let hosts: usize = hosts.parse().unwrap();
    let rounds = seconds.parse::<usize>().unwrap() / EVERY.as_secs() as usize;
    let http = reqwest::Client::new();

    let mut tasks = JoinSet::new();
    for host in 0..hosts {
        let (http, url, token) = (http.clone(), url.clone(), token.clone());
        tasks.spawn(async move {
            // The same hosts again in the next run. Not the first byte: X25519 ignores
            // some of its bits.
            let mut secret = [7; 32];
            secret[8..16].copy_from_slice(&(host as u64).to_le_bytes());
            let agent = Keypair::from_secret(&secret).unwrap();
            time::sleep(EVERY.mul_f64(host as f64 / hosts as f64)).await;
            let send = async |path: &str, body: Vec<u8>| {
                let started = Instant::now();
                let answer = http.post(format!("{url}{path}")).body(body).send().await;
                (answer.is_ok_and(|a| a.status() == 200), started.elapsed())
            };
            let request = EnrollRequest {
                sent_at_us: now_us(),
                token,
                hostname: format!("load-{host:04}"),
                os: "load test".into(),
                kernel: String::new(),
            };
            let (body, _) = seal_request(&key, &agent, ENROLL_PATH, &request).unwrap();
            assert!(send(ENROLL_PATH, body).await.0, "could not enroll");
            let mut timer = time::interval(EVERY);
            let mut results = Vec::new();
            for round in 0..rounds {
                timer.tick().await;
                let request = IngestRequest {
                    sent_at_us: now_us(),
                    samples: values(host, round),
                    logs: Vec::new(),
                    state: Default::default(),
                };
                let (body, _) = seal_request(&key, &agent, INGEST_PATH, &request).unwrap();
                results.push(send(INGEST_PATH, body).await);
            }
            results
        });
    }
    let all: Vec<_> = tasks.join_all().await.into_iter().flatten().collect();
    let failed = all.iter().filter(|(fine, _)| !fine).count();
    let mut took: Vec<_> = all.iter().map(|(_, took)| *took).collect();
    took.sort();
    let at = |part: f64| took[((took.len() - 1) as f64 * part) as usize];
    println!(
        "{} requests with {} values, {failed} failed; answer after {:?} (half), {:?} (95%), {:?} (worst)",
        all.len(),
        all.len() * VALUES,
        at(0.5),
        at(0.95),
        at(1.0)
    );
}
