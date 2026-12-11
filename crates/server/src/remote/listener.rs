//! The remote port's accept loop. Unlike the API port it bounds what a stranger can hold open:
//! connections in all and per address (per address only where the TCP peer is the client, not
//! behind an edge proxy), the time a TLS handshake and a request's headers may take, and it
//! stops taking connections when the server shuts down, letting open requests finish.

use std::{
    collections::HashMap,
    future::Future,
    net::{IpAddr, SocketAddr},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{body::Body, extract::ConnectInfo, Router};
use hyper::{body::Incoming, Request};
use hyper_util::{
    rt::{TokioExecutor, TokioIo, TokioTimer},
    server::{conn::auto::Builder, graceful::GracefulShutdown},
    service::TowerToHyperService,
};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt as _;

/// Open connections at most, from everyone.
const MAX_CONNECTIONS: usize = 1024;
/// Open connections at most from one address, where the TCP peer is the client.
const MAX_CONNECTIONS_PER_ADDRESS: usize = 64;
/// How long a client has for the TLS handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a client has to send a request's headers.
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);
/// How long open requests get to finish once the server stops.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// A bound remote port, ready to serve.
pub(crate) struct Bound {
    pub(crate) listener: TcpListener,
    pub(crate) tls: Option<TlsAcceptor>,
    /// Behind an edge proxy every connection comes from the proxy: no per-address cap.
    pub(crate) edge: bool,
}

impl Bound {
    pub(crate) fn local_addr(&self) -> std::io::Result<SocketAddr> {
        self.listener.local_addr()
    }
}

/// Serves `app` on `bound` until `shutdown` completes.
pub(crate) async fn serve(bound: Bound, app: Router, shutdown: impl Future<Output = ()>) {
    let Bound {
        listener,
        tls,
        edge,
    } = bound;
    let mut builder = Builder::new(TokioExecutor::new());
    builder
        .http1()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_TIMEOUT);
    let builder = Arc::new(builder);
    let graceful = GracefulShutdown::new();
    let slots = Arc::new(Slots::default());
    tokio::pin!(shutdown);
    loop {
        let (tcp, peer) = tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok(accepted) => accepted,
                Err(error) => {
                    // Out of file descriptors and the like: wait a little instead of spinning.
                    tracing::debug!(%error, "remote port: accept failed");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
            () = &mut shutdown => break,
        };
        let per_address = (!edge).then_some(peer.ip());
        let Some(slot) = Slots::take(&slots, per_address) else {
            tracing::debug!(%peer, "remote port: connection limit reached");
            continue;
        };
        let _ = tcp.set_nodelay(true);
        let service = app
            .clone()
            .map_request(move |mut request: Request<Incoming>| {
                request.extensions_mut().insert(ConnectInfo(peer));
                request.map(Body::new)
            });
        let service = TowerToHyperService::new(service);
        let builder = builder.clone();
        let watcher = graceful.watcher();
        let tls = tls.clone();
        tokio::spawn(async move {
            let _slot = slot;
            match tls {
                Some(acceptor) => {
                    let Some(stream) = handshake(&acceptor, tcp, peer).await else {
                        return;
                    };
                    let conn =
                        builder.serve_connection_with_upgrades(TokioIo::new(stream), service);
                    if let Err(error) = watcher.watch(conn.into_owned()).await {
                        tracing::debug!(%peer, %error, "remote port: connection ended");
                    }
                }
                None => {
                    let conn = builder.serve_connection_with_upgrades(TokioIo::new(tcp), service);
                    if let Err(error) = watcher.watch(conn.into_owned()).await {
                        tracing::debug!(%peer, %error, "remote port: connection ended");
                    }
                }
            }
        });
    }
    drop(listener);
    if tokio::time::timeout(DRAIN_TIMEOUT, graceful.shutdown())
        .await
        .is_err()
    {
        tracing::debug!("remote port: requests still open at shutdown were cut");
    }
}

async fn handshake(
    acceptor: &TlsAcceptor,
    tcp: TcpStream,
    peer: SocketAddr,
) -> Option<tokio_rustls::server::TlsStream<TcpStream>> {
    match tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(tcp)).await {
        Ok(Ok(stream)) => Some(stream),
        Ok(Err(error)) => {
            tracing::debug!(%peer, %error, "remote port: TLS handshake failed");
            None
        }
        Err(_) => {
            tracing::debug!(%peer, "remote port: TLS handshake timed out");
            None
        }
    }
}

/// Open connections, in all and per address.
#[derive(Default)]
struct Slots {
    counts: Mutex<(usize, HashMap<IpAddr, usize>)>,
}

/// One open connection; dropping it frees the slot.
struct Slot {
    slots: Arc<Slots>,
    address: Option<IpAddr>,
}

impl Slots {
    fn take(slots: &Arc<Self>, address: Option<IpAddr>) -> Option<Slot> {
        let mut counts = slots.counts.lock().expect("slots lock");
        if counts.0 >= MAX_CONNECTIONS {
            return None;
        }
        if let Some(address) = address {
            let open = counts.1.entry(address).or_insert(0);
            if *open >= MAX_CONNECTIONS_PER_ADDRESS {
                return None;
            }
            *open += 1;
        }
        counts.0 += 1;
        Some(Slot {
            slots: slots.clone(),
            address,
        })
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut counts = self.slots.counts.lock().expect("slots lock");
        counts.0 = counts.0.saturating_sub(1);
        if let Some(address) = self.address {
            if let Some(open) = counts.1.get_mut(&address) {
                *open -= 1;
                if *open == 0 {
                    counts.1.remove(&address);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_address_cannot_take_every_slot_and_freed_slots_come_back() {
        let slots = Arc::new(Slots::default());
        let ip: IpAddr = "203.0.113.9".parse().unwrap();
        let held: Vec<Slot> = (0..MAX_CONNECTIONS_PER_ADDRESS)
            .map(|_| Slots::take(&slots, Some(ip)).expect("slot"))
            .collect();
        assert!(Slots::take(&slots, Some(ip)).is_none());
        let other: IpAddr = "203.0.113.10".parse().unwrap();
        assert!(Slots::take(&slots, Some(other)).is_some());
        drop(held);
        assert!(Slots::take(&slots, Some(ip)).is_some());
        assert_eq!(
            slots.counts.lock().unwrap().1.len(),
            0,
            "freed addresses are forgotten"
        );
    }
}
