//! Needs TimescaleDB: `DATABASE_URL=postgres://... cargo test -- --ignored`

mod common;

use common::{PASSWORD, database, run_id, serve};
use lightmon_server::anomalies::detect;
use serde_json::{Value, json};
use sqlx::PgPool;

struct Host {
    db: PgPool,
    id: i64,
}

impl Host {
    async fn new(db: &PgPool, name: &str, group: Option<i64>) -> Self {
        let (id,): (i64,) = sqlx::query_as(
            "INSERT INTO hosts (public_key, name, os, kernel, group_id, last_seen)
             VALUES ($1, $2, '', '', $3, now()) RETURNING id",
        )
        .bind(name.as_bytes())
        .bind(name)
        .bind(group)
        .fetch_one(db)
        .await
        .unwrap();
        Self { db: db.clone(), id }
    }

    /// A value every `step`, from `start` to `end` ago; `value` is SQL that may use
    /// `at`, and `wobble`, which goes from -1 to 1.
    async fn series(&self, metric: &str, start: &str, end: &str, step: &str, value: &str) {
        let sql = format!(
            "WITH s AS (
                INSERT INTO series (host_id, name, labels) VALUES ($1, $2, '{{\"mount\": \"/\"}}')
                ON CONFLICT (host_id, name, labels) DO UPDATE SET name = excluded.name RETURNING id
             )
             INSERT INTO samples (time, series_id, value)
             SELECT at, s.id, {value} FROM s,
                 generate_series(now() - interval '{start}', now() - interval '{end}', interval '{step}') at,
                 LATERAL (SELECT sin(extract(epoch FROM at)) AS wobble) w
             ON CONFLICT DO NOTHING"
        );
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(self.id)
            .bind(metric)
            .execute(&self.db)
            .await
            .unwrap();
    }

    /// Ten minutes that replace what was there.
    async fn now(&self, metric: &str, value: f64) {
        sqlx::query(
            "DELETE FROM samples WHERE time > now() - interval '11 minutes'
               AND series_id IN (SELECT id FROM series WHERE host_id = $1 AND name = $2)",
        )
        .bind(self.id)
        .bind(metric)
        .execute(&self.db)
        .await
        .unwrap();
        self.series(metric, "10 minutes", "0", "10 seconds", &value.to_string())
            .await;
    }

    async fn ports(&self, ports: &[u16]) {
        let list: Vec<Value> = ports
            .iter()
            .map(|p| json!({ "protocol": "tcp", "address": "0.0.0.0", "port": p, "process": "nc", "user": "bob", "public": true }))
            .collect();
        sqlx::query(
            "INSERT INTO host_state (host_id, kind, data) VALUES ($1, 'ports', $2)
             ON CONFLICT (host_id, kind) DO UPDATE SET data = excluded.data",
        )
        .bind(self.id)
        .bind(Value::from(list))
        .execute(&self.db)
        .await
        .unwrap();
    }

    /// Titles of the open anomalies with their severity.
    async fn open(&self) -> Vec<(String, String)> {
        sqlx::query_as(
            "SELECT title, severity FROM anomalies WHERE host_id = $1 AND ended_at IS NULL ORDER BY title",
        )
        .bind(self.id)
        .fetch_all(&self.db)
        .await
        .unwrap()
    }

    async fn alerts(&self, status: &str) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM alerts WHERE host_id = $1 AND source = 'anomaly' AND status = $2",
        )
        .bind(self.id)
        .bind(status)
        .fetch_one(&self.db)
        .await
        .unwrap()
    }
}

async fn refresh(db: &PgPool, view: &str, start: &str, end: &str) {
    let sql = format!(
        "CALL refresh_continuous_aggregate('{view}', now() - interval '{start}', now() - interval '{end}')"
    );
    // The database's own refresh job may be at the same window: 55P03.
    for _ in 0..50 {
        match sqlx::query(sqlx::AssertSqlSafe(sql.clone()))
            .execute(db)
            .await
        {
            Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("55P03") => {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
            done => {
                done.unwrap();
                return;
            }
        }
    }
    panic!("{view} is always being refreshed");
}

fn one(title: &str, severity: &str) -> Vec<(String, String)> {
    vec![(title.into(), severity.into())]
}

#[tokio::test]
#[ignore = "needs a database"]
async fn finds_what_is_unusual() {
    let db = database().await;
    let run = run_id();
    sqlx::query("UPDATE anomaly_settings SET sensitivity = 'normal', alerts = true, severity = 'crit', wait_minutes = 0")
        .execute(&db)
        .await
        .unwrap();
    let (group,): (i64,) =
        sqlx::query_as("INSERT INTO host_groups (name) VALUES ($1) RETURNING id")
            .bind(format!("anomalies-{run}"))
            .fetch_one(&db)
            .await
            .unwrap();
    let name = |what: &str| format!("{what}-{run}");

    // Calm at this hour of the week, though busy yesterday; and one that is always busy now.
    let calm = Host::new(&db, &name("calm"), Some(group)).await;
    let busy = Host::new(&db, &name("busy"), None).await;
    for week in 1..=3 {
        let (start, end) = (
            format!("{} hours", week * 168 + 2),
            format!("{} hours", week * 168 - 2),
        );
        calm.series("cpu_percent", &start, &end, "1 minute", "20 + wobble")
            .await;
        busy.series("cpu_percent", &start, &end, "1 minute", "80 + wobble")
            .await;
        for view in ["samples_1m", "samples_1h"] {
            let (start, end) = (
                format!("{} hours", week * 168 + 4),
                format!("{} hours", week * 168 - 4),
            );
            refresh(&db, view, &start, &end).await;
        }
    }
    calm.series("cpu_percent", "26 hours", "20 minutes", "1 minute", "80")
        .await;
    // Only a day of history, and only two hours.
    let young = Host::new(&db, &name("young"), None).await;
    young
        .series(
            "nginx_requests_per_second",
            "26 hours",
            "20 minutes",
            "1 minute",
            "50 + 3 * wobble",
        )
        .await;
    let new = Host::new(&db, &name("new"), None).await;
    new.series("cpu_percent", "2 hours", "20 minutes", "1 minute", "5")
        .await;
    // 1 GB an hour towards 100 GB.
    let disk = Host::new(&db, &name("disk"), None).await;
    disk.series("disk_total_bytes", "50 hours", "0", "2 minutes", "100e9")
        .await;
    disk.series(
        "disk_used_bytes",
        "50 hours",
        "0",
        "2 minutes",
        "80e9 - extract(epoch FROM now() - at) / 3600 * 1e9",
    )
    .await;

    // On a real server the policies of migration 0001 have done this long ago.
    refresh(&db, "samples_1m", "51 hours", "5 minutes").await;
    refresh(&db, "samples_1h", "50 hours", "1 hour").await;

    calm.now("cpu_percent", 80.0).await;
    busy.now("cpu_percent", 80.0).await;
    young.now("nginx_requests_per_second", 0.0).await;
    new.now("cpu_percent", 95.0).await;
    calm.ports(&[22, 80]).await;
    detect(&db).await.unwrap();

    assert_eq!(
        calm.open().await,
        one("CPU usage higher than usual", "crit")
    );
    assert_eq!(busy.open().await, []);
    assert_eq!(
        young.open().await,
        one("nginx requests lower than usual", "crit")
    );
    assert_eq!(new.open().await, [], "too little history to judge");
    assert_eq!(disk.open().await, one("Disk full within a day", "crit"));
    assert_eq!(calm.alerts("firing").await, 1);
    let (detail, expected): (String, f64) =
        sqlx::query_as("SELECT detail, expected FROM anomalies WHERE host_id = $1")
            .bind(calm.id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!((19.0..21.0).contains(&expected), "{expected}");
    assert!(detail.starts_with("Now 80.0 %, usually 20."), "{detail}");

    // Back to normal: over, and so is its alert. Near the limit it does not flicker.
    calm.now("cpu_percent", 41.0).await;
    detect(&db).await.unwrap();
    assert_eq!(calm.open().await.len(), 1);
    calm.now("cpu_percent", 21.0).await;
    detect(&db).await.unwrap();
    assert_eq!(calm.open().await, []);
    assert_eq!(
        (calm.alerts("firing").await, calm.alerts("resolved").await),
        (0, 1)
    );
    calm.now("cpu_percent", 41.0).await;
    detect(&db).await.unwrap();
    assert_eq!(calm.open().await, []);

    // Ports of the first hour are known, later ones are news.
    calm.ports(&[22, 80, 443]).await;
    detect(&db).await.unwrap();
    assert_eq!(calm.open().await, []);
    sqlx::query(
        "UPDATE known_ports SET first_seen = now() - interval '2 hours' WHERE host_id = $1",
    )
    .bind(calm.id)
    .execute(&db)
    .await
    .unwrap();
    calm.ports(&[22, 80, 443, 4444]).await;
    detect(&db).await.unwrap();
    assert_eq!(calm.open().await, one("New open port 4444/tcp", "crit"));
    calm.ports(&[22, 80, 443]).await;
    detect(&db).await.unwrap();
    assert_eq!(calm.open().await, []);
    calm.ports(&[22, 80, 443, 4444]).await;
    detect(&db).await.unwrap();
    assert_eq!(calm.open().await.len(), 1, "still not accepted");

    // Who may see and dismiss it.
    let browser = serve(db.clone(), |_| Default::default()).await;
    lightmon_server::upsert_admin(&db, &name("admin"), PASSWORD.into())
        .await
        .unwrap();
    let mut admin = browser();
    assert_eq!(admin.login(&name("admin"), PASSWORD).await, 200);
    let mut people = Vec::new();
    for role in ["viewer", "operator"] {
        let user = json!({ "op": "create_user", "username": name(role), "password": PASSWORD, "role": role, "groups": [group] });
        assert_eq!(admin.call(user).await.0, 200);
        let mut person = browser();
        assert_eq!(person.login(&name(role), PASSWORD).await, 200);
        people.push(person);
    }
    let [viewer, operator] = &mut people[..] else {
        unreachable!()
    };
    let (_, seen) = viewer.call(json!({ "op": "anomalies" })).await;
    let seen = seen["list"].as_array().unwrap().clone();
    assert!(!seen.is_empty() && seen.iter().all(|a| a["host_id"] == calm.id));
    let id = seen.iter().find(|a| a["ended"].is_null()).unwrap()["id"].clone();
    let dismiss = json!({ "op": "dismiss_anomaly", "id": id });
    assert_eq!(viewer.call(dismiss.clone()).await.0, 403);
    let other: i64 = sqlx::query_scalar("SELECT id FROM anomalies WHERE host_id = $1")
        .bind(disk.id)
        .fetch_one(&db)
        .await
        .unwrap();
    let not_theirs = json!({ "op": "dismiss_anomaly", "id": other });
    assert_eq!(operator.call(not_theirs).await.0, 404);
    assert_eq!(operator.call(dismiss).await.0, 200);
    detect(&db).await.unwrap();
    assert_eq!(calm.open().await, []);
    assert_eq!(calm.alerts("firing").await, 0);

    // A dismissed value is normal now; one much further out is not.
    calm.now("cpu_percent", 60.0).await;
    detect(&db).await.unwrap();
    let (_, seen) = operator.call(json!({ "op": "anomalies" })).await;
    let id = seen["list"][0]["id"].clone();
    assert_eq!(
        operator
            .call(json!({ "op": "dismiss_anomaly", "id": id }))
            .await
            .0,
        200
    );
    detect(&db).await.unwrap();
    assert_eq!(calm.open().await, []);
    calm.now("cpu_percent", 95.0).await;
    detect(&db).await.unwrap();
    assert_eq!(calm.open().await.len(), 1);

    let settings = json!({ "op": "set_anomaly_settings", "sensitivity": "normal", "alerts": false, "severity": "crit",
        "kinds": ["metric"], "channels": null, "wait_minutes": 5, "recover": true });
    assert_eq!(operator.call(settings.clone()).await.0, 403);
    assert_eq!(admin.call(settings.clone()).await.0, 200);
    let mut wrong = settings;
    wrong["kinds"] = json!(["everything"]);
    assert_eq!(admin.call(wrong).await.0, 422);
    detect(&db).await.unwrap();
    assert_eq!(calm.alerts("firing").await, 0, "alerts are off");

    let hosts = [calm.id, busy.id, young.id, new.id, disk.id];
    sqlx::query(
        "DELETE FROM samples WHERE series_id IN (SELECT id FROM series WHERE host_id = ANY($1))",
    )
    .bind(hosts)
    .execute(&db)
    .await
    .unwrap();
    sqlx::query("DELETE FROM hosts WHERE id = ANY($1)")
        .bind(hosts)
        .execute(&db)
        .await
        .unwrap();
}
