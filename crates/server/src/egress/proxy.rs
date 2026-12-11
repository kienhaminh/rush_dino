//! A small HTTP proxy on 127.0.0.1: `CONNECT host:port` tunnels (HTTPS, and anything else a
//! client tunnels) and plain `http://` requests. It connects where the client asks, records the
//! host, and copies bytes both ways; it never reads inside a tunnel and never refuses a host.

use std::{net::IpAddr, sync::Arc, time::Duration};

use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_util::sync::CancellationToken;

use super::{recorder::Recorder, verdict};

/// The longest request head a client may send before its body or tunnel.
const MAX_HEAD: usize = 64 * 1024;
/// How long a client has to send its request head, and the proxy to reach the host.
const SETUP_TIMEOUT: Duration = Duration::from_secs(30);

/// Accepts connections for `bot` until `cancel`.
pub(super) async fn serve(
    listener: TcpListener,
    bot: Arc<str>,
    recorder: Arc<Recorder>,
    cancel: CancellationToken,
) {
    loop {
        let accepted = tokio::select! {
            _ = cancel.cancelled() => return,
            accepted = listener.accept() => accepted,
        };
        match accepted {
            Ok((client, _)) => {
                let bot = bot.clone();
                let recorder = recorder.clone();
                let cancel = cancel.clone();
                tokio::spawn(async move {
                    tokio::select! {
                        _ = cancel.cancelled() => {}
                        _ = handle(client, &bot, &recorder) => {}
                    }
                });
            }
            Err(error) => {
                tracing::debug!(%error, "egress proxy accept failed");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
}

async fn handle(mut client: TcpStream, bot: &str, recorder: &Recorder) {
    let Ok(Some((head, rest))) = tokio::time::timeout(SETUP_TIMEOUT, read_head(&mut client))
        .await
        .unwrap_or(Ok(None))
    else {
        return;
    };
    let Some(request) = Request::parse(&head) else {
        let _ = client.write_all(response(400)).await;
        return;
    };
    let target = match request.target() {
        Some(target) => target,
        None => {
            let _ = client.write_all(response(400)).await;
            return;
        }
    };
    let connected = tokio::time::timeout(SETUP_TIMEOUT, connect(&target.host, target.port)).await;
    let (mut upstream, addresses) = match connected {
        Ok(Ok(connected)) => connected,
        _ => {
            let _ = client.write_all(response(502)).await;
            return;
        }
    };
    let host = verdict::normalize(&target.host);
    recorder
        .connected(
            bot,
            &host,
            target.port,
            verdict::classify(&host, &addresses),
        )
        .await;
    let sent = if request.method.eq_ignore_ascii_case("CONNECT") {
        match client
            .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
            .await
        {
            Ok(()) => upstream.write_all(&rest).await,
            Err(error) => Err(error),
        }
    } else {
        let mut forwarded = request.origin_form(&target);
        forwarded.extend_from_slice(&rest);
        upstream.write_all(&forwarded).await
    };
    if sent.is_ok() {
        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    }
}

/// Reads up to the blank line that ends a request head; returns the head and the bytes after it.
async fn read_head(client: &mut TcpStream) -> std::io::Result<Option<(Vec<u8>, Vec<u8>)>> {
    let mut buffer = Vec::with_capacity(1024);
    let mut chunk = [0_u8; 4096];
    loop {
        let read = client.read(&mut chunk).await?;
        if read == 0 {
            return Ok(None);
        }
        let searched_from = buffer.len().saturating_sub(3);
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(end) = find(&buffer[searched_from..], b"\r\n\r\n") {
            let end = searched_from + end + 4;
            let rest = buffer.split_off(end);
            return Ok(Some((buffer, rest)));
        }
        if buffer.len() > MAX_HEAD {
            let _ = client.write_all(response(431)).await;
            return Ok(None);
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Resolves `host` and connects to the first address that answers.
async fn connect(host: &str, port: u16) -> std::io::Result<(TcpStream, Vec<IpAddr>)> {
    let name = verdict::normalize(host);
    let addresses: Vec<std::net::SocketAddr> = tokio::net::lookup_host((name.as_str(), port))
        .await?
        .collect();
    let stream = TcpStream::connect(addresses.as_slice()).await?;
    Ok((
        stream,
        addresses.iter().map(|address| address.ip()).collect(),
    ))
}

fn response(status: u16) -> &'static [u8] {
    match status {
        400 => b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        431 => {
            b"HTTP/1.1 431 Request Header Fields Too Large\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        }
        _ => b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    }
}

/// Where a request asks to go.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Target {
    pub host: String,
    pub port: u16,
    /// For a plain request: the path and query to send the host.
    pub path: String,
}

/// A request head: its first line and its header lines.
#[derive(Debug)]
pub(super) struct Request {
    pub method: String,
    pub uri: String,
    pub version: String,
    pub headers: Vec<(String, String)>,
}

impl Request {
    pub(super) fn parse(head: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(head).ok()?;
        let mut lines = text.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let method = first.next()?.to_owned();
        let uri = first.next()?.to_owned();
        let version = first.next()?.to_owned();
        if first.next().is_some() || method.is_empty() || !version.starts_with("HTTP/") {
            return None;
        }
        let headers = lines
            .take_while(|line| !line.is_empty())
            .map(|line| {
                let (name, value) = line.split_once(':')?;
                Some((name.trim().to_owned(), value.trim().to_owned()))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            method,
            uri,
            version,
            headers,
        })
    }

    /// `host:port` of a `CONNECT`, or the host of an absolute `http://` URI.
    pub(super) fn target(&self) -> Option<Target> {
        if self.method.eq_ignore_ascii_case("CONNECT") {
            let (host, port) = split_host_port(&self.uri)?;
            return Some(Target {
                host,
                port: port?,
                path: String::new(),
            });
        }
        let rest = self
            .uri
            .get(..7)
            .filter(|scheme| scheme.eq_ignore_ascii_case("http://"))
            .map(|_| &self.uri[7..])?;
        let (authority, path) = match rest.find(['/', '?']) {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, "/"),
        };
        // Credentials in the URL are the host's, not the proxy's; they stay out of the log.
        let authority = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        let (host, port) = split_host_port(authority)?;
        let path = if path.starts_with('?') {
            format!("/{path}")
        } else {
            path.to_owned()
        };
        Some(Target {
            host,
            port: port.unwrap_or(80),
            path,
        })
    }

    /// The request as the host expects it: origin-form, without the proxy's headers, and
    /// asking the host to close the connection after its answer (the next request on a kept
    /// connection could be for another host). An upgrade (a WebSocket) keeps its `Connection`
    /// header: the connection becomes that one stream.
    pub(super) fn origin_form(&self, target: &Target) -> Vec<u8> {
        let mut head = format!("{} {} {}\r\n", self.method, target.path, self.version);
        let upgrade = self
            .headers
            .iter()
            .any(|(name, _)| name.eq_ignore_ascii_case("upgrade"));
        let mut has_host = false;
        for (name, value) in &self.headers {
            let lower = name.to_ascii_lowercase();
            let dropped = match lower.as_str() {
                "proxy-authorization" | "proxy-connection" | "keep-alive" => true,
                "connection" => !upgrade,
                _ => false,
            };
            if dropped {
                continue;
            }
            has_host |= lower == "host";
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if !has_host {
            let host = if target.host.contains(':') {
                format!("[{}]", target.host)
            } else {
                target.host.clone()
            };
            if target.port == 80 {
                head.push_str(&format!("Host: {host}\r\n"));
            } else {
                head.push_str(&format!("Host: {host}:{}\r\n", target.port));
            }
        }
        if !upgrade {
            head.push_str("Connection: close\r\n");
        }
        head.push_str("\r\n");
        head.into_bytes()
    }
}

/// Splits `host:port`, `[v6]:port` or a bare host.
fn split_host_port(authority: &str) -> Option<(String, Option<u16>)> {
    if authority.is_empty() {
        return None;
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(port) => Some(port.parse().ok()?),
            None if after.is_empty() => None,
            None => return None,
        };
        return Some((host.to_owned(), port));
    }
    match authority.rsplit_once(':') {
        // A bare IPv6 address has more than one colon and no port.
        Some((host, _)) if host.contains(':') => Some((authority.to_owned(), None)),
        Some((host, port)) if !host.is_empty() => Some((host.to_owned(), Some(port.parse().ok()?))),
        Some(_) => None,
        None => Some((authority.to_owned(), None)),
    }
}

#[cfg(test)]
#[path = "proxy_tests.rs"]
mod tests;
