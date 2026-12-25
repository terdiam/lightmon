use std::{env, fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};

use anyhow::{Context, Result, bail};
use lightmon_protocol::Keypair;
use lightmon_server::{
    Config, OidcConfig,
    backup::{self, Backups, Place},
};
use sqlx::postgres::PgPoolOptions;

/// Loads the server key, creating it (mode 0600) on first start.
fn load_key(path: &Path) -> Result<Keypair> {
    if !path.exists() {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let key = Keypair::generate();
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?
            .write_all(hex::encode(key.secret_bytes()).as_bytes())?;
        return Ok(key);
    }
    let secret = hex::decode(fs::read_to_string(path)?.trim()).context("server key is not hex")?;
    Ok(Keypair::from_secret(&secret)?)
}

fn var(name: &str) -> Option<String> {
    env::var(name).ok().filter(|v| !v.is_empty())
}

/// Passkeys need `LIGHTMON_PUBLIC_URL`; single sign-on also needs `LIGHTMON_OIDC_*`.
fn config() -> Result<Config> {
    let public_url = var("LIGHTMON_PUBLIC_URL")
        .map(|u| u.parse().context("LIGHTMON_PUBLIC_URL is not a URL"))
        .transpose()?;
    let oidc = match var("LIGHTMON_OIDC_ISSUER") {
        Some(issuer) => {
            let secret = match var("LIGHTMON_OIDC_CLIENT_SECRET_FILE") {
                Some(path) => Some(fs::read_to_string(path)?.trim().to_string()),
                None => var("LIGHTMON_OIDC_CLIENT_SECRET"),
            };
            Some(OidcConfig {
                issuer,
                client_id: var("LIGHTMON_OIDC_CLIENT_ID")
                    .context("LIGHTMON_OIDC_CLIENT_ID is not set")?,
                client_secret: secret,
                name: var("LIGHTMON_OIDC_NAME").unwrap_or_else(|| "single sign-on".into()),
                role_claim: var("LIGHTMON_OIDC_ROLE_CLAIM").unwrap_or_else(|| "groups".into()),
                admin: var("LIGHTMON_OIDC_ADMIN"),
                operator: var("LIGHTMON_OIDC_OPERATOR"),
                viewer: var("LIGHTMON_OIDC_VIEWER"),
                default_role: var("LIGHTMON_OIDC_DEFAULT_ROLE"),
            })
        }
        None => None,
    };
    let backups = Place {
        database_url: var("DATABASE_URL").context("DATABASE_URL is not set")?,
        dir: var("LIGHTMON_BACKUP_DIR")
            .unwrap_or_else(|| "data/backups".into())
            .into(),
    };
    Ok(Config {
        public_url,
        oidc,
        backups: Some(backups),
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    let command = env::args().nth(1).unwrap_or_else(|| "serve".into());
    let key_file = env::var("LIGHTMON_KEY_FILE").unwrap_or_else(|_| "data/server.key".into());

    if command == "pubkey" {
        println!("{}", hex::encode(load_key(Path::new(&key_file))?.public()));
        return Ok(());
    }
    if command == "restore" {
        let usage = "usage: lightmon-server restore <file.dump.age> <file with the backup key>";
        let file = env::args().nth(2).context(usage)?;
        let key = fs::read_to_string(env::args().nth(3).context(usage)?)?;
        let url = env::var("DATABASE_URL").context("DATABASE_URL is not set")?;
        backup::restore(&url, Path::new(&file), &key).await?;
        println!("restored; start the server with the same server key as before");
        return Ok(());
    }
    if !["serve", "token", "cluster-token", "create-admin"].contains(&command.as_str()) {
        bail!(
            "usage: lightmon-server [serve|token [group]|cluster-token|pubkey|create-admin <username>|restore <file> <key file>]"
        );
    }

    let db = PgPoolOptions::new()
        .max_connections(10)
        .connect(&env::var("DATABASE_URL").context("DATABASE_URL is not set")?)
        .await?;
    lightmon_server::MIGRATOR.run(&db).await?;

    if command == "token" || command == "cluster-token" {
        let cluster = command == "cluster-token";
        let token = match env::args().nth(2) {
            Some(group) if !cluster => lightmon_server::create_group_token(&db, &group).await?,
            _ => lightmon_server::create_token(&db, cluster).await?,
        };
        println!("{token}");
        return Ok(());
    }

    if command == "create-admin" {
        let username = env::args()
            .nth(2)
            .context("usage: lightmon-server create-admin <username>")?;
        let password = match env::var("LIGHTMON_ADMIN_PASSWORD") {
            Ok(password) => password,
            Err(_) => rpassword::prompt_password("password (12 characters minimum): ")?,
        };
        lightmon_server::upsert_admin(&db, &username, password).await?;
        println!("admin {username} is ready");
        return Ok(());
    }

    let key = load_key(Path::new(&key_file))?;
    let listen = env::var("LIGHTMON_LISTEN").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(&listen).await?;
    tracing::info!(%listen, public_key = %hex::encode(key.public()), "lightmon server ready");
    let secure_cookie = env::var("LIGHTMON_INSECURE_COOKIE").is_ok_and(|v| v == "1");
    let config = config()?;
    let alerts = lightmon_server::alerts::Engine::new(db.clone(), &key, config.public_url.clone());
    tokio::spawn(alerts.run());
    tokio::spawn(lightmon_server::anomalies::run(db.clone()));
    tokio::spawn(lightmon_server::vulns::run(db.clone()));
    if let Some(place) = config.backups.clone() {
        tokio::spawn(Backups::new(db.clone(), &key, place).run());
    }
    let router = lightmon_server::router_with(db, key, !secure_cookie, config)?;
    axum::serve(listener, router).await?;
    Ok(())
}
