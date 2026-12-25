//! HTTP clients that also work on a host without CA certificates, as minimal images are.

use std::sync::LazyLock;

use reqwest::{Client, ClientBuilder, Result};

/// Whether the system has CA certificates. Without any, reqwest builds no client at all,
/// not even one for `http://` or a local socket.
static ROOTS: LazyLock<bool> = LazyLock::new(|| {
    let found = Client::builder().build().is_ok();
    if !found {
        tracing::warn!(
            "no CA certificates on this host, so no https:// address can be trusted: \
             install the package ca-certificates and restart the agent"
        );
    }
    found
});

pub fn has_roots() -> bool {
    *ROOTS
}

pub fn build(builder: ClientBuilder) -> Result<Client> {
    build_with(builder, has_roots())
}

/// Without roots the client trusts nobody: `https://` fails, the rest works.
fn build_with(builder: ClientBuilder, roots: bool) -> Result<Client> {
    match roots {
        true => builder.build(),
        false => builder.tls_certs_only([]).build(),
    }
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::*;

    #[tokio::test]
    async fn plain_http_works_without_roots() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = stream.read(&mut [0; 1024]).await;
            let answer = b"HTTP/1.1 204 No Content\r\n\r\n";
            stream.write_all(answer).await.unwrap();
        });
        let client = build_with(Client::builder().no_proxy(), false).unwrap();
        assert_eq!(client.get(url).send().await.unwrap().status(), 204);
    }
}
