//! Routing `<env>.<project>.localhost` to an environment's primary service, on the dedicated
//! proxy listener or, for `shared` environments, on the web listener before operator admission.
//! It forwards bytes after reading the first request head, so WebSocket upgrades pass through;
//! one connection stays with the environment its first request named.
use std::{sync::Arc, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

use super::{EnvironmentService, ProxyMode};

#[cfg(test)]
#[path = "proxy_tests.rs"]
mod tests;

const MAX_HEAD: usize = 16 * 1024;
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
const FUNNEL_HEADER: &str = "tailscale-funnel-request";

/// Serves the dedicated proxy on `listener` until the task is dropped.
pub async fn serve(listener: TcpListener, environments: Arc<EnvironmentService>) {
    loop {
        let Ok((client, _)) = listener.accept().await else {
            continue;
        };
        let environments = environments.clone();
        tokio::spawn(async move {
            if let Err(error) = forward_dedicated(client, &environments).await {
                tracing::debug!(%error, "environment proxy connection ended");
            }
        });
    }
}

async fn forward_dedicated(
    mut client: TcpStream,
    environments: &EnvironmentService,
) -> std::io::Result<()> {
    let (head, complete) = first_head(&mut client).await?;
    if !complete {
        return reply(
            &mut client,
            "400 Bad Request",
            "Request head is incomplete.",
        )
        .await;
    }
    forward(client, head, environments, ProxyMode::Dedicated).await
}

/// The bytes read up to the end of the first request head, and whether the head is complete
/// within the size and time limits.
pub(crate) async fn first_head(client: &mut TcpStream) -> std::io::Result<(Vec<u8>, bool)> {
    let mut head = Vec::with_capacity(1024);
    let complete = tokio::time::timeout(HEAD_TIMEOUT, read_head(client, &mut head))
        .await
        .unwrap_or(Ok(false))?;
    Ok((head, complete))
}

/// The environment a request head names by its `Host`, if any.
pub(crate) fn named_environment(head: &[u8]) -> Option<String> {
    host_header(head).and_then(|host| environment_id(&host))
}

/// Sends `head` and the rest of the connection to the environment it names when that
/// environment is served by `mode`; otherwise answers 404.
pub(crate) async fn forward(
    mut client: TcpStream,
    head: Vec<u8>,
    environments: &EnvironmentService,
    mode: ProxyMode,
) -> std::io::Result<()> {
    if has_header(&head, FUNNEL_HEADER) {
        return reply(&mut client, "403 Forbidden", "Forbidden").await;
    }
    let port = named_environment(&head).and_then(|id| environments.route(&id, mode));
    let Some(port) = port else {
        return reply(
            &mut client,
            "404 Not Found",
            "No running RushDino environment answers on this host. Run `rushdino env list`.",
        )
        .await;
    };
    let mut upstream = match TcpStream::connect(("127.0.0.1", port)).await {
        Ok(upstream) => upstream,
        Err(_) => {
            return reply(
                &mut client,
                "502 Bad Gateway",
                "The environment's service is not accepting connections.",
            )
            .await
        }
    };
    upstream.write_all(&head).await?;
    tokio::io::copy_bidirectional(&mut client, &mut upstream).await?;
    Ok(())
}

/// Reads until the end of the first request head; `false` when the client stops first or the
/// head exceeds the limit. Bytes after the head stay in `head` and are forwarded.
async fn read_head(client: &mut TcpStream, head: &mut Vec<u8>) -> std::io::Result<bool> {
    let mut chunk = [0u8; 4096];
    loop {
        if head.windows(4).any(|w| w == b"\r\n\r\n") {
            return Ok(true);
        }
        if head.len() >= MAX_HEAD {
            return Ok(false);
        }
        let read = client.read(&mut chunk).await?;
        if read == 0 {
            return Ok(false);
        }
        head.extend_from_slice(&chunk[..read]);
    }
}

async fn reply(client: &mut TcpStream, status: &str, body: &str) -> std::io::Result<()> {
    let response = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}\n",
        body.len() + 1
    );
    client.write_all(response.as_bytes()).await?;
    client.shutdown().await
}

fn header(head: &[u8], wanted: &str) -> Option<String> {
    let end = head.windows(4).position(|w| w == b"\r\n\r\n")?;
    let text = std::str::from_utf8(&head[..end]).ok()?;
    text.split("\r\n").skip(1).find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case(wanted)
            .then(|| value.trim().to_owned())
    })
}

fn has_header(head: &[u8], name: &str) -> bool {
    header(head, name).is_some()
}

pub(crate) fn host_header(head: &[u8]) -> Option<String> {
    header(head, "host")
}

/// The environment ID named by a `Host` value of the form `<id>.[<label>.]localhost[:port]`.
fn environment_id(host: &str) -> Option<String> {
    let name = host.rsplit_once(':').map_or(host, |(name, _)| name);
    let name = name.to_ascii_lowercase();
    let labels = name.strip_suffix(".localhost")?;
    let id = labels.split('.').next()?;
    (!id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric())).then(|| id.to_owned())
}
