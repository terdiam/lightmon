//! Needs TimescaleDB and the PostgreSQL client programs:
//! `DATABASE_URL=postgres://... cargo test -- --ignored`

mod common;

use std::{collections::BTreeMap, env, fs, os::unix::fs::PermissionsExt};

use common::{PASSWORD, run_id, serve_with};
use lightmon_protocol::Keypair;
use lightmon_server::{
    Config, MIGRATOR,
    backup::{Backups, Place, restore},
};
use serde_json::{Value, json};
use sqlx::PgPool;

/// Row count and content hash of every table in `public` and of the hypertable.
async fn content(db: &PgPool) -> BTreeMap<String, (i64, Option<String>)> {
    let tables: Vec<(String,)> =
        sqlx::query_as("SELECT tablename::text FROM pg_tables WHERE schemaname = 'public'")
            .fetch_all(db)
            .await
            .unwrap();
    let mut all = BTreeMap::new();
    for (table,) in tables {
        let sql = format!(
            "SELECT count(*), md5(string_agg(t::text, ',' ORDER BY t::text)) FROM {table} t"
        );
        let row = sqlx::query_as(sqlx::AssertSqlSafe(sql)).fetch_one(db).await;
        all.insert(table, row.unwrap());
    }
    all
}

#[tokio::test]
#[ignore = "needs a database"]
async fn backup_and_restore() {
    let url = env::var("DATABASE_URL").unwrap();
    let admin = PgPool::connect(&url).await.unwrap();
    let id = run_id();
    let named = |name: &str| {
        let mut url: url::Url = url.parse().unwrap();
        url.set_path(name);
        url.to_string()
    };
    let (from, to) = (format!("backup_{id}"), format!("restore_{id}"));
    for name in [&from, &to] {
        let sql = format!("CREATE DATABASE {name}");
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
            .execute(&admin)
            .await
            .unwrap();
    }
    let db = PgPool::connect(&named(&from)).await.unwrap();
    MIGRATOR.run(&db).await.unwrap();
    // Six days, less than the retention that runs again right after a restore.
    for sql in [
        "INSERT INTO hosts (name, os, kernel, public_key) VALUES ('one', 'Linux', '6', '\\x01')",
        "INSERT INTO series (host_id, name, labels) SELECT id, 'cpu_usage_percent', '{}' FROM hosts",
        "INSERT INTO samples (time, series_id, value)
         SELECT t, s.id, extract(epoch FROM t)::int8 % 100
         FROM series s, generate_series(now() - interval '6 days', now(), interval '10 minutes') t",
        "CALL refresh_continuous_aggregate('samples_1m', NULL, now() - interval '3 hours')",
        "SELECT compress_chunk(c) FROM show_chunks('samples', older_than => interval '3 days') c",
    ] {
        sqlx::raw_sql(sql).execute(&db).await.expect(sql);
    }
    lightmon_server::upsert_admin(&db, "root", PASSWORD.into())
        .await
        .unwrap();

    let dir = env::temp_dir().join(format!("lightmon-backup-{id}"));
    let place = Place {
        database_url: named(&from),
        dir: dir.clone(),
    };
    let server = Keypair::generate();
    let backups = Backups::new(db.clone(), &server, place.clone());
    let browser = serve_with(db.clone(), server, |_| Config {
        backups: Some(place),
        ..Config::default()
    })
    .await;
    let mut root = browser();
    assert_eq!(root.login("root", PASSWORD).await, 200);
    let settings = |changes: Value| {
        let mut op = json!({ "op": "set_backups", "enabled": true, "at": "02:00", "zone": "UTC",
            "keep_days": 7, "keep_weeks": 4, "local": true, "s3": null, "s3_secret": null });
        op.as_object_mut()
            .unwrap()
            .extend(changes.as_object().unwrap().clone());
        op
    };

    // Nobody but an admin, and nothing that cannot work.
    assert_eq!(browser().call(json!({ "op": "backups" })).await.0, 401);
    assert_eq!(root.call(settings(json!({}))).await.0, 422, "no key yet");
    let (_, made) = root.call(json!({ "op": "backup_key" })).await;
    let key = made["key"].as_str().unwrap().to_string();
    let s3 = json!({ "endpoint": "https://s3.example.com", "region": "auto", "bucket": "backups", "access_key": "a" });
    for bad in [
        json!({ "at": "25:00" }),
        json!({ "zone": "Mars/Base" }),
        json!({ "keep_days": 0 }),
        json!({ "local": false }),
        json!({ "s3": s3 }),
    ] {
        assert_eq!(root.call(settings(bad.clone())).await.0, 422, "{bad}");
    }
    assert_eq!(root.call(settings(json!({}))).await.0, 200);

    let before = content(&db).await;
    backups.make(true).await;
    let (_, status) = root.call(json!({ "op": "backups" })).await;
    let backup = &status["list"][0];
    assert_eq!(backup["status"], "ok", "{backup}");
    assert!(
        !status.to_string().contains("AGE-SECRET-KEY"),
        "the private key is not kept"
    );
    let file = dir.join(backup["file"].as_str().unwrap());
    let raw = fs::read(&file).unwrap();
    assert_eq!(raw.len() as i64, backup["bytes"].as_i64().unwrap());
    assert!(raw.starts_with(b"age-encryption.org/v1"));
    assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(
        fs::read_dir(&dir).unwrap().count(),
        1,
        "no partial file left"
    );

    // Restoring: only with the right key, only into an empty database.
    let (_, other) = lightmon_server::backup::new_key();
    let target = named(&to);
    assert!(restore(&target, &file, &other).await.is_err());
    let used = restore(&named(&from), &file, &key).await.unwrap_err();
    assert!(used.to_string().contains("not empty"), "{used}");
    let mut cut = raw.clone();
    cut.truncate(raw.len() / 2);
    let broken = dir.join("broken");
    fs::write(&broken, cut).unwrap();
    let broken_db = format!("broken_{id}");
    let sql = format!("CREATE DATABASE {broken_db}");
    sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
        .execute(&admin)
        .await
        .unwrap();
    assert!(
        restore(&named(&broken_db), &broken, &key).await.is_err(),
        "half a file"
    );

    restore(&target, &file, &key).await.unwrap();
    let restored = PgPool::connect(&target).await.unwrap();
    let after = content(&restored).await;
    assert_eq!(before.len(), after.len());
    for (table, rows) in &before {
        match table.as_str() {
            "sessions" => assert_eq!(after[table].0, 0, "nobody is signed in"),
            // Written by the backup itself, or by the sign-in.
            "backups" | "web_seen" => {}
            _ => assert_eq!(&after[table], rows, "{table}"),
        }
    }
    let rollup =
        "SELECT count(*), sum(sum)::float8 FROM samples_1m WHERE time < now() - interval '4 hours'";
    let one: (i64, Option<f64>) = sqlx::query_as(rollup).fetch_one(&db).await.unwrap();
    let two: (i64, Option<f64>) = sqlx::query_as(rollup).fetch_one(&restored).await.unwrap();
    assert_eq!(one, two);
    let jobs =
        "SELECT count(*) FROM timescaledb_information.jobs WHERE hypertable_name IS NOT NULL";
    let one: (i64,) = sqlx::query_as(jobs).fetch_one(&db).await.unwrap();
    let two: (i64,) = sqlx::query_as(jobs).fetch_one(&restored).await.unwrap();
    assert_eq!(one, two, "retention and compression still run");
    sqlx::raw_sql("INSERT INTO samples (time, series_id, value) SELECT now(), id, 1 FROM series")
        .execute(&restored)
        .await
        .unwrap();

    // A failure is an alert, and the next good backup ends it.
    fs::remove_dir_all(&dir).unwrap();
    fs::write(&dir, "in the way").unwrap();
    backups.make(false).await;
    let alert = "SELECT status, detail FROM alerts WHERE source = 'backup'";
    let (state, detail): (String, String) = sqlx::query_as(alert).fetch_one(&db).await.unwrap();
    assert_eq!(state, "firing");
    assert!(detail.contains("cannot create"), "{detail}");
    fs::remove_file(&dir).unwrap();
    backups.make(false).await;
    let (state, _): (String, String) = sqlx::query_as(alert).fetch_one(&db).await.unwrap();
    assert_eq!(state, "resolved");

    fs::remove_dir_all(&dir).unwrap();
    db.close().await;
    restored.close().await;
    for name in [&from, &to, &broken_db] {
        let sql = format!("DROP DATABASE {name} WITH (FORCE)");
        sqlx::raw_sql(sqlx::AssertSqlSafe(sql))
            .execute(&admin)
            .await
            .unwrap();
    }
}
