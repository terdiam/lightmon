//! Needs TimescaleDB: `DATABASE_URL=postgres://... cargo test -- --ignored`

mod common;

use common::{PASSWORD, database, run_id, serve};
use serde_json::{Value, json};

#[tokio::test]
#[ignore = "needs a database"]
async fn search() {
    let db = database().await;
    let id = run_id();
    let named = |name: &str| format!("{name}-{id}");
    // Two hosts, one group; the viewer is in the group of the first.
    let mut hosts = Vec::new();
    let (group,): (i64,) =
        sqlx::query_as("INSERT INTO host_groups (name) VALUES ($1) RETURNING id")
            .bind(named("logs"))
            .fetch_one(&db)
            .await
            .unwrap();
    for (name, group) in [("one", Some(group)), ("two", None)] {
        let (host,): (i64,) = sqlx::query_as(
            "INSERT INTO hosts (public_key, name, os, kernel, group_id) VALUES ($1, $2, '', '', $3) RETURNING id",
        )
        .bind(named(name).into_bytes())
        .bind(named(name))
        .bind(group)
        .fetch_one(&db)
        .await
        .unwrap();
        hosts.push(host);
    }
    // 250 lines of the same moment, then special ones.
    sqlx::query(
        "INSERT INTO logs (time, host_id, level, source, message)
         SELECT now() - interval '5 minutes', $1, 6, 'app', 'line ' || n FROM generate_series(1, 250) n
         UNION ALL SELECT now() - interval '3 minutes', $1, 4, 'nginx', 'disk 100% FULL_now'
         UNION ALL SELECT now() - interval '2 minutes', $1, 3, 'app', 'cannot open C:\\x'
         UNION ALL SELECT now() - interval '1 minute', $2, 3, 'app', 'secret of two'
         UNION ALL SELECT now() - interval '3 days', $1, 3, 'app', 'old'",
    )
    .bind(hosts[0])
    .bind(hosts[1])
    .execute(&db)
    .await
    .unwrap();

    let browser = serve(db.clone(), |_| Default::default()).await;
    lightmon_server::upsert_admin(&db, &named("admin"), PASSWORD.into())
        .await
        .unwrap();
    let mut admin = browser();
    assert_eq!(admin.login(&named("admin"), PASSWORD).await, 200);
    let user = json!({ "op": "create_user", "username": named("viewer"), "password": PASSWORD, "role": "viewer", "groups": [group] });
    let (status, _) = admin.call(user).await;
    assert_eq!(status, 200);
    let mut viewer = browser();
    assert_eq!(viewer.login(&named("viewer"), PASSWORD).await, 200);

    let search = |changes: Value| {
        let mut op = json!({ "op": "logs", "host_id": hosts[0], "source": null, "level": 7,
            "text": "", "range": "1h", "before": null });
        op.as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        op
    };
    let messages = |answer: &Value| -> Vec<String> {
        let lines = answer["lines"].as_array().unwrap().iter();
        lines
            .map(|l| l["message"].as_str().unwrap().to_string())
            .collect()
    };

    // Newest first, in pages, without losing or repeating lines of the same moment.
    let (_, first) = viewer.call(search(json!({}))).await;
    assert_eq!(
        messages(&first)[..2],
        ["cannot open C:\\x", "disk 100% FULL_now"]
    );
    let (_, second) = viewer
        .call(search(json!({ "before": first["next"] })))
        .await;
    assert_eq!(second["next"], Value::Null);
    let mut all = [messages(&first), messages(&second)].concat();
    assert_eq!(all.len(), 252);
    all.sort();
    all.dedup();
    assert_eq!(all.len(), 252);
    let counts = first["counts"].as_array().unwrap();
    let sum = |at: usize| counts.iter().map(|c| c[at].as_i64().unwrap()).sum::<i64>();
    assert_eq!((sum(1), sum(2), sum(3)), (1, 1, 250));

    // Filters. A percent sign and an underscore are only themselves.
    for (changes, found) in [
        (json!({ "text": "full_NOW" }), 1),
        (json!({ "text": "100%" }), 1),
        (json!({ "text": "l%e" }), 0),
        (json!({ "text": "C:\\x" }), 1),
        (json!({ "text": "line 25" }), 2),
        (json!({ "level": 3 }), 1),
        (json!({ "level": 4 }), 2),
        (json!({ "source": "nginx" }), 1),
        (json!({ "level": 3, "range": "7d" }), 2),
    ] {
        let (status, answer) = viewer.call(search(changes.clone())).await;
        assert_eq!((status, messages(&answer).len()), (200, found), "{changes}");
    }

    // Only hosts of the user's groups, asked for or not.
    assert_eq!(
        viewer.call(search(json!({ "host_id": hosts[1] }))).await.0,
        404
    );
    let secret = json!({ "host_id": null, "text": "secret of two" });
    let (_, seen) = viewer.call(search(secret.clone())).await;
    assert!(messages(&seen).is_empty());
    let (_, seen) = admin.call(search(secret)).await;
    assert!(!messages(&seen).is_empty());
    assert_eq!(browser().call(search(json!({}))).await.0, 401);
    assert_eq!(
        viewer
            .call(search(json!({ "text": "x".repeat(300) })))
            .await
            .0,
        422
    );

    sqlx::query("DELETE FROM hosts WHERE id = ANY($1)")
        .bind(&hosts)
        .execute(&db)
        .await
        .unwrap();
}
