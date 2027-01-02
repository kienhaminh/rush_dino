//! Local per-turn HTTP + CONNECT egress proxy enforcing Net Zone 0 / 1 / 2 with DNS pinning.

use std::{
    collections::HashSet,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use rushdino_common::{
    AppError, Result,
    security::validation::{is_private_ip, validate_and_resolve_url_async},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};
use tokio_util::sync::CancellationToken;

use super::zones::{host_matches_pattern, is_forbidden_host, normalize_host};
use crate::constants::{
    SANDBOX_BLOCKED_HOST_HEADER, SANDBOX_PROXY_CONNECT_TIMEOUT, SANDBOX_PROXY_HEADER_TIMEOUT,
    SANDBOX_PROXY_MAX_HEADER_BYTES,
};

/// Network allowlist scope bound to one turn or shell invocation so concurrent bots never share grants.
#[derive(Debug, Clone)]
pub struct ProxyScope {
    pub allow_hosts: Vec<String>,
}

impl ProxyScope {
    pub fn new(allow_hosts: Vec<String>) -> Self {
        Self { allow_hosts }
    }

    fn is_allowed(&self, host: &str) -> bool {
        self.allow_hosts
            .iter()
            .any(|pattern| host_matches_pattern(host, pattern))
    }
}

/// Shared egress proxy factory held by `Sandbox`.
#[derive(Debug, Clone, Default)]
pub struct EgressProxy;

impl EgressProxy {
    pub fn new() -> Self {
        Self
    }

    /// Binds an isolated `127.0.0.1:0` proxy listener for a single turn/shell scope.
    pub async fn bind_scope(&self, scope: ProxyScope) -> Result<TurnProxy> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let cancel = CancellationToken::new();
        let blocked = Arc::new(Mutex::new(Vec::<String>::new()));

        let task_cancel = cancel.clone();
        let task_scope = Arc::new(scope);
        let task_blocked = Arc::clone(&blocked);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    () = task_cancel.cancelled() => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _peer)) = accepted else {
                            break;
                        };
                        let conn_scope = Arc::clone(&task_scope);
                        let conn_blocked = Arc::clone(&task_blocked);
                        tokio::spawn(async move {
                            let _ = handle_connection(stream, conn_scope, conn_blocked).await;
                        });
                    }
                }
            }
        });

        Ok(TurnProxy {
            addr,
            cancel,
            blocked,
        })
    }
}

/// Active per-turn proxy listener. Automatically shuts down on drop.
pub struct TurnProxy {
    addr: SocketAddr,
    cancel: CancellationToken,
    blocked: Arc<Mutex<Vec<String>>>,
}

impl TurnProxy {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    pub fn proxy_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.addr.port())
    }

    /// Returns deduplicated Net Zone 2 public hosts blocked during this proxy's lifetime.
    pub fn blocked_hosts(&self) -> Vec<String> {
        let guard = match self.blocked.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for host in guard.iter() {
            if seen.insert(host.clone()) {
                out.push(host.clone());
            }
        }
        out
    }
}

impl Drop for TurnProxy {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

#[derive(Debug)]
enum ProxyDecision {
    Allow(Vec<SocketAddr>),
    DenyPrivate,
    NeedsApproval(String),
    UpstreamDnsError,
}

async fn handle_connection(
    mut client: TcpStream,
    scope: Arc<ProxyScope>,
    blocked: Arc<Mutex<Vec<String>>>,
) -> Result<()> {
    let Some((header_bytes, leftover)) = read_http_headers(&mut client).await? else {
        return Ok(());
    };

    let header_text = String::from_utf8_lossy(&header_bytes);
    let mut lines = header_text.split("\r\n");
    let Some(request_line) = lines.next() else {
        write_error(&mut client, 400, "Bad Request", None, "empty request").await;
        return Ok(());
    };

    let mut parts = request_line.split_whitespace();
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next())
    else {
        write_error(
            &mut client,
            400,
            "Bad Request",
            None,
            "malformed request line",
        )
        .await;
        return Ok(());
    };

    let headers: Vec<(&str, &str)> = lines
        .filter(|line| !line.is_empty())
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim(), v.trim()))
        .collect();

    if method.eq_ignore_ascii_case("CONNECT") {
        let Some((host, port)) = parse_authority(target, 443) else {
            write_error(
                &mut client,
                400,
                "Bad Request",
                None,
                "invalid CONNECT authority",
            )
            .await;
            return Ok(());
        };
        match evaluate_target(&host, port, "https", &scope).await {
            ProxyDecision::Allow(addrs) => {
                let Some(upstream) = connect_pinned(&addrs).await else {
                    write_error(
                        &mut client,
                        502,
                        "Bad Gateway",
                        None,
                        "upstream connect failed",
                    )
                    .await;
                    return Ok(());
                };
                if client
                    .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
                    .await
                    .is_err()
                {
                    return Ok(());
                }
                let mut upstream = upstream;
                if !leftover.is_empty() && upstream.write_all(&leftover).await.is_err() {
                    return Ok(());
                }
                let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
            }
            ProxyDecision::DenyPrivate => {
                write_error(
                    &mut client,
                    403,
                    "Forbidden",
                    None,
                    "Blocked private or loopback destination",
                )
                .await;
            }
            ProxyDecision::NeedsApproval(norm_host) => {
                record_blocked(&blocked, &norm_host);
                write_error(
                    &mut client,
                    403,
                    "Forbidden",
                    Some(&norm_host),
                    &format!("Host requires operator approval: {norm_host}"),
                )
                .await;
            }
            ProxyDecision::UpstreamDnsError => {
                write_error(
                    &mut client,
                    502,
                    "Bad Gateway",
                    None,
                    "failed to resolve upstream host",
                )
                .await;
            }
        }
        return Ok(());
    }

    // Plain HTTP proxy request: e.g. `GET http://host:port/path HTTP/1.1`
    let Some((scheme, host, port, origin_path)) = parse_http_target(target, &headers) else {
        write_error(
            &mut client,
            400,
            "Bad Request",
            None,
            "invalid HTTP proxy target",
        )
        .await;
        return Ok(());
    };

    match evaluate_target(&host, port, &scheme, &scope).await {
        ProxyDecision::Allow(addrs) => {
            let Some(mut upstream) = connect_pinned(&addrs).await else {
                write_error(
                    &mut client,
                    502,
                    "Bad Gateway",
                    None,
                    "upstream connect failed",
                )
                .await;
                return Ok(());
            };
            let forward =
                build_forward_headers(method, &origin_path, version, &host, port, &headers);
            if upstream.write_all(forward.as_bytes()).await.is_err() {
                return Ok(());
            }
            if !leftover.is_empty() && upstream.write_all(&leftover).await.is_err() {
                return Ok(());
            }
            let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
        }
        ProxyDecision::DenyPrivate => {
            write_error(
                &mut client,
                403,
                "Forbidden",
                None,
                "Blocked private or loopback destination",
            )
            .await;
        }
        ProxyDecision::NeedsApproval(norm_host) => {
            record_blocked(&blocked, &norm_host);
            write_error(
                &mut client,
                403,
                "Forbidden",
                Some(&norm_host),
                &format!("Host requires operator approval: {norm_host}"),
            )
            .await;
        }
        ProxyDecision::UpstreamDnsError => {
            write_error(
                &mut client,
                502,
                "Bad Gateway",
                None,
                "failed to resolve upstream host",
            )
            .await;
        }
    }

    Ok(())
}

async fn evaluate_target(
    raw_host: &str,
    port: u16,
    scheme: &str,
    scope: &ProxyScope,
) -> ProxyDecision {
    let Some(norm_host) = normalize_host(raw_host) else {
        return ProxyDecision::DenyPrivate;
    };

    // Net Zone 0: literal loopback, local, or private/CGNAT/link-local/metadata IP.
    if is_forbidden_host(&norm_host) {
        return ProxyDecision::DenyPrivate;
    }

    let formatted_host = if norm_host.contains(':') {
        format!("[{norm_host}]")
    } else {
        norm_host.clone()
    };
    let url = format!("{scheme}://{formatted_host}:{port}/");

    if scope.is_allowed(&norm_host) {
        // Always pass `&[]` as `allowed_hosts` so DNS resolution + `is_private_ip` ALWAYS runs
        // and we pin the resolved SocketAddrs against DNS rebinding.
        return match validate_and_resolve_url_async(&url, &[]).await {
            Ok((_, addrs)) if !addrs.is_empty() => ProxyDecision::Allow(addrs),
            Err(rushdino_common::security::validation::ValidationError::SsrfBlocked(_)) => {
                ProxyDecision::DenyPrivate
            }
            _ => ProxyDecision::UpstreamDnsError,
        };
    }

    // Not in Net Zone 1: check quickly if DNS resolves to a private IP (Net Zone 0, never pending).
    if resolves_to_private_ip(&norm_host, port).await {
        return ProxyDecision::DenyPrivate;
    }

    ProxyDecision::NeedsApproval(norm_host)
}

async fn resolves_to_private_ip(host: &str, port: u16) -> bool {
    let target = format!("{host}:{port}");
    let lookup =
        tokio::time::timeout(Duration::from_secs(2), tokio::net::lookup_host(&target)).await;
    let Ok(Ok(addrs)) = lookup else {
        return false;
    };
    addrs.into_iter().any(|addr| is_private_ip(addr.ip()))
}

async fn connect_pinned(addrs: &[SocketAddr]) -> Option<TcpStream> {
    for addr in addrs {
        if is_private_ip(addr.ip()) {
            continue;
        }
        if let Ok(Ok(stream)) =
            tokio::time::timeout(SANDBOX_PROXY_CONNECT_TIMEOUT, TcpStream::connect(addr)).await
        {
            return Some(stream);
        }
    }
    None
}

async fn read_http_headers(stream: &mut TcpStream) -> Result<Option<(Vec<u8>, Vec<u8>)>> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];

    let read_fut = async {
        loop {
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                return Ok(None);
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = find_header_end(&buf) {
                let leftover = buf.split_off(pos + 4);
                buf.truncate(pos);
                return Ok(Some((buf, leftover)));
            }
            if buf.len() > SANDBOX_PROXY_MAX_HEADER_BYTES {
                return Err(AppError::Validation(
                    "proxy request headers too large".into(),
                ));
            }
        }
    };

    match tokio::time::timeout(SANDBOX_PROXY_HEADER_TIMEOUT, read_fut).await {
        Ok(res) => res,
        Err(_) => Ok(None),
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn parse_authority(raw: &str, default_port: u16) -> Option<(String, u16)> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.contains(['@', '?', '#', '/', '\\'])
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        let (host, tail) = rest.split_once(']')?;
        let port = if let Some(port_str) = tail.strip_prefix(':') {
            port_str.parse::<u16>().ok()?
        } else if tail.is_empty() {
            default_port
        } else {
            return None;
        };
        return Some((host.to_owned(), port));
    }
    match trimmed.rsplit_once(':') {
        Some((host, port_str)) if !host.is_empty() => {
            let port = port_str.parse::<u16>().ok()?;
            Some((host.to_owned(), port))
        }
        _ => Some((trimmed.to_owned(), default_port)),
    }
}

fn parse_http_target(
    target: &str,
    headers: &[(&str, &str)],
) -> Option<(String, String, u16, String)> {
    let lower = target.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let scheme_end = target.find("://")?;
        let scheme = target[..scheme_end].to_ascii_lowercase();
        let default_port = if scheme == "https" { 443 } else { 80 };
        let after = &target[scheme_end + 3..];
        let (raw_authority, origin_path) = match after.find(['/', '?', '#']) {
            Some(idx) => {
                let tail = &after[idx..];
                let without_frag = tail.split('#').next().unwrap_or("");
                let path = if without_frag.is_empty() {
                    "/".to_owned()
                } else if without_frag.starts_with('/') {
                    without_frag.to_owned()
                } else {
                    format!("/{without_frag}")
                };
                (&after[..idx], path)
            }
            None => (after, "/".to_owned()),
        };
        // Strip optional `userinfo@` so `http://github.com@127.0.0.1/` resolves to `127.0.0.1`.
        let authority = raw_authority
            .rsplit_once('@')
            .map_or(raw_authority, |(_, host_part)| host_part);
        let (host, port) = parse_authority(authority, default_port)?;
        return Some((scheme, host, port, origin_path));
    }

    let host_header = headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("host"))
        .map(|(_, v)| *v)?;
    let (host, port) = parse_authority(host_header, 80)?;
    let without_frag = target.split('#').next().unwrap_or("/");
    let origin_path = if without_frag.starts_with('/') {
        without_frag.to_owned()
    } else {
        format!("/{without_frag}")
    };
    Some(("http".to_owned(), host, port, origin_path))
}

fn build_forward_headers(
    method: &str,
    origin_path: &str,
    version: &str,
    host: &str,
    port: u16,
    headers: &[(&str, &str)],
) -> String {
    let mut out = format!("{method} {origin_path} {version}\r\n");
    let mut has_host = false;
    for (k, v) in headers {
        if k.eq_ignore_ascii_case("proxy-connection")
            || k.eq_ignore_ascii_case("proxy-authorization")
            || k.eq_ignore_ascii_case("connection")
        {
            continue;
        }
        if k.eq_ignore_ascii_case("host") {
            has_host = true;
        }
        out.push_str(k);
        out.push_str(": ");
        out.push_str(v);
        out.push_str("\r\n");
    }
    if !has_host {
        if port == 80 {
            out.push_str(&format!("Host: {host}\r\n"));
        } else {
            out.push_str(&format!("Host: {host}:{port}\r\n"));
        }
    }
    out.push_str("Connection: close\r\n\r\n");
    out
}

async fn write_error(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    blocked_host: Option<&str>,
    body: &str,
) {
    let mut resp = format!("HTTP/1.1 {status} {reason}\r\nContent-Type: text/plain\r\n");
    if let Some(host) = blocked_host {
        resp.push_str(&format!("{SANDBOX_BLOCKED_HOST_HEADER}: {host}\r\n"));
    }
    let body_bytes = body.as_bytes();
    resp.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    ));
    let _ = stream.write_all(resp.as_bytes()).await;
    let _ = stream.write_all(body_bytes).await;
}

fn record_blocked(blocked: &Arc<Mutex<Vec<String>>>, host: &str) {
    let mut guard = match blocked.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if !guard.iter().any(|h| h == host) {
        guard.push(host.to_owned());
    }
}
