//! The local page a provider redirects the browser to after sign-in. It listens on each
//! registered `(port, path)` while a sign-in waits for it, multiplexing multiple paths on the
//! same port cleanly.

use std::{
    collections::HashMap,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use axum::{
    extract::{RawQuery, State},
    http::{StatusCode, Uri},
    response::{Html, IntoResponse, Response},
    routing::get,
    Router,
};
use tokio::{sync::watch, task::JoinSet};

use crate::state::AppState;

/// How often a port listener checks whether any path or sign-in still waits for it.
const IDLE_CHECK: Duration = Duration::from_secs(5);

struct PortListener {
    paths: HashMap<String, Instant>,
    stop: watch::Sender<bool>,
}

#[derive(Default)]
pub(crate) struct OAuthCallback {
    #[cfg(feature = "test-support")]
    port_override: Mutex<Option<u16>>,
    running: Mutex<HashMap<u16, PortListener>>,
    bind_lock: tokio::sync::Mutex<()>,
    tasks: tokio::sync::Mutex<JoinSet<()>>,
    shutting_down: AtomicBool,
}

impl OAuthCallback {
    #[cfg(feature = "test-support")]
    pub(crate) fn set_port_for_tests(&self, port: u16) {
        *self.port_override.lock().unwrap_or_else(|e| e.into_inner()) = Some(port);
    }

    pub(crate) async fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::Release);
        {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            for (_, listener) in running.drain() {
                let _ = listener.stop.send(true);
            }
        }
        let drain = async {
            let mut tasks = self.tasks.lock().await;
            while tasks.join_next().await.is_some() {}
        };
        if tokio::time::timeout(Duration::from_secs(5), drain)
            .await
            .is_err()
        {
            let mut tasks = self.tasks.lock().await;
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
        }
    }

    /// Listens on `port` and registers `path` until `lifetime` passes with no sign-in waiting.
    /// Multiple distinct paths on the same `port` share the bound socket cleanly. Returns false when
    /// the port is taken by another program, so the user pastes the redirect.
    pub(crate) async fn ensure_listening(
        &self,
        state: &AppState,
        port: u16,
        path: String,
        lifetime: Duration,
    ) -> bool {
        if self.shutting_down.load(Ordering::Acquire) {
            return false;
        }
        #[cfg(feature = "test-support")]
        let port = self
            .port_override
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or(port);
        let deadline = Instant::now() + lifetime;
        {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(listener) = running.get_mut(&port) {
                register_path(&mut listener.paths, path, deadline);
                return true;
            }
        }
        let _bind_guard = self.bind_lock.lock().await;
        if self.shutting_down.load(Ordering::Acquire) {
            return false;
        }
        {
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(listener) = running.get_mut(&port) {
                register_path(&mut listener.paths, path, deadline);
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
            let mut running = self.running.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(listener) = running.get_mut(&port) {
                // Another start for `port` won the bind race; attach our path to it.
                register_path(&mut listener.paths, path, deadline);
                return true;
            }
            let mut paths = HashMap::new();
            paths.insert(path, deadline);
            running.insert(port, PortListener { paths, stop });
        }
        let app = Router::new()
            .fallback(get(
                move |State(state): State<AppState>, uri: Uri, query: RawQuery| async move {
                    dispatch_callback(state, port, uri.path(), query).await
                },
            ))
            .with_state(state.clone());
        let mut tasks = self.tasks.lock().await;
        for listener in std::iter::once(v4).chain(v6) {
            let app = app.clone();
            let mut stopped = stopped.clone();
            tasks.spawn(async move {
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
        let pending_oauth = Arc::downgrade(&state.pending_oauth);
        let callback = Arc::downgrade(&state.oauth_callback);
        let mut stopped_watch = stopped;
        tasks.spawn(async move {
            loop {
                tokio::select! {
                    _ = stopped_watch.wait_for(|stop| *stop) => break,
                    _ = tokio::time::sleep(IDLE_CHECK) => {}
                }
                let (Some(pending_oauth), Some(callback)) =
                    (pending_oauth.upgrade(), callback.upgrade())
                else {
                    break;
                };
                let idle = pending_oauth.is_empty();
                let now = Instant::now();
                let mut running = callback
                    .running
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let expired = match running.get_mut(&port) {
                    None => true,
                    Some(listener) => {
                        listener.paths.retain(|_, deadline| now < *deadline);
                        idle || listener.paths.is_empty()
                    }
                };
                if expired {
                    if let Some(listener) = running.remove(&port) {
                        let _ = listener.stop.send(true);
                    }
                    break;
                }
            }
        });
        true
    }
}

fn register_path(paths: &mut HashMap<String, Instant>, path: String, deadline: Instant) {
    paths
        .entry(path)
        .and_modify(|existing| *existing = (*existing).max(deadline))
        .or_insert(deadline);
}

async fn dispatch_callback(
    state: AppState,
    port: u16,
    req_path: &str,
    query: RawQuery,
) -> Response {
    let active = {
        let now = Instant::now();
        let running = state
            .oauth_callback
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        running
            .get(&port)
            .and_then(|listener| listener.paths.get(req_path))
            .is_some_and(|deadline| now < *deadline)
    };
    if !active {
        return (StatusCode::NOT_FOUND, "Not found").into_response();
    }
    callback(state, query).await.into_response()
}

async fn callback(state: AppState, RawQuery(query): RawQuery) -> impl IntoResponse {
    let query = query.unwrap_or_default();
    let oauth_state = url::form_urlencoded::parse(query.as_bytes())
        .find(|(key, _)| key == "state")
        .map(|(_, value)| value.into_owned());
    let session_id = oauth_state
        .and_then(|oauth_state| state.pending_oauth.find_by_state(&oauth_state));
    let Some(session_id) = session_id else {
        return page(
            StatusCode::BAD_REQUEST,
            "This sign-in link has expired. Return to RushDino and start again.",
        );
    };
    match crate::provider_profiles::subscription_oauth::finish_oauth_sign_in(
        &state,
        &session_id,
        &query,
    )
    .await
    {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_map_keeps_distinct_port_and_path_slots() {
        let store = OAuthCallback::default();
        let (stop1, _rx1) = watch::channel(false);
        let (stop2, _rx2) = watch::channel(false);
        {
            let mut running = store.running.lock().unwrap_or_else(|e| e.into_inner());
            let mut paths1 = HashMap::new();
            register_path(
                &mut paths1,
                "/auth/callback".to_owned(),
                Instant::now() + Duration::from_secs(60),
            );
            // Register a second distinct path on the exact same port.
            register_path(
                &mut paths1,
                "/anthropic/callback".to_owned(),
                Instant::now() + Duration::from_secs(90),
            );
            running.insert(
                1455,
                PortListener {
                    paths: paths1,
                    stop: stop1,
                },
            );
            running.insert(
                1456,
                PortListener {
                    paths: HashMap::from([(
                        "/openrouter/callback".to_owned(),
                        Instant::now() + Duration::from_secs(60),
                    )]),
                    stop: stop2,
                },
            );
            assert_eq!(running.len(), 2);
            assert_eq!(running[&1455].paths.len(), 2);
            assert!(running[&1455].paths.contains_key("/auth/callback"));
            assert!(running[&1455].paths.contains_key("/anthropic/callback"));
            running.remove(&1455);
            assert!(running[&1456].paths.contains_key("/openrouter/callback"));
        }
    }
}
