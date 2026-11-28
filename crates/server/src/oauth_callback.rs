//! The local page a provider redirects the browser to after sign-in. It listens only while a
//! sign-in waits for it, so the user need not copy the redirect address back by hand.

use std::{
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Mutex,
    time::{Duration, Instant},
};

use axum::{
    extract::{RawQuery, State},
    http::StatusCode,
    response::{Html, IntoResponse},
    routing::get,
    Router,
};
use tokio::sync::watch;

use crate::state::AppState;

/// How often the listener checks whether any sign-in still waits for it.
const IDLE_CHECK: Duration = Duration::from_secs(5);

struct Running {
    port: u16,
    path: String,
    deadline: Instant,
    stop: watch::Sender<bool>,
}

#[derive(Default)]
pub(crate) struct OAuthCallback {
    port_override: Mutex<Option<u16>>,
    running: Mutex<Option<Running>>,
}

impl OAuthCallback {
    pub(crate) fn set_port_for_tests(&self, port: u16) {
        *self.port_override.lock().unwrap() = Some(port);
    }

    /// Listens on `port` and `path` until `lifetime` passes with no sign-in waiting. Returns
    /// false when the port is taken by another program, so the user pastes the redirect.
    pub(crate) async fn ensure_listening(
        &self,
        state: &AppState,
        port: u16,
        path: String,
        lifetime: Duration,
    ) -> bool {
        let port = self.port_override.lock().unwrap().unwrap_or(port);
        let deadline = Instant::now() + lifetime;
        if let Some(running) = self.running.lock().unwrap().as_mut() {
            if running.port == port && running.path == path {
                running.deadline = running.deadline.max(deadline);
                return true;
            }
        }
        let Ok(v4) =
            tokio::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port))).await
        else {
            return false;
        };
        // Browsers may try `localhost` over IPv6 first; IPv4 alone still works.
        let v6 = tokio::net::TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port)))
            .await
            .ok();
        let (stop, stopped) = watch::channel(false);
        {
            let mut running = self.running.lock().unwrap();
            if running.is_some() {
                // Another start won the race and already listens.
                return true;
            }
            *running = Some(Running {
                port,
                path: path.clone(),
                deadline,
                stop,
            });
        }
        let app = Router::new()
            .route(&path, get(callback))
            .with_state(state.clone());
        for listener in std::iter::once(v4).chain(v6) {
            let app = app.clone();
            let mut stopped = stopped.clone();
            tokio::spawn(async move {
                let shutdown = async move {
                    let _ = stopped.wait_for(|stop| *stop).await;
                };
                if let Err(error) = axum::serve(listener, app)
                    .with_graceful_shutdown(shutdown)
                    .await
                {
                    tracing::warn!(%error, "sign-in callback listener failed");
                }
            });
        }
        let state = state.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(IDLE_CHECK).await;
                let idle = state.pending_oauth.is_empty().await;
                let mut running = state.oauth_callback.running.lock().unwrap();
                let expired = running
                    .as_ref()
                    .is_none_or(|running| idle || Instant::now() >= running.deadline);
                if expired {
                    if let Some(running) = running.take() {
                        let _ = running.stop.send(true);
                    }
                    break;
                }
            }
        });
        true
    }
}

async fn callback(State(state): State<AppState>, RawQuery(query): RawQuery) -> impl IntoResponse {
    let query = query.unwrap_or_default();
    let oauth_state = url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == "state")
        .map(|(_, value)| value.into_owned());
    let session_id = match oauth_state {
        Some(oauth_state) => state.pending_oauth.find_by_state(&oauth_state).await,
        None => None,
    };
    let Some(session_id) = session_id else {
        return page(
            StatusCode::BAD_REQUEST,
            "This sign-in link has expired. Return to RushDino and start again.",
        );
    };
    match crate::provider_profiles::finish_oauth_sign_in(&state, &session_id, &query).await {
        Ok(()) => page(
            StatusCode::OK,
            "Signed in to RushDino. You can close this tab.",
        ),
        Err(_) => page(
            StatusCode::BAD_REQUEST,
            "Sign-in didn't finish. Return to RushDino and try again.",
        ),
    }
}

fn page(status: StatusCode, message: &str) -> (StatusCode, Html<String>) {
    (
        status,
        Html(format!(
            "<!doctype html><meta charset=\"utf-8\"><title>RushDino</title>\
             <body style=\"font:15px system-ui;margin:48px\"><p>{message}</p></body>"
        )),
    )
}
