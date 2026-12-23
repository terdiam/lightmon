//! A browser for the sealed API, shared by the integration tests.
#![allow(dead_code)]

use std::time::SystemTime;

use lightmon_protocol::{Keypair, seal_web};
use serde_json::{Value, json};
use sqlx::PgPool;

pub struct Browser {
    pub base: String,
    pub server_key: [u8; 32],
    pub cookie: String,
}

impl Browser {
    pub fn seal(&self, mut op: Value) -> (Vec<u8>, lightmon_protocol::ResponseKey) {
        op["sent_at_us"] = json!(SystemTime::UNIX_EPOCH.elapsed().unwrap().as_micros() as i64);
        seal_web(&self.server_key, &op).unwrap()
    }

    pub async fn send(&self, body: Vec<u8>) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!("{}/api/web", self.base))
            .header("content-type", "application/octet-stream")
            .header("cookie", &self.cookie)
            .body(body)
            .send()
            .await
            .unwrap()
    }

    pub async fn call(&mut self, op: Value) -> (u16, Value) {
        let (body, key) = self.seal(op);
        let response = self.send(body).await;
        let status = response.status().as_u16();
        if let Some(cookie) = response.headers().get("set-cookie") {
            let cookie = cookie.to_str().unwrap();
            assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
            self.cookie = cookie.split(';').next().unwrap().to_string();
        }
        let value = match status {
            200 => key.open(&response.bytes().await.unwrap()).unwrap(),
            _ => Value::Null,
        };
        (status, value)
    }

    pub async fn login(&mut self, username: &str, password: &str) -> u16 {
        let op = json!({ "op": "login", "username": username, "password": password });
        self.call(op).await.0
    }
}

pub const PASSWORD: &str = "correct horse battery";

pub async fn database() -> PgPool {
    let db = PgPool::connect(&std::env::var("DATABASE_URL").unwrap())
        .await
        .unwrap();
    lightmon_server::MIGRATOR.run(&db).await.unwrap();
    db
}

/// Unique per run, so the tests can be repeated on one database.
pub fn run_id() -> u128 {
    SystemTime::UNIX_EPOCH.elapsed().unwrap().as_micros()
}

/// Serves the app on a free port and returns a factory for browsers.
pub async fn serve(
    db: PgPool,
    auth: impl FnOnce(&str) -> lightmon_server::Config,
) -> impl Fn() -> Browser {
    serve_with(db, Keypair::generate(), auth).await
}

/// `serve` with a key the test also needs.
pub async fn serve_with(
    db: PgPool,
    server: Keypair,
    auth: impl FnOnce(&str) -> lightmon_server::Config,
) -> impl Fn() -> Browser {
    let server_key = server.public();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = lightmon_server::router_with(db, server, false, auth(&base)).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    move || Browser {
        base: base.clone(),
        server_key,
        cookie: String::new(),
    }
}
