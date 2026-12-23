//! Needs TimescaleDB: `DATABASE_URL=postgres://... cargo test -- --ignored`

mod common;

use std::{
    sync::{Arc, Mutex},
    time::SystemTime,
};

use axum::{Router, extract::State, http::HeaderMap, http::StatusCode, routing::post};
use common::{Browser, PASSWORD, database, run_id};
use hmac::{Hmac, KeyInit, Mac};
use lightmon_protocol::Keypair;
use lightmon_server::alerts::Engine;
use serde_json::{Value, json};
use sqlx::PgPool;

type Inbox = Arc<Mutex<Vec<(HeaderMap, String)>>>;

/// Somebody else's webhook. `/broken` always answers 500, `/away` redirects.
async fn receiver() -> (String, Inbox) {
    let inbox = Inbox::default();
    let app = Router::new()
        .route(
            "/{*path}",
            post(
                |State(inbox): State<Inbox>, headers: HeaderMap, body: String| async move {
                    inbox.lock().unwrap().push((headers, body));
                    "ok"
                },
            ),
        )
        .route(
            "/broken",
            post(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
        )
        .route(
            "/away",
            post(|| async { axum::response::Redirect::temporary("/hook") }),
        )
        .with_state(inbox.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, inbox)
}

struct Host {
    db: PgPool,
    id: i64,
}

impl Host {
    async fn new(db: &PgPool, name: &str, group: Option<i64>) -> Self {
        let (id,) = sqlx::query_as(
            "INSERT INTO hosts (public_key, name, os, kernel, last_seen, group_id)
             VALUES (decode(md5($1), 'hex'), $1, '', '', now(), $2) RETURNING id",
        )
        .bind(name)
        .bind(group)
        .fetch_one(db)
        .await
        .unwrap();
        Self { db: db.clone(), id }
    }

    async fn sample(&self, metric: &str, labels: Value, value: f64) {
        sqlx::query(
            "WITH s AS (INSERT INTO series (host_id, name, labels) VALUES ($1, $2, $3)
                 ON CONFLICT (host_id, name, labels) DO UPDATE SET name = excluded.name RETURNING id)
             INSERT INTO samples SELECT clock_timestamp(), id, $4 FROM s",
        )
        .bind(self.id)
        .bind(metric)
        .bind(labels)
        .bind(value)
        .execute(&self.db)
        .await
        .unwrap();
    }

    /// `(status, value)` of the newest alert of a rule on this host.
    async fn alert(&self, rule: i64) -> Option<(String, Option<f64>)> {
        sqlx::query_as(
            "SELECT status, value FROM alerts WHERE rule_id = $1 AND host_id = $2 ORDER BY id DESC LIMIT 1",
        )
        .bind(rule)
        .bind(self.id)
        .fetch_optional(&self.db)
        .await
        .unwrap()
    }

    /// Pretends that time went by for this host's alerts.
    async fn later(&self, seconds: i32) {
        sqlx::query(
            "UPDATE alerts SET started_at = started_at - make_interval(secs => $2),
                 fired_at = fired_at - make_interval(secs => $2),
                 clear_since = clear_since - make_interval(secs => $2),
                 notified_at = notified_at - make_interval(secs => $2)
             WHERE host_id = $1",
        )
        .bind(self.id)
        .bind(seconds)
        .execute(&self.db)
        .await
        .unwrap();
    }
}

fn rule(name: &str, host: i64, channels: &[i64]) -> Value {
    json!({"op": "save_rule", "id": null, "name": name, "enabled": true, "severity": "crit",
        "metric": "test_percent", "labels": {}, "above": true, "threshold": 90, "for_seconds": 60,
        "host_id": host, "group_id": null, "note": "Clean up.", "notify_resolved": true,
        "channels": channels})
}

async fn channel(admin: &mut Browser, name: &str, settings: Value, secret: Value) -> (u16, i64) {
    let (status, saved) = admin
        .call(
            json!({"op": "save_channel", "id": null, "name": name, "enabled": true,
            "settings": settings, "secret": secret}),
        )
        .await;
    (status, saved["id"].as_i64().unwrap_or(0))
}

fn now() -> i64 {
    SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs() as i64
}

/// One test, because the engine works on the whole database at once.
#[tokio::test]
#[ignore = "needs DATABASE_URL"]
async fn from_metric_to_message() {
    let db = database().await;
    let run = run_id();
    let named = |what: &str| format!("{what}-{run}");
    let (hooks, inbox) = receiver().await;
    let received = |needle: &str| -> Vec<(HeaderMap, String)> {
        let inbox = inbox.lock().unwrap();
        inbox
            .iter()
            .filter(|(_, b)| b.contains(needle))
            .cloned()
            .collect()
    };

    let key = Keypair::generate();
    let engine = Engine::new(
        db.clone(),
        &key,
        Some("https://mon.example".parse().unwrap()),
    );
    lightmon_server::upsert_admin(&db, &named("admin"), PASSWORD.into())
        .await
        .unwrap();
    let browser = common::serve_with(db.clone(), key, |_| Default::default()).await;
    let mut admin = browser();
    assert_eq!(admin.login(&named("admin"), PASSWORD).await, 200);

    // Channels: what is stored, what is refused, what comes back.
    let hook = json!({"url": format!("{hooks}/hook"), "token": "signing-key"});
    let (status, webhook) =
        channel(&mut admin, &named("hook"), json!({"kind": "webhook"}), hook).await;
    assert_eq!(status, 200);
    let bad = json!({"url": "file:///etc/passwd"});
    let (status, _) = channel(&mut admin, &named("bad"), json!({"kind": "slack"}), bad).await;
    assert_eq!(status, 422);
    let (_, channels) = admin.call(json!({"op": "channels"})).await;
    assert!(
        !channels.to_string().contains("signing-key"),
        "never sent back"
    );
    let (stored,): (Vec<u8>,) = sqlx::query_as("SELECT secret FROM channels WHERE id = $1")
        .bind(webhook)
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(
        !String::from_utf8_lossy(&stored).contains("signing-key"),
        "encrypted"
    );

    // Changing where a stored secret goes needs the secret.
    let telegram = |api: &str| json!({"kind": "telegram", "chat_id": "-100", "api_url": api});
    let token = json!({"token": "42:secret-token"});
    let (status, bot) = channel(&mut admin, &named("bot"), telegram(&hooks), token).await;
    assert_eq!(status, 200);
    let mut edit = json!({"op": "save_channel", "id": bot, "name": named("bot2"), "enabled": true,
        "settings": telegram(&hooks), "secret": null});
    assert_eq!(admin.call(edit.clone()).await.0, 200, "same destination");
    edit["settings"] = telegram("https://evil.example");
    assert_eq!(admin.call(edit).await.0, 422, "another destination");

    // Tests go out at once and report the problem without the address or token.
    let test = |id: i64| json!({"op": "test_channel", "id": id});
    assert_eq!(admin.call(test(bot)).await.1["error"], Value::Null);
    assert_eq!(received("Test message").len(), 1);
    for (path, problem) in [("broken", "500"), ("away", "307")] {
        let secret = json!({"url": format!("{hooks}/{path}?key=hidden")});
        let (_, id) = channel(&mut admin, &named(path), json!({"kind": "slack"}), secret).await;
        let error = admin.call(test(id)).await.1["error"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(
            error.contains(problem) && !error.contains("hidden"),
            "{error}"
        );
        let (status, _) = admin.call(json!({"op": "delete_channel", "id": id})).await;
        assert_eq!(status, 200);
    }

    // Rules are checked too.
    let (_, group) = {
        let made = admin
            .call(json!({"op": "create_group", "name": named("group")}))
            .await;
        let (id,): (i64,) = sqlx::query_as("SELECT id FROM host_groups WHERE name = $1")
            .bind(named("group"))
            .fetch_one(&db)
            .await
            .unwrap();
        (made, id)
    };
    let host = Host::new(&db, &named("db"), Some(group)).await;
    for (field, value) in [
        ("metric", json!("x; DROP TABLE alerts")),
        ("severity", json!("fatal")),
        ("for_seconds", json!(-1)),
        ("group_id", json!(group)),
        ("name", json!(" ")),
    ] {
        let mut bad = rule(&named("rule"), host.id, &[]);
        bad[field] = value;
        assert_eq!(admin.call(bad).await.0, 422, "{field}");
    }
    let disk = admin
        .call(rule(&named("disk"), host.id, &[webhook]))
        .await
        .1;
    let disk = disk["id"].as_i64().unwrap();

    // Below the limit nothing happens; above it the alert waits, then fires.
    let mount = json!({"mount": "/data"});
    host.sample("test_percent", mount.clone(), 50.0).await;
    engine.evaluate().await.unwrap();
    assert_eq!(host.alert(disk).await, None);
    host.sample("test_percent", mount.clone(), 95.0).await;
    engine.evaluate().await.unwrap();
    assert_eq!(host.alert(disk).await, Some(("pending".into(), Some(95.0))));
    host.later(60).await;
    engine.evaluate().await.unwrap();
    engine.evaluate().await.unwrap();
    assert_eq!(host.alert(disk).await.unwrap().0, "firing");
    engine.deliver().await.unwrap();
    engine.deliver().await.unwrap();
    let sent = received(&named("db"));
    assert_eq!(sent.len(), 1, "one message, however often it is checked");
    let (headers, body) = &sent[0];
    let message: Value = serde_json::from_str(body).unwrap();
    assert_eq!(
        message["title"],
        format!("CRITICAL: {}: {} (/data)", named("db"), named("disk"))
    );
    assert!(message["text"].as_str().unwrap().contains("Now: 95.0%"));
    assert!(
        message["text"]
            .as_str()
            .unwrap()
            .contains("https://mon.example/alerts")
    );
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(b"signing-key").unwrap();
    let time = headers["x-lightmon-timestamp"].to_str().unwrap();
    mac.update(format!("{time}.{body}").as_bytes());
    let signature = format!("sha256={}", hex::encode(mac.finalize().into_bytes()));
    assert_eq!(headers["x-lightmon-signature"], signature);

    // Who may see and handle it.
    let mut people = vec![];
    for (name, role, groups) in [
        ("operator", "operator", vec![group]),
        ("viewer", "viewer", vec![group]),
        ("stranger", "operator", vec![]),
    ] {
        let create = json!({"op": "create_user", "username": named(name), "password": PASSWORD,
            "role": role, "groups": groups});
        assert_eq!(admin.call(create).await.0, 200);
        let mut person = browser();
        assert_eq!(person.login(&named(name), PASSWORD).await, 200);
        people.push(person);
    }
    let mine = |alerts: &Value| {
        let all = alerts.as_array().unwrap();
        all.iter().find(|a| a["host_id"] == host.id).cloned()
    };
    let [operator, viewer, stranger] = people.as_mut_slice() else {
        unreachable!()
    };
    let alert = mine(&viewer.call(json!({"op": "alerts"})).await.1).unwrap();
    assert_eq!(alert["labels"], mount);
    assert_eq!(mine(&stranger.call(json!({"op": "alerts"})).await.1), None);
    let ack = json!({"op": "ack_alert", "id": alert["id"]});
    let silence = |host: Value| {
        json!({"op": "create_silence", "host_id": host, "group_id": null, "rule_id": null,
            "starts": now() - 5, "ends": now() + 3600, "repeat": "none", "reason": "work"})
    };
    assert_eq!(viewer.call(ack.clone()).await.0, 403);
    assert_eq!(viewer.call(silence(json!(host.id))).await.0, 403);
    assert_eq!(stranger.call(ack.clone()).await.0, 404);
    assert_eq!(stranger.call(silence(json!(host.id))).await.0, 404);
    assert_eq!(
        operator.call(silence(Value::Null)).await.0,
        403,
        "every host"
    );
    for op in [
        json!({"op": "rules"}),
        json!({"op": "channels"}),
        json!({"op": "notifications"}),
        json!({"op": "alert_settings"}),
        json!({"op": "delete_rule", "id": disk}),
        test(webhook),
        rule("x", host.id, &[]),
    ] {
        assert_eq!(operator.call(op.clone()).await.0, 403, "operator: {op}");
    }

    // Repeats until somebody acknowledges.
    let settings = |repeat: i32, quiet: bool, zone: &str| {
        json!({"op": "set_alert_settings", "repeat_minutes": repeat, "group_by_host": true,
            "escalate_channel": bot, "quiet": quiet, "quiet_from": "00:00", "quiet_to": "23:59",
            "quiet_zone": zone, "critical_always": false})
    };
    assert_eq!(admin.call(settings(30, false, "Mars/Base")).await.0, 422);
    assert_eq!(admin.call(settings(30, false, "Asia/Jakarta")).await.0, 200);
    host.later(31 * 60).await;
    engine.evaluate().await.unwrap();
    engine.deliver().await.unwrap();
    assert_eq!(received(&named("db")).len(), 2, "repeated");
    host.later(30 * 60).await;
    engine.evaluate().await.unwrap();
    engine.deliver().await.unwrap();
    let escalated = received("not acknowledged");
    assert!(escalated.iter().any(|(_, b)| b.contains(&named("db"))));
    assert_eq!(operator.call(ack.clone()).await.0, 200);
    assert_eq!(operator.call(ack).await.0, 404, "only once");
    let before = received(&named("db")).len();
    host.later(120 * 60).await;
    engine.evaluate().await.unwrap();
    engine.deliver().await.unwrap();
    assert_eq!(received(&named("db")).len(), before, "acknowledged");

    // A silent host keeps its alerts; a good value for a minute ends them.
    let seen = |ago: &'static str| {
        sqlx::query("UPDATE hosts SET last_seen = now() - $2::text::interval WHERE id = $1")
            .bind(host.id)
            .bind(ago)
            .execute(&db)
    };
    host.sample("test_percent", mount.clone(), 40.0).await;
    seen("5 minutes").await.unwrap();
    engine.evaluate().await.unwrap();
    host.later(61).await;
    engine.evaluate().await.unwrap();
    assert_eq!(
        host.alert(disk).await.unwrap().0,
        "firing",
        "unknown is not good"
    );
    seen("1 second").await.unwrap();
    engine.evaluate().await.unwrap();
    assert_eq!(host.alert(disk).await.unwrap().0, "firing", "not yet calm");
    host.later(61).await;
    engine.evaluate().await.unwrap();
    assert_eq!(host.alert(disk).await.unwrap().0, "resolved");
    engine.deliver().await.unwrap();
    assert_eq!(received(&format!("Resolved: {}", named("db"))).len(), 1);

    // Silenced: shown, not sent. Sent when the silence is lifted.
    assert_eq!(operator.call(silence(json!(host.id))).await.0, 200);
    host.sample("test_percent", mount.clone(), 97.0).await;
    engine.evaluate().await.unwrap();
    host.later(60).await;
    engine.evaluate().await.unwrap();
    engine.deliver().await.unwrap();
    let alert = mine(&admin.call(json!({"op": "alerts"})).await.1).unwrap();
    assert_eq!(
        (&alert["status"], &alert["silenced"]),
        (&json!("firing"), &json!(true))
    );
    let before = received(&named("db")).len();
    let (_, silences) = operator.call(json!({"op": "silences"})).await;
    let id = &silences.as_array().unwrap()[0]["id"];
    assert_eq!(
        stranger
            .call(json!({"op": "delete_silence", "id": id}))
            .await
            .0,
        404
    );
    assert_eq!(
        operator
            .call(json!({"op": "delete_silence", "id": id}))
            .await
            .0,
        200
    );

    // Quiet hours hold messages back.
    assert_eq!(admin.call(settings(0, true, "UTC")).await.0, 200);
    engine.evaluate().await.unwrap();
    engine.deliver().await.unwrap();
    assert_eq!(received(&named("db")).len(), before, "held");
    assert_eq!(admin.call(settings(0, false, "UTC")).await.0, 200);
    engine.deliver().await.unwrap();
    assert_eq!(received(&named("db")).len(), before + 1, "sent afterwards");

    // Failures are retried later and end up as failed.
    let secret = json!({"url": format!("{hooks}/broken")});
    let (_, broken) = channel(
        &mut admin,
        &named("broken2"),
        json!({"kind": "discord"}),
        secret,
    )
    .await;
    let offline = json!({"op": "save_rule", "id": null, "name": named("offline"), "enabled": true,
        "severity": "warn", "metric": "offline", "labels": {}, "above": true, "threshold": 0,
        "for_seconds": 0, "host_id": host.id, "group_id": null, "note": "", "notify_resolved": false,
        "channels": [broken]});
    let offline = admin.call(offline).await.1["id"].as_i64().unwrap();
    seen("3 minutes").await.unwrap();
    engine.evaluate().await.unwrap();
    assert_eq!(
        host.alert(offline).await.unwrap().0,
        "firing",
        "the host is silent"
    );
    engine.deliver().await.unwrap();
    let state = || {
        sqlx::query_as::<_, (String, i32, bool, String)>(
            "SELECT status, attempts, next_try_at > now(), error FROM notifications WHERE channel_id = $1",
        )
        .bind(broken)
        .fetch_one(&db)
    };
    let (status, attempts, waiting, error) = state().await.unwrap();
    assert_eq!((status.as_str(), attempts, waiting), ("queued", 1, true));
    assert!(error.contains("500"), "{error}");
    sqlx::query("UPDATE notifications SET attempts = 7, next_try_at = now() WHERE channel_id = $1")
        .bind(broken)
        .execute(&db)
        .await
        .unwrap();
    engine.deliver().await.unwrap();
    assert_eq!(state().await.unwrap().0, "failed");

    // A deleted rule closes its alerts.
    assert_eq!(
        admin
            .call(json!({"op": "delete_rule", "id": offline}))
            .await
            .0,
        200
    );
    engine.evaluate().await.unwrap();
    host.later(61).await;
    engine.evaluate().await.unwrap();
    let (open,): (i64,) =
        sqlx::query_as("SELECT count(*) FROM alerts WHERE title = $1 AND status <> 'resolved'")
            .bind(named("offline"))
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(open, 0);

    // Leave nothing behind that would send messages in the next run.
    sqlx::query("DELETE FROM channels WHERE name LIKE '%' || $1")
        .bind(run.to_string())
        .execute(&db)
        .await
        .unwrap();
}

/// The planned windows, as the database sees them.
#[tokio::test]
#[ignore = "needs DATABASE_URL"]
async fn maintenance_windows() {
    let db = database().await;
    for (start, end, repeat, active) in [
        ("-1 hour", "1 hour", "none", true),
        ("1 hour", "2 hours", "none", false),
        ("-3 days -30 minutes", "-3 days 30 minutes", "daily", true),
        ("-3 days -3 hours", "-3 days -2 hours", "daily", false),
        (
            "-14 days -30 minutes",
            "-14 days 30 minutes",
            "weekly",
            true,
        ),
        (
            "-13 days -30 minutes",
            "-13 days 30 minutes",
            "weekly",
            false,
        ),
    ] {
        let (got,): (bool,) = sqlx::query_as(
            "SELECT silence_active(s) FROM (SELECT (0, NULL, NULL, NULL, now() + $1::text::interval,
                 now() + $2::text::interval, $3, '', '')::silences AS s) t",
        )
        .bind(start)
        .bind(end)
        .bind(repeat)
        .fetch_one(&db)
        .await
        .unwrap();
        assert_eq!(got, active, "{start} {repeat}");
    }
}
