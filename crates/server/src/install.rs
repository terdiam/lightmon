//! What a host needs to install the agent with one command: a script, and the agent for
//! each processor. Public, like the releases: the token is what lets a host in.

use std::path::{Path, PathBuf};

use axum::{
    extract::Path as Segment,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};

const SCRIPT: &str = include_str!("install.sh");

pub(crate) async fn script() -> impl IntoResponse {
    let headers = [
        (header::CONTENT_TYPE, "text/x-shellscript; charset=utf-8"),
        (header::CACHE_CONTROL, "no-cache"),
    ];
    (headers, SCRIPT)
}

/// `None` for anything but the two processors, so a request never names a path.
fn archive(dir: &Path, arch: &str) -> Option<PathBuf> {
    let known = ["x86_64", "aarch64"].contains(&arch);
    known.then(|| dir.join(format!("lightmon-agent-{arch}.tar.gz")))
}

/// The Docker image has the archives; a server started with cargo does not.
pub(crate) async fn agent(Segment(arch): Segment<String>) -> Response {
    let dir = std::env::var_os("LIGHTMON_AGENT_DIR")
        .map_or_else(|| "/usr/local/share/lightmon".into(), PathBuf::from);
    let Some(path) = archive(&dir, &arch) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match tokio::fs::read(&path).await {
        Ok(file) => {
            let headers = [
                (header::CONTENT_TYPE, "application/gzip"),
                (header::CACHE_CONTROL, "no-cache"),
            ];
            (headers, file).into_response()
        }
        Err(e) => {
            tracing::warn!("no agent to install at {}: {e}", path.display());
            StatusCode::NOT_FOUND.into_response()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_processors_name_a_file() {
        let dir = Path::new("/agents");
        assert_eq!(
            archive(dir, "aarch64"),
            Some("/agents/lightmon-agent-aarch64.tar.gz".into())
        );
        for bad in ["", "arm", "../x86_64", "x86_64/../../etc/passwd"] {
            assert_eq!(archive(dir, bad), None, "{bad}");
        }
    }
}
