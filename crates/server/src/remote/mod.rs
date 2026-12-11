//! The remote port (docs/features/operations.md, *Remote hosting and pairing*): how other
//! computers reach the server without Tailscale. It serves the same API as the API port, but
//! every request on it is [`Ingress::Remote`], and so is a request that reaches the API port
//! from another computer.
//! Remote requests are signed by a registered desktop's own key, or register one with a connect
//! code; the operator secret and pairing without a code stay with the server's own computer
//! (and Tailscale Serve, which reaches the API port from there); an address that keeps sending
//! bad signatures is shut out for a while.

mod cert;
mod listener;
mod lockout;

use std::{
    net::{IpAddr, SocketAddr, UdpSocket},
    num::NonZeroU32,
    path::Path,
    sync::Arc,
};

use axum::{
    extract::{ConnectInfo, Request, State},
    http::HeaderMap,
    middleware::Next,
    response::Response,
};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use rushdino_common::{
    config::{RemoteConfig, RemoteMode},
    security_log::{self, NewEvent},
    AppError, Result,
};
use sqlx::SqlitePool;

pub(crate) use listener::serve;
pub(crate) use lockout::Lockout;

/// Where a request came in. The API port marks a request from this computer `Local` and any
/// other `Remote`; the remote port marks every request `Remote`. A request without a mark is
/// handled as `Remote`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ingress {
    Local,
    Remote,
}

/// The address a request to the remote port counts against: the TCP peer, or behind an edge
/// proxy the client address that proxy reports. Requests to the API port count against their
/// TCP peer (`middleware::extract_ip`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClientIp(pub IpAddr);

/// Connect codes traded on the remote port per minute, from every address together.
const REGISTRATIONS_PER_MINUTE: u32 = 30;

/// The remote port as configured, its certificate when it serves HTTPS itself, and the checks
/// it keeps between requests.
pub(crate) struct Remote {
    pub(crate) mode: RemoteMode,
    bind: String,
    tls: Option<Arc<rustls::ServerConfig>>,
    /// The pin of a certificate the server made itself; desktops get it in their connect code.
    pub(crate) pin: Option<String>,
    /// The address desktops connect to, when known.
    pub(crate) public_url: Option<String>,
    pub(crate) lockout: Lockout,
    registrations: DefaultDirectRateLimiter,
}

impl Remote {
    /// Reads `[remote]`; for `tls`, loads the certificate, making one under `<home>/tls/` the
    /// first time.
    pub(crate) fn prepare(config: &RemoteConfig, home: &Path) -> Result<Self> {
        let public_url = public_url(config);
        let (tls, pin) = match config.mode {
            RemoteMode::Tls => {
                let names = public_url
                    .as_deref()
                    .and_then(|url| url::Url::parse(url).ok())
                    .and_then(|url| url.host_str().map(str::to_owned))
                    .into_iter()
                    .collect::<Vec<_>>();
                let material = cert::load(config, home, &names)?;
                (Some(material.config), material.pin)
            }
            RemoteMode::Edge | RemoteMode::Off => (None, None),
        };
        Ok(Self {
            mode: config.mode,
            bind: bind_address(&config.host, config.port),
            tls,
            pin,
            public_url,
            ..Self::off()
        })
    }

    /// No remote port.
    pub(crate) fn off() -> Self {
        Self {
            mode: RemoteMode::Off,
            bind: String::new(),
            tls: None,
            pin: None,
            public_url: None,
            lockout: Lockout::default(),
            registrations: RateLimiter::direct(
                Quota::per_minute(NonZeroU32::new(REGISTRATIONS_PER_MINUTE).expect("non-zero"))
                    .allow_burst(NonZeroU32::new(10).expect("non-zero")),
            ),
        }
    }

    /// Whether one more connect code may be tried on the remote port this minute.
    pub(crate) fn admits_registration(&self) -> bool {
        self.registrations.check().is_ok()
    }

    /// Binds the remote port; `None` when it is off.
    pub(crate) async fn bind(&self) -> Result<Option<listener::Bound>> {
        if self.mode == RemoteMode::Off {
            return Ok(None);
        }
        let listener = tokio::net::TcpListener::bind(&self.bind)
            .await
            .map_err(|error| {
                AppError::Validation(format!(
                    "cannot open the remote port on {}: {error}",
                    self.bind
                ))
            })?;
        Ok(Some(listener::Bound {
            listener,
            tls: self.tls.clone().map(tokio_rustls::TlsAcceptor::from),
            edge: self.mode == RemoteMode::Edge,
        }))
    }

    /// Counts a failed signature or connect code from `ip`, and records in the security log the
    /// failure that shuts the address out.
    pub(crate) fn record_failure(&self, ip: IpAddr, pool: Arc<SqlitePool>) {
        if let Some(failures) = self.lockout.record_failure(ip, std::time::Instant::now()) {
            tracing::warn!(%ip, failures, "remote port: address shut out after failed signatures");
            tokio::spawn(async move {
                security_log::record_or_warn(
                    &pool,
                    NewEvent::system(
                        "remote_address_blocked",
                        &ip.to_string(),
                        serde_json::json!({
                            "failures": failures,
                            "minutes": lockout::BLOCK.as_secs() / 60,
                        }),
                    ),
                )
                .await;
            });
        }
    }
}

/// `[remote] public_url`, else the Railway domain a container was given, else for `tls` this
/// computer's own address.
fn public_url(config: &RemoteConfig) -> Option<String> {
    if let Some(url) = config
        .public_url
        .as_deref()
        .map(|url| url.trim().trim_end_matches('/'))
        .filter(|url| !url.is_empty())
    {
        return Some(url.to_owned());
    }
    if config.mode == RemoteMode::Off {
        return None;
    }
    if let Some(domain) = std::env::var("RAILWAY_PUBLIC_DOMAIN")
        .ok()
        .map(|domain| domain.trim().to_owned())
        .filter(|domain| !domain.is_empty())
    {
        return Some(format!("https://{domain}"));
    }
    (config.mode == RemoteMode::Tls)
        .then(own_address)
        .flatten()
        .map(|ip| match ip {
            IpAddr::V6(ip) => format!("https://[{ip}]:{}", config.port),
            IpAddr::V4(ip) => format!("https://{ip}:{}", config.port),
        })
}

/// The address this computer sends from on its default route. Connecting a UDP socket sends
/// nothing; it only picks the route.
fn own_address() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

fn bind_address(host: &str, port: u16) -> String {
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V6(ip)) => format!("[{ip}]:{port}"),
        _ => format!("{host}:{port}"),
    }
}

/// On the API port: a request from this computer is `Local`, any other is `Remote`. Tailscale
/// Serve reaches the API port from this computer. A server built without a listener (tests that
/// call the router directly) has no peer address and is `Local`. A request the remote port
/// already marked keeps its mark (both marks are on one router only in tests).
pub(crate) async fn mark_api_port(mut request: Request, next: Next) -> Response {
    if request.extensions().get::<Ingress>().is_some() {
        return next.run(request).await;
    }
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip());
    let ingress = match peer {
        Some(ip) if !ip.is_loopback() => Ingress::Remote,
        _ => Ingress::Local,
    };
    request.extensions_mut().insert(ingress);
    next.run(request).await
}

/// On the remote port: every request is `Remote`; behind an edge proxy (`State(true)`) it counts
/// against the client address the proxy reports.
pub(crate) async fn mark_remote_port(
    State(edge): State<bool>,
    mut request: Request,
    next: Next,
) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0.ip())
        .unwrap_or(IpAddr::from([0, 0, 0, 0]));
    let ip = if edge {
        forwarded_client(request.headers()).unwrap_or(peer)
    } else {
        peer
    };
    request.extensions_mut().insert(Ingress::Remote);
    request.extensions_mut().insert(ClientIp(ip));
    next.run(request).await
}

/// The client address an edge proxy reports: `X-Real-IP` (Railway sets it and drops a client's
/// own), else the last `X-Forwarded-For` entry, the one the proxy itself appended.
pub(crate) fn forwarded_client(headers: &HeaderMap) -> Option<IpAddr> {
    let real_ip = headers
        .get("x-real-ip")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse().ok());
    // Only the very last entry: an earlier one is whatever the client sent.
    real_ip.or_else(|| {
        headers
            .get_all("x-forwarded-for")
            .iter()
            .next_back()
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.rsplit(',').next())
            .and_then(|entry| entry.trim().parse().ok())
    })
}

#[cfg(test)]
#[path = "remote_tests.rs"]
mod tests;
