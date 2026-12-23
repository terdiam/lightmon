//! Needs TimescaleDB: `DATABASE_URL=postgres://... cargo test -- --ignored`

use std::time::SystemTime;

use lightmon_protocol::{
    Ack, ENROLL_PATH, EnrollRequest, INGEST_PATH, IngestRequest, Keypair, LogLine, Sample,
    seal_request,
    state::{Pool, State},
};
use sqlx::PgPool;

fn now_us() -> i64 {
    SystemTime::UNIX_EPOCH.elapsed().unwrap().as_micros() as i64
}

#[tokio::test]
#[ignore = "needs DATABASE_URL"]
async fn enroll_ingest_and_reject() {
    let db = PgPool::connect(&std::env::var("DATABASE_URL").unwrap())
        .await
        .unwrap();
    lightmon_server::MIGRATOR.run(&db).await.unwrap();

    let server = Keypair::generate();
    let token = lightmon_server::create_token(&db, false).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = lightmon_server::router(db.clone(), server.clone(), true);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

    let http = reqwest::Client::new();
    let post = async |path: &str, body: Vec<u8>| {
        let response = http
            .post(format!("{base}{path}"))
            .body(body)
            .send()
            .await
            .unwrap();
        (
            response.status().as_u16(),
            response.bytes().await.unwrap().to_vec(),
        )
    };

    let agent = Keypair::generate();
    let enroll_with = |who: &Keypair, token: &str| {
        let request = EnrollRequest {
            sent_at_us: now_us(),
            token: token.into(),
            hostname: "test-host".into(),
            os: "linux".into(),
            kernel: "6".into(),
        };
        seal_request(&server.public(), who, ENROLL_PATH, &request).unwrap()
    };
    let enroll = |who: &Keypair| enroll_with(who, &token);
    let ingest = |who: &Keypair, sent_at_us: i64, value: f64| {
        let request = IngestRequest {
            sent_at_us,
            samples: vec![Sample {
                t_ms: sent_at_us / 1_000,
                name: "cpu_percent".into(),
                labels: [("core".into(), "0".into())].into(),
                value,
            }],
            logs: Vec::new(),
            state: Default::default(),
        };
        seal_request(&server.public(), who, INGEST_PATH, &request).unwrap()
    };

    let (body, key) = enroll(&agent);
    let (status, reply) = post(ENROLL_PATH, body).await;
    assert_eq!(status, 200);
    key.open::<Ack>(&reply).unwrap();
    // A token works once.
    assert_eq!(
        post(ENROLL_PATH, enroll(&Keypair::generate()).0).await.0,
        401
    );

    // That of a cluster works for every node, until it is revoked.
    let cluster = lightmon_server::create_token(&db, true).await.unwrap();
    let join = || enroll_with(&Keypair::generate(), &cluster).0;
    assert_eq!(post(ENROLL_PATH, join()).await.0, 200);
    assert_eq!(post(ENROLL_PATH, join()).await.0, 200);
    let hash = lightmon_server::token_hash(&cluster);
    sqlx::query("UPDATE enroll_tokens SET revoked_at = now() WHERE token_hash = $1")
        .bind(hash)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(post(ENROLL_PATH, join()).await.0, 401);

    let (body, key) = ingest(&agent, now_us(), 42.0);
    let (status, reply) = post(INGEST_PATH, body.clone()).await;
    assert_eq!(status, 200);
    key.open::<Ack>(&reply).unwrap();

    assert_eq!(post(INGEST_PATH, body).await.0, 401, "replay");
    let stranger = ingest(&Keypair::generate(), now_us(), 1.0).0;
    assert_eq!(post(INGEST_PATH, stranger).await.0, 401, "unknown agent");
    let stale = ingest(&agent, now_us() - 3_600_000_000, 1.0).0;
    assert_eq!(post(INGEST_PATH, stale).await.0, 401, "stale");
    assert_eq!(
        post(INGEST_PATH, b"{\"samples\":[]}".to_vec()).await.0,
        400,
        "plaintext"
    );
    let nan = ingest(&agent, now_us(), f64::NAN).0;
    assert_eq!(post(INGEST_PATH, nan).await.0, 400, "NaN does not decode");

    let with_state = |state: State| {
        let request = IngestRequest {
            sent_at_us: now_us(),
            samples: vec![],
            logs: vec![],
            state,
        };
        seal_request(&server.public(), &agent, INGEST_PATH, &request)
            .unwrap()
            .0
    };
    let pool = |health: &str| State {
        pools: Some(vec![Pool {
            name: "tank".into(),
            health: health.into(),
            ..Pool::default()
        }]),
        ..State::default()
    };
    let with_line = |level: u8, message: &str, t_ms: i64| {
        let line = LogLine {
            t_ms,
            source: "nginx".into(),
            level,
            message: message.into(),
        };
        let request = IngestRequest {
            sent_at_us: now_us(),
            samples: vec![],
            logs: vec![line],
            state: State::default(),
        };
        seal_request(&server.public(), &agent, INGEST_PATH, &request)
            .unwrap()
            .0
    };
    let now_ms = now_us() / 1_000;
    let marker = format!("line {now_ms}");
    assert_eq!(
        post(INGEST_PATH, with_line(3, &marker, now_ms)).await.0,
        200
    );
    assert_eq!(
        post(INGEST_PATH, with_line(9, "level", now_ms)).await.0,
        422
    );
    assert_eq!(post(INGEST_PATH, with_line(3, "a\0b", now_ms)).await.0, 422);
    assert_eq!(
        post(INGEST_PATH, with_line(3, "tomorrow", now_ms + 86_400_000))
            .await
            .0,
        422
    );
    assert_eq!(
        post(INGEST_PATH, with_line(3, &"x".repeat(9_000), now_ms))
            .await
            .0,
        422
    );
    let stored: (i64,) =
        sqlx::query_as("SELECT count(*) FROM logs WHERE message = $1 AND level = 3")
            .bind(&marker)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(stored.0, 1);

    assert_eq!(post(INGEST_PATH, with_state(pool("ONLINE"))).await.0, 200);
    assert_eq!(post(INGEST_PATH, with_state(pool("DEGRADED"))).await.0, 200);
    assert_eq!(post(INGEST_PATH, with_state(pool("a\0b"))).await.0, 422);
    let huge = "x".repeat(2 * 1024 * 1024);
    assert_eq!(post(INGEST_PATH, with_state(pool(&huge))).await.0, 422);
    let unknown =
        serde_json::json!({"sent_at_us": now_us(), "samples": [], "state": {"shell": []}});
    let unknown = seal_request(&server.public(), &agent, INGEST_PATH, &unknown).unwrap();
    assert_eq!(post(INGEST_PATH, unknown.0).await.0, 400, "unknown section");
    let (health,): (String,) = sqlx::query_as(
        "SELECT data->0->>'health' FROM host_state JOIN hosts h ON h.id = host_id
         WHERE h.public_key = $1 AND kind = 'pools'",
    )
    .bind(agent.public().as_slice())
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(health, "DEGRADED", "only the latest is kept");

    let (value,): (f64,) = sqlx::query_as(
        "SELECT value FROM samples JOIN series s ON s.id = series_id
         JOIN hosts h ON h.id = s.host_id WHERE h.public_key = $1",
    )
    .bind(agent.public().as_slice())
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(value, 42.0);
}
