//! The web listener's accept loop. A connection whose first request names an environment host
//! (`<id>.<project>.localhost`) that is not an operator host goes to that `shared` environment
//! as bytes and never reaches operator admission; every other connection is served by the web
//! router, which applies it.
use std::{
    future::Future,
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
};

use axum::Router;
use hyper_util::{
    rt::{TokioExecutor, TokioIo},
    server::{conn::auto, graceful::GracefulShutdown},
    service::TowerToHyperService,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
};

use crate::environments::{proxy, EnvironmentService, ProxyMode};

/// Serves `app` and `shared` environments on `listener` until `shutdown`, then waits for open
/// operator connections to finish.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    environments: Arc<EnvironmentService>,
    operator_hosts: Arc<Vec<String>>,
    shutdown: impl Future<Output = ()>,
) {
    let graceful = GracefulShutdown::new();
    tokio::pin!(shutdown);
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            () = &mut shutdown => break,
        };
        let Ok((client, _)) = accepted else {
            continue;
        };
        let app = app.clone();
        let environments = environments.clone();
        let operator_hosts = operator_hosts.clone();
        let watcher = graceful.watcher();
        tokio::spawn(async move {
            let mut client = client;
            // An incomplete head goes on to the router, which keeps reading or answers it.
            let Ok((head, complete)) = proxy::first_head(&mut client).await else {
                return;
            };
            if complete && environment_bound(&head, &operator_hosts) {
                // Environment connections are bytes the shutdown does not wait for.
                drop(watcher);
                if let Err(error) =
                    proxy::forward(client, head, &environments, ProxyMode::Shared).await
                {
                    tracing::debug!(%error, "shared environment connection ended");
                }
                return;
            }
            let io = TokioIo::new(Rewind::new(head, client));
            let builder = auto::Builder::new(TokioExecutor::new());
            let connection =
                builder.serve_connection_with_upgrades(io, TowerToHyperService::new(app));
            if let Err(error) = watcher.watch(connection).await {
                tracing::debug!(%error, "web connection ended");
            }
        });
    }
    drop(listener);
    graceful.shutdown().await;
}

/// Whether the head's `Host` names an environment rather than the operator workspace.
fn environment_bound(head: &[u8], operator_hosts: &[String]) -> bool {
    let Some(host) = proxy::host_header(head) else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    !operator_hosts.contains(&host) && proxy::named_environment(head).is_some()
}

/// A stream that replays the bytes already read from it before reading on.
struct Rewind {
    prefix: Vec<u8>,
    offset: usize,
    inner: TcpStream,
}

impl Rewind {
    fn new(prefix: Vec<u8>, inner: TcpStream) -> Self {
        Self {
            prefix,
            offset: 0,
            inner,
        }
    }
}

impl AsyncRead for Rewind {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.offset < self.prefix.len() {
            let rest = &self.prefix[self.offset..];
            let n = rest.len().min(buf.remaining());
            buf.put_slice(&rest[..n]);
            self.offset += n;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl AsyncWrite for Rewind {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        bufs: &[std::io::IoSlice<'_>],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, bufs)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }
}
