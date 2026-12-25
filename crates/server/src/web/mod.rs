//! Browser API: one endpoint, `POST /api/web`, whose request and response bodies
//! are HPKE-sealed. The session travels in an HttpOnly cookie.
//!
//! This module opens the envelope and authorises; each area lives in its own file.

mod alerts;
mod anomalies;
mod backups;
mod checks;
pub(crate) mod flow;
mod hosts;
mod logs;
mod mfa;
mod passkeys;
mod session;
mod settings;
mod users;
mod vulns;

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use lightmon_protocol::open_web;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::{PgPool, types::Json};
use webauthn_rs::prelude::{PublicKeyCredential, RegisterPublicKeyCredential};

use crate::{App, MAX_SKEW_US, internal, unix_us};

pub(crate) use users::sso_session;
pub use users::upsert_admin;

#[derive(Deserialize)]
struct Request {
    sent_at_us: i64,
    #[serde(flatten)]
    op: Op,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Op {
    Login {
        username: String,
        password: String,
    },
    MfaCode {
        ticket: String,
        code: String,
    },
    MfaPasskeyStart {
        ticket: String,
    },
    MfaPasskeyFinish {
        ticket: String,
        credential: Box<PublicKeyCredential>,
    },
    PasskeyLoginStart,
    PasskeyLoginFinish {
        ticket: String,
        credential: Box<PublicKeyCredential>,
    },
    HostState {
        host_id: i64,
    },
    Security,
    TotpSetup {
        password: String,
    },
    TotpEnable {
        code: String,
    },
    TotpDisable {
        password: String,
    },
    RecoveryCodes {
        password: String,
    },
    PasskeyRegisterStart {
        password: String,
    },
    PasskeyRegisterFinish {
        ticket: String,
        name: String,
        credential: Box<RegisterPublicKeyCredential>,
    },
    PasskeyDelete {
        password: String,
        id: i64,
    },
    MfaPolicy,
    SetMfaPolicy {
        roles: Vec<Role>,
    },
    ResetMfa {
        id: i64,
    },
    Logout,
    Me,
    /// `None` removes the photo. Always the caller's own.
    SetAvatar {
        avatar: Option<String>,
    },
    ChangePassword {
        old: String,
        new: String,
    },
    Hosts,
    Overview {
        host_id: Option<i64>,
    },
    Metrics {
        host_id: i64,
        names: Vec<String>,
        range: hosts::Range,
    },
    Groups,
    Users,
    CreateUser {
        username: String,
        password: String,
        role: Role,
        groups: Vec<i64>,
    },
    UpdateUser {
        id: i64,
        role: Role,
        disabled: bool,
        /// Left as they are when absent.
        groups: Option<Vec<i64>>,
        password: Option<String>,
    },
    DeleteUser {
        id: i64,
    },
    Vulnerabilities(vulns::Filter),
    Vulnerability {
        release: String,
        id: String,
        package: String,
    },
    SecurityOverview,
    SetVulnerabilitySource {
        source: String,
    },
    RefreshVulnerabilities,
    CreateGroup(hosts::Group),
    UpdateGroup {
        id: i64,
        #[serde(flatten)]
        group: hosts::Group,
    },
    DeleteGroup {
        id: i64,
    },
    SetGroupMembers {
        id: i64,
        hosts: Vec<i64>,
        users: Vec<i64>,
    },
    SetHostGroup {
        host_id: i64,
        group_id: Option<i64>,
    },
    DeleteHost {
        host_id: i64,
    },
    CreateToken(settings::Token),
    Tokens,
    RevokeToken {
        id: i64,
    },
    Alerts,
    AckAlert {
        id: i64,
    },
    Silences,
    CreateSilence(alerts::Silence),
    DeleteSilence {
        id: i64,
    },
    Rules,
    SaveRule(alerts::Rule),
    DeleteRule {
        id: i64,
    },
    Channels,
    SaveChannel(alerts::ChannelForm),
    DeleteChannel {
        id: i64,
    },
    TestChannel {
        id: i64,
    },
    Notifications,
    AlertSettings,
    SetAlertSettings(alerts::Settings),
    Checks,
    CheckHistory {
        host_id: Option<i64>,
        range: hosts::Range,
    },
    SaveCheck(checks::Check),
    DeleteCheck {
        id: i64,
    },
    Backups,
    SetBackups(backups::Settings),
    /// Replaces the key pair; the answer holds the private key, this one time.
    BackupKey,
    RunBackup,
    Logs(logs::Search),
    Anomalies,
    DismissAnomaly {
        id: i64,
    },
    AnomalySettings,
    SetAnomalySettings(anomalies::Settings),
    Retention,
    SetRetention(settings::Retention),
    Audit,
}

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Role {
    Admin,
    Operator,
    Viewer,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Operator => "operator",
            Self::Viewer => "viewer",
        }
    }
}

struct User {
    id: i64,
    name: String,
    role: String,
    /// The role demands a second factor and this account has none yet.
    must_enroll: bool,
    /// Of this request's session.
    token_hash: Vec<u8>,
}

impl User {
    fn admin(&self) -> bool {
        self.role == "admin"
    }
}

pub(crate) type Result<T = Value> = std::result::Result<T, StatusCode>;

fn db_error(e: sqlx::Error) -> StatusCode {
    match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => StatusCode::CONFLICT,
        sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        _ => internal(e),
    }
}

pub(crate) fn valid_name(name: &str) -> Result<&str> {
    let name = name.trim();
    let ok = !name.is_empty() && name.len() <= 64 && !name.chars().any(char::is_control);
    ok.then_some(name).ok_or(StatusCode::UNPROCESSABLE_ENTITY)
}

pub(crate) async fn audit(db: &PgPool, username: &str, action: &str, detail: &str) -> Result<()> {
    sqlx::query("INSERT INTO audit_log (username, action, detail) VALUES ($1, $2, $3)")
        .bind(username)
        .bind(action)
        .bind(detail)
        .execute(db)
        .await
        .map_err(db_error)?;
    Ok(())
}

/// Runs a query whose single column is a JSON value.
async fn fetch_json<'q>(
    db: &PgPool,
    query: sqlx::query::QueryScalar<'q, sqlx::Postgres, Json<Value>, sqlx::postgres::PgArguments>,
) -> Result {
    Ok(query.fetch_one(db).await.map_err(db_error)?.0)
}

/// Steps of signing in, which by nature have no session yet.
async fn signed_out(app: &App, op: Op) -> Result<std::result::Result<(Value, Option<String>), Op>> {
    Ok(Ok(match op {
        Op::Login { username, password } => session::login(app, username, password).await?,
        Op::MfaCode { ticket, code } => mfa::sign_in(app, ticket, code).await?,
        Op::MfaPasskeyStart { ticket } => (passkeys::second_factor_start(app, ticket).await?, None),
        Op::MfaPasskeyFinish { ticket, credential } => {
            passkeys::second_factor_finish(app, ticket, *credential).await?
        }
        Op::PasskeyLoginStart => (passkeys::sign_in_start(app).await?, None),
        Op::PasskeyLoginFinish { ticket, credential } => {
            passkeys::sign_in_finish(app, ticket, *credential).await?
        }
        op => return Ok(Err(op)),
    }))
}

pub(crate) async fn handle(State(app): State<App>, headers: HeaderMap, body: Bytes) -> Response {
    // A cross-site form cannot send this type without a CORS preflight.
    let content_type = headers.get(header::CONTENT_TYPE);
    if content_type.is_none_or(|v| v != "application/octet-stream") {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let Ok((encapped, request, reply)) = open_web::<Request>(&app.key, &body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let result = async {
        if (unix_us() - request.sent_at_us).abs() > MAX_SKEW_US {
            return Err(StatusCode::BAD_REQUEST);
        }
        refuse_replay(&app.db, &encapped).await?;
        dispatch(&app, &headers, request.op).await
    }
    .await;
    match result {
        Ok((value, cookie)) => match reply.seal(&value) {
            Ok(body) => match cookie {
                Some(cookie) => ([(header::SET_COOKIE, cookie)], body).into_response(),
                None => body.into_response(),
            },
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        },
        Err(status) => status.into_response(),
    }
}

async fn refuse_replay(db: &PgPool, encapped: &[u8]) -> Result<()> {
    sqlx::query("DELETE FROM web_seen WHERE expires_at < now()")
        .execute(db)
        .await
        .map_err(db_error)?;
    // Kept for twice the accepted clock skew.
    let new = sqlx::query(
        "INSERT INTO web_seen VALUES ($1, now() + interval '10 minutes') ON CONFLICT DO NOTHING",
    )
    .bind(encapped)
    .execute(db)
    .await
    .map_err(db_error)?;
    (new.rows_affected() == 1)
        .then_some(())
        .ok_or(StatusCode::CONFLICT)
}

async fn dispatch(app: &App, headers: &HeaderMap, op: Op) -> Result<(Value, Option<String>)> {
    let op = match signed_out(app, op).await? {
        Ok(reply) => return Ok(reply),
        Err(op) => op,
    };
    let db = &app.db;
    let user = session::current_user(db, headers).await?;

    // Until the required second factor exists, only setting it up is allowed.
    let enrolling = matches!(
        op,
        Op::Logout
            | Op::Me
            | Op::Security
            | Op::TotpSetup { .. }
            | Op::TotpEnable { .. }
            | Op::PasskeyRegisterStart { .. }
            | Op::PasskeyRegisterFinish { .. }
            | Op::ChangePassword { .. }
    );
    if user.must_enroll && !enrolling {
        return Err(StatusCode::FORBIDDEN);
    }

    // Deny by default: everything not listed here needs the admin role.
    let open_to_all = matches!(
        op,
        Op::Logout
            | Op::Me
            | Op::HostState { .. }
            | Op::Security
            | Op::TotpSetup { .. }
            | Op::TotpEnable { .. }
            | Op::TotpDisable { .. }
            | Op::RecoveryCodes { .. }
            | Op::PasskeyRegisterStart { .. }
            | Op::PasskeyRegisterFinish { .. }
            | Op::PasskeyDelete { .. }
            | Op::SetAvatar { .. }
            | Op::ChangePassword { .. }
            | Op::Hosts
            | Op::Overview { .. }
            | Op::CheckHistory { .. }
            | Op::Metrics { .. }
            | Op::Groups
            | Op::Alerts
            | Op::Logs(_)
            | Op::Anomalies
            | Op::Silences
            | Op::Vulnerabilities(_)
            | Op::Vulnerability { .. }
            | Op::SecurityOverview
            | Op::Checks
    );
    let handles_alerts = matches!(
        op,
        Op::AckAlert { .. }
            | Op::DismissAnomaly { .. }
            | Op::CreateSilence(_)
            | Op::DeleteSilence { .. }
    );
    let allowed = open_to_all || user.admin() || (handles_alerts && user.role == "operator");
    if !allowed {
        return Err(StatusCode::FORBIDDEN);
    }

    let value = match op {
        Op::Login { .. }
        | Op::MfaCode { .. }
        | Op::MfaPasskeyStart { .. }
        | Op::MfaPasskeyFinish { .. }
        | Op::PasskeyLoginStart
        | Op::PasskeyLoginFinish { .. } => unreachable!("handled above"),
        Op::HostState { host_id } => hosts::state(db, &user, host_id).await?,
        Op::Security => mfa::status(db, &user).await?,
        Op::TotpSetup { password } => mfa::setup(app, &user, password).await?,
        Op::TotpEnable { code } => mfa::enable(app, &user, code).await?,
        Op::TotpDisable { password } => mfa::disable(app, &user, password).await?,
        Op::RecoveryCodes { password } => mfa::regenerate_recovery(app, &user, password).await?,
        Op::PasskeyRegisterStart { password } => {
            passkeys::register_start(app, &user, password).await?
        }
        Op::PasskeyRegisterFinish {
            ticket,
            name,
            credential,
        } => passkeys::register_finish(app, &user, ticket, name, *credential).await?,
        Op::PasskeyDelete { password, id } => passkeys::delete(app, &user, password, id).await?,
        Op::MfaPolicy => mfa::policy(db).await?,
        Op::SetMfaPolicy { roles } => mfa::set_policy(db, &user, roles).await?,
        Op::Vulnerabilities(filter) => vulns::list(db, &user, filter).await?,
        Op::Vulnerability {
            release,
            id,
            package,
        } => vulns::places(db, &user, &release, &id, &package).await?,
        Op::SecurityOverview => vulns::overview(db, &user).await?,
        Op::SetVulnerabilitySource { source } => vulns::set_source(db, &user, &source).await?,
        Op::RefreshVulnerabilities => vulns::refresh(db, &user).await?,
        Op::DeleteUser { id } => users::delete(db, &user, id).await?,
        Op::ResetMfa { id } => mfa::reset(db, &user, id).await?,
        Op::Logout => {
            let cookie = session::logout(app, headers).await?;
            return Ok((json!({}), Some(cookie)));
        }
        Op::Me => users::me(db, &user).await?,
        Op::SetAvatar { avatar } => users::set_avatar(db, &user, avatar).await?,
        Op::ChangePassword { old, new } => {
            users::change_password(db, &user, old, new).await?;
            return Ok((json!({}), Some(session::set_cookie(app, "", 0))));
        }
        Op::Hosts => hosts::list(db, &user).await?,
        Op::Overview { host_id } => hosts::overview(db, &user, host_id).await?,
        Op::Metrics {
            host_id,
            names,
            range,
        } => hosts::metrics(db, &user, host_id, &names, range).await?,
        Op::Groups => hosts::groups(db, &user).await?,
        Op::CreateGroup(group) => hosts::create_group(db, &user, &group).await?,
        Op::UpdateGroup { id, group } => hosts::update_group(db, &user, id, &group).await?,
        Op::DeleteGroup { id } => hosts::delete_group(db, &user, id).await?,
        Op::SetGroupMembers { id, hosts, users } => {
            hosts::set_members(db, &user, id, hosts, users).await?
        }
        Op::SetHostGroup { host_id, group_id } => {
            hosts::set_group(db, &user, host_id, group_id).await?
        }
        Op::DeleteHost { host_id } => hosts::delete(db, &user, host_id).await?,
        Op::Users => users::list(db).await?,
        Op::CreateUser {
            username,
            password,
            role,
            groups,
        } => users::create(db, &user, username, password, role, groups).await?,
        Op::UpdateUser {
            id,
            role,
            disabled,
            groups,
            password,
        } => {
            let change = users::Update {
                id,
                role,
                disabled,
                groups,
                password,
            };
            users::update(db, &user, change).await?
        }
        Op::Alerts => alerts::list(db, &user).await?,
        Op::AckAlert { id } => alerts::acknowledge(db, &user, id).await?,
        Op::Silences => alerts::silences(db, &user).await?,
        Op::CreateSilence(silence) => alerts::create_silence(db, &user, silence).await?,
        Op::DeleteSilence { id } => alerts::delete_silence(db, &user, id).await?,
        Op::Rules => alerts::rules(db).await?,
        Op::SaveRule(rule) => alerts::save_rule(db, &user, rule).await?,
        Op::DeleteRule { id } => alerts::delete_rule(db, &user, id).await?,
        Op::Channels => alerts::channels(db).await?,
        Op::SaveChannel(form) => alerts::save_channel(app, &user, form).await?,
        Op::DeleteChannel { id } => alerts::delete_channel(db, &user, id).await?,
        Op::TestChannel { id } => alerts::test_channel(app, &user, id).await?,
        Op::Notifications => alerts::notifications(db).await?,
        Op::AlertSettings => alerts::settings(db).await?,
        Op::SetAlertSettings(settings) => alerts::set_settings(db, &user, settings).await?,
        Op::Checks => checks::list(db, &user).await?,
        Op::CheckHistory { host_id, range } => checks::history(db, &user, host_id, range).await?,
        Op::SaveCheck(check) => checks::save(db, &user, check).await?,
        Op::DeleteCheck { id } => checks::delete(db, &user, id).await?,
        Op::Backups => backups::status(app).await?,
        Op::SetBackups(settings) => backups::set(app, &user, settings).await?,
        Op::BackupKey => backups::new_key(app, &user).await?,
        Op::RunBackup => backups::start(app, &user).await?,
        Op::CreateToken(token) => settings::create(app, &user, token).await?,
        Op::Tokens => settings::tokens(db).await?,
        Op::RevokeToken { id } => settings::revoke(db, &user, id).await?,
        Op::Anomalies => anomalies::list(db, &user).await?,
        Op::DismissAnomaly { id } => anomalies::dismiss(db, &user, id).await?,
        Op::AnomalySettings => anomalies::settings(db).await?,
        Op::SetAnomalySettings(s) => anomalies::set_settings(db, &user, s).await?,
        Op::Logs(search) => logs::search(db, &user, search).await?,
        Op::Retention => settings::retention(db).await?,
        Op::SetRetention(days) => settings::set_retention(db, &user, days).await?,
        Op::Audit => settings::audit_log(db).await?,
    };
    Ok((value, None))
}
