//! Server process lifecycle: TCP binding, Axum serving, and graceful signal shutdown.
use std::future::IntoFuture;

use rushdino_common::{AppError, Result};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::{
    constants::GRACEFUL_SHUTDOWN_TIMEOUT,
    http::build_router,
    runtime::{start_dreamer, start_routines, start_tasks},
    state::AppState,
};

/// Starts the HTTP/SSE server on `config.host:config.port` until Ctrl-C or SIGTERM.
pub async fn run_server(api_secret: Option<String>) -> Result<()> {
    let state = AppState::from_disk(api_secret).await?;
    serve(state).await
}

/// Starts the server in dev mode: auto-resets SQLite on migration conflict,
/// and clears the database upfront when `fresh` is true.
pub async fn run_dev(api_secret: Option<String>, fresh: bool) -> Result<()> {
    let state = AppState::from_disk_dev(api_secret, fresh).await?;
    serve(state).await
}

async fn serve(state: AppState) -> Result<()> {
    let config = state.providers.config();
    let status = state.providers.status();
    let addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&addr)
        .await
        .map_err(|e| AppError::Agent(format!("failed to bind {addr}: {e}")))?;

    tracing::info!(
        addr = %addr,
        chat_ready = status.chat_ready,
        provider = status.provider_label.as_deref().unwrap_or("unavailable"),
        "RushDino server listening"
    );

    start_dreamer(state.clone());
    start_routines(state.clone());
    start_tasks(state.clone());

    let shutdown = state.shutdown.clone();
    let app = build_router(state);
    let server = axum::serve(listener, app)
        .with_graceful_shutdown(wait_and_cancel(shutdown.clone()))
        .into_future();
    tokio::pin!(server);

    tokio::select! {
        res = &mut server => {
            res.map_err(|e| AppError::Agent(format!("server error: {e}")))
        }
        () = shutdown.cancelled() => {
            match tokio::time::timeout(GRACEFUL_SHUTDOWN_TIMEOUT, &mut server).await {
                Ok(res) => res.map_err(|e| AppError::Agent(format!("server error: {e}"))),
                Err(_) => {
                    tracing::warn!("graceful shutdown timed out; closing remaining connections");
                    Ok(())
                }
            }
        }
    }
}

async fn wait_and_cancel(shutdown: CancellationToken) {
    shutdown_signal().await;
    shutdown.cancel();
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = term.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
