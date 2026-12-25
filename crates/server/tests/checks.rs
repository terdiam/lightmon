//! Needs TimescaleDB: `DATABASE_URL=postgres://... cargo test -- --ignored`

mod common;

use common::{PASSWORD, database, run_id, serve_with};
use lightmon_protocol::{
    Ack, ENROLL_PATH, EnrollRequest, INGEST_PATH, IngestRequest, Keypair, Sample,
    check::{Kind, Target},
    seal_request,
    state::{Check, State, Status},
};
use serde_json::{Value, json};

#[tokio::test]
#[ignore = "needs DATABASE_URL"]
async fn checks_reach_their_hosts_and_only_admins_choose_them() {
    let db = database().await;
    let run = run_id();
    let named = |what: &str| format!("{what}-{run}");
    lightmon_server::upsert_admin(&db, &named("admin"), PASSWORD.into())
        .await
        .unwrap();
    let server = Keypair::generate();
    let address = std::sync::OnceLock::new();
    let browser = serve_with(db.clone(), server.clone(), |b| {
        address.set(b.to_string()).unwrap();
        Default::default()
    })
    .await;
    let base = address.get().unwrap();
    let mut admin = browser();
    assert_eq!(admin.login(&named("admin"), PASSWORD).await, 200);

    // `lightmon-server token <group>` makes the group once.
    let group = named("Local");
    let first = lightmon_server::create_group_token(&db, &group).await;
    let second = lightmon_server::create_group_token(&db, &group).await;
    assert!(lightmon_server::create_group_token(&db, " ").await.is_err());
    let (group,): (i64,) = sqlx::query_as("SELECT id FROM host_groups WHERE name = $1")
        .bind(&group)
        .fetch_one(&db)
        .await
        .unwrap();
    let elsewhere = lightmon_server::create_token(&db, false).await.unwrap();

    let http = reqwest::Client::new();
    let post = async |who: &Keypair, path: &str, body: Value| {
        let (body, key) = seal_request(&server.public(), who, path, &body).unwrap();
        let sent = http.post(format!("{base}{path}")).body(body).send().await;
        let reply = sent.unwrap().error_for_status().unwrap();
        key.open::<Ack>(&reply.bytes().await.unwrap()).unwrap()
    };
    let enroll = async |token: String, hostname: String| {
        let who = Keypair::generate();
        let request = EnrollRequest {
            sent_at_us: run_id() as i64,
            token,
            hostname: hostname.clone(),
            os: "Linux".into(),
            kernel: "6".into(),
        };
        post(&who, ENROLL_PATH, json!(request)).await;
        let (id,): (i64,) = sqlx::query_as("SELECT id FROM hosts WHERE name = $1")
            .bind(hostname)
            .fetch_one(&db)
            .await
            .unwrap();
        (who, id)
    };
    let (inside, inside_id) = enroll(first.unwrap(), named("inside")).await;
    let (second, _) = enroll(second.unwrap(), named("second")).await;
    let (outside, outside_id) = enroll(elsewhere, named("outside")).await;
    let report = async |who: &Keypair, checks: Option<Vec<Check>>| {
        let request = IngestRequest {
            sent_at_us: run_id() as i64,
            samples: vec![],
            logs: vec![],
            state: State {
                checks,
                ..State::default()
            },
        };
        let ack = post(who, INGEST_PATH, json!(request)).await;
        // Other tests may have checks for every host.
        let mut asked = ack.checks.expect("the server says what to check");
        asked.retain(|t| t.name.ends_with(&run.to_string()));
        asked
    };

    let check = |name: &str, kind: &str, address: &str| json!({ "op": "save_check", "name": named(name), "kind": kind, "address": address });
    for (why, bad) in [
        ("not http", check("a", "http", "file:///etc/passwd")),
        ("a password", check("a", "http", "https://u:p@example.com")),
        ("no port", check("a", "tcp", "example.com")),
        ("two words", check("a", "ping", "-f example.com")),
        ("no name", {
            let mut c = check("a", "ping", "example.com");
            c["name"] = json!(" ");
            c
        }),
        ("no such host", {
            let mut c = check("a", "ping", "example.com");
            c["host_id"] = json!(-1);
            c
        }),
        ("host and group", {
            let mut c = check("a", "ping", "example.com");
            c["host_id"] = json!(inside_id);
            c["group_id"] = json!(group);
            c
        }),
    ] {
        assert_eq!(admin.call(bad).await.0, 422, "{why}");
    }
    assert_eq!(admin.call(check("a", "exec", "id")).await.0, 400);

    let mut mine = check("database", "tcp", "127.0.0.1:5432");
    mine["group_id"] = json!(group);
    let (status, saved) = admin.call(mine.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(admin.call(mine.clone()).await.0, 409, "same name");
    let id = saved["id"].as_i64().unwrap();
    let target = Target {
        id,
        name: named("database"),
        kind: Kind::Tcp,
        address: "127.0.0.1:5432".into(),
    };
    let expected = [target];
    assert_eq!(report(&inside, None).await, expected);
    assert_eq!(report(&second, None).await, expected);
    assert_eq!(report(&outside, None).await, []);

    let found = |address: &str| Check {
        id: Some(id),
        name: named("database"),
        kind: Some(Kind::Tcp),
        address: address.into(),
        status: Status::Crit,
        ms: Some(1.5),
        ..Check::default()
    };
    report(&inside, Some(vec![found("127.0.0.1:5432")])).await;
    // A host outside the check cannot put itself in.
    report(&outside, Some(vec![found("127.0.0.1:5432")])).await;

    // Alerts are about checks that exist.
    let engine = lightmon_server::alerts::Engine::new(db.clone(), &server, None);
    let alerts = async || {
        engine.evaluate().await.unwrap();
        let (n,): (i64,) = sqlx::query_as(
            "SELECT count(*) FROM alerts WHERE labels->>'check' = $1 AND status <> 'resolved'",
        )
        .bind(named("database"))
        .fetch_one(&db)
        .await
        .unwrap();
        n
    };
    let failing = IngestRequest {
        sent_at_us: run_id() as i64,
        samples: vec![Sample {
            t_ms: run_id() as i64 / 1_000,
            name: "check_ok".into(),
            labels: [("check".into(), named("database"))].into(),
            value: 0.0,
        }],
        logs: vec![],
        state: State::default(),
    };
    post(&inside, INGEST_PATH, json!(failing)).await;
    assert_eq!(alerts().await, 1);

    let viewer = json!({ "op": "create_user", "username": named("viewer"), "password": PASSWORD, "role": "operator", "groups": [group] });
    assert_eq!(admin.call(viewer).await.0, 200);
    let stranger = json!({ "op": "create_user", "username": named("stranger"), "password": PASSWORD, "role": "viewer", "groups": [] });
    assert_eq!(admin.call(stranger).await.0, 200);
    let mut viewer = browser();
    assert_eq!(viewer.login(&named("viewer"), PASSWORD).await, 200);
    let mut stranger = browser();
    assert_eq!(stranger.login(&named("stranger"), PASSWORD).await, 200);

    // Three answers of which two are good, and traffic of two hosts, a few minutes ago.
    let sample = |minutes: i64, name: &str, label: (&str, String), value: f64| Sample {
        t_ms: run_id() as i64 / 1_000 - minutes * 60_000,
        name: name.into(),
        labels: [(label.0.into(), label.1)].into(),
        value,
    };
    let nic = |name: &str| ("iface", name.to_string());
    let past = |samples: Vec<Sample>| {
        json!(IngestRequest {
            sent_at_us: run_id() as i64,
            samples,
            logs: vec![],
            state: State::default(),
        })
    };
    let of = || ("check", named("past"));
    let mut samples: Vec<Sample> = [1.0, 1.0, 0.0]
        .map(|ok| sample(5, "check_ok", of(), ok))
        .into();
    for (i, s) in samples.iter_mut().enumerate() {
        s.t_ms += i as i64;
    }
    samples.push(sample(5, "check_ms", of(), 20.0));
    samples.push(sample(3, "net_rx_bytes_per_second", nic("eth0"), 100.0));
    samples.push(sample(3, "net_rx_bytes_per_second", nic("lo"), 5_000.0));
    samples.push(sample(3, "cpu_percent", nic(""), 10.0));
    post(&inside, INGEST_PATH, past(samples)).await;
    let samples = vec![
        sample(3, "net_rx_bytes_per_second", nic("eth0"), 50.0),
        sample(3, "cpu_percent", nic(""), 30.0),
    ];
    post(&second, INGEST_PATH, past(samples)).await;

    let history = |range: &str, host: Option<i64>| json!({ "op": "check_history", "range": range, "host_id": host });
    for range in ["1h", "24h"] {
        let (status, seen) = viewer.call(history(range, None)).await;
        assert_eq!(status, 200);
        let all = seen["series"].as_array().unwrap();
        let line = all.iter().find(|s| s["check"] == named("past")).unwrap();
        let points = line["points"].as_array().unwrap();
        let total = |i: usize| points.iter().filter_map(|p| p[i].as_f64()).sum::<f64>();
        assert_eq!((total(1), total(2), total(3)), (2.0, 3.0, 20.0), "{range}");
        assert_eq!(
            points[0][0].as_i64().unwrap() % seen["step"].as_i64().unwrap(),
            0
        );
    }
    for range in ["7d", "30d", "1y"] {
        assert_eq!(viewer.call(history(range, Some(inside_id))).await.0, 200);
    }
    let (_, seen) = stranger.call(history("1h", None)).await;
    assert_eq!(seen["series"], json!([]));
    assert_eq!(viewer.call(history("1h", Some(outside_id))).await.0, 404);
    assert_eq!(viewer.call(history("2h", None)).await.0, 400);

    let overview = |host: Option<i64>| json!({ "op": "overview", "host_id": host });
    let value = |seen: &Value, name: &str| seen[name][0][1].as_f64();
    let (_, seen) = viewer.call(overview(None)).await;
    assert_eq!(
        value(&seen, "net_rx_bytes_per_second"),
        Some(150.0),
        "sum without lo"
    );
    assert_eq!(value(&seen, "cpu_percent"), Some(20.0), "average");
    let (_, seen) = viewer.call(overview(Some(inside_id))).await;
    assert_eq!(value(&seen, "cpu_percent"), Some(10.0));
    assert_eq!(stranger.call(overview(None)).await.1, json!({}));
    assert_eq!(viewer.call(overview(Some(outside_id))).await.0, 404);

    let list = json!({ "op": "checks" });
    let (_, seen) = viewer.call(list.clone()).await;
    let seen: Vec<&Value> = seen.as_array().unwrap().iter().collect();
    let database = seen.iter().find(|c| c["id"] == id).unwrap();
    let results = database["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0]["host"], named("inside"));
    assert_eq!(
        (&results[0]["status"], &results[0]["ms"]),
        (&json!("crit"), &json!(1.5))
    );
    assert_eq!(results[1]["status"], Value::Null, "no answer yet");
    let (_, seen) = stranger.call(list.clone()).await;
    assert!(!seen.to_string().contains(&named("database")));
    assert_eq!(viewer.call(mine.clone()).await.0, 403);
    let delete = json!({ "op": "delete_check", "id": id });
    assert_eq!(viewer.call(delete.clone()).await.0, 403);

    let many = "INSERT INTO checks (name, kind, address)
                SELECT 'many-' || n || $1, 'ping', '127.0.0.1' FROM generate_series(1, 100) n";
    sqlx::query(many)
        .bind(run.to_string())
        .execute(&db)
        .await
        .unwrap();
    let one_more = admin.call(check("more", "ping", "127.0.0.1")).await.0;
    sqlx::query("DELETE FROM checks WHERE name LIKE 'many-%'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(one_more, 422, "more than 100");

    // Moved to another host and address: the old answer is not shown for the new one.
    mine["id"] = json!(id);
    mine["group_id"] = Value::Null;
    mine["host_id"] = json!(outside_id);
    mine["address"] = json!("127.0.0.1:5433");
    assert_eq!(admin.call(mine.clone()).await.0, 200);
    assert_eq!(report(&inside, None).await, []);
    assert_eq!(report(&outside, None).await.len(), 1);
    let (_, all) = admin.call(list).await;
    let moved = all.as_array().unwrap().iter().find(|c| c["id"] == id);
    assert_eq!(moved.unwrap()["results"][0]["status"], Value::Null);

    assert_eq!(admin.call(delete.clone()).await.0, 200);
    assert_eq!(alerts().await, 0, "gone with its check");
    assert_eq!(admin.call(delete).await.0, 404);
    assert_eq!(admin.call(mine).await.0, 404);
    assert_eq!(report(&outside, None).await, []);
}
