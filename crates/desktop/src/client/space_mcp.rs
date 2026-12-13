//! Short-lived, read-only access to a verified desktop folder for an approved Codex task.
use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header::AUTHORIZATION},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
use tokio::{net::TcpListener, process::Command, sync::watch, task::JoinHandle};

use super::ApiClient;

const TOKEN_ENV: &str = "RUSHDINO_SPACE_MCP_TOKEN";
const MAX_ENTRIES: usize = 1000;

#[derive(Clone)]
struct BridgeState {
    api: ApiClient,
    space: String,
    root: std::path::PathBuf,
    cancellation: Arc<std::sync::atomic::AtomicBool>,
    token: Arc<str>,
    shutdown: watch::Receiver<bool>,
}

/// Aborting the server also cancels requests in progress when the local task finishes.
pub(super) struct Bridge {
    handle: JoinHandle<()>,
    shutdown: watch::Sender<bool>,
    state: BridgeState,
}

impl Bridge {
    pub(super) async fn ensure_available(&self) -> Result<(), String> {
        if self.state.available().await {
            Ok(())
        } else {
            Err("The linked folder is no longer available".into())
        }
    }

    pub(super) async fn wait_for_revocation(&self) -> String {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            if let Err(reason) = self.ensure_available().await {
                return reason;
            }
        }
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
        self.handle.abort();
    }
}

pub(super) async fn attach(
    api: ApiClient,
    space: String,
    command: &mut Command,
) -> Result<Bridge, String> {
    let cancellation = api.cancellation(&space);
    let root = api
        .verified_local_root(&space)
        .await
        .map_err(|_| "The Space is not linked and verified on this computer".to_owned())?;
    if cancellation.load(std::sync::atomic::Ordering::Acquire) {
        return Err("The linked folder is no longer available".to_owned());
    }
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|_| "Could not start the Space bridge".to_owned())?;
    let port = listener
        .local_addr()
        .map_err(|_| "Could not start the Space bridge".to_owned())?
        .port();
    let token = hex::encode(rand::random::<[u8; 32]>());
    let (shutdown, receiver) = watch::channel(false);
    let state = BridgeState {
        api,
        space,
        root,
        cancellation,
        token: Arc::from(token.as_str()),
        shutdown: receiver,
    };
    let router = Router::new()
        .route("/mcp", post(rpc))
        .layer(DefaultBodyLimit::max(64 * 1024))
        .with_state(state.clone());
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    command
        .arg("-c")
        .arg(format!(
            "mcp_servers.rushdino.url=\"http://127.0.0.1:{port}/mcp\""
        ))
        .arg("-c")
        .arg(format!(
            "mcp_servers.rushdino.bearer_token_env_var=\"{TOKEN_ENV}\""
        ))
        .env(TOKEN_ENV, token);
    Ok(Bridge {
        handle,
        shutdown,
        state,
    })
}

fn authorized(headers: &HeaderMap, token: &str) -> bool {
    let Some(value) = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Some(actual) = value.strip_prefix("Bearer ") else {
        return false;
    };
    if actual.len() != token.len() {
        return false;
    }
    actual
        .bytes()
        .zip(token.bytes())
        .fold(0u8, |diff, (a, b)| diff | (a ^ b))
        == 0
}

// Accept only normalized relative paths; don't expose environment or credential files.
fn safe_path(path: &str) -> bool {
    !super::local_spaces::local(path)
        && !path.is_empty()
        && path.len() <= 1024
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| {
            let lower = part.to_ascii_lowercase();
            !part.is_empty()
                && part != "."
                && part != ".."
                && !lower.starts_with(".env")
                && !matches!(
                    lower.as_str(),
                    ".git" | ".ssh" | ".aws" | ".rushdino" | "credentials.toml"
                )
        })
}

fn result(id: Value, value: Value) -> Response {
    Json(json!({"jsonrpc":"2.0", "id":id, "result":value})).into_response()
}
fn tool_result(id: Value, text: String, error: bool) -> Response {
    result(
        id,
        json!({"content":[{"type":"text", "text":text}], "isError":error}),
    )
}

async fn rpc(
    State(state): State<BridgeState>,
    headers: HeaderMap,
    Json(req): Json<Value>,
) -> Response {
    if !authorized(&headers, &state.token) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let mut shutdown = state.shutdown.clone();
    if *shutdown.borrow() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    tokio::select! {
        _ = shutdown.changed() => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        response = dispatch(state, req) => response,
    }
}

async fn dispatch(state: BridgeState, req: Value) -> Response {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    match req.get("method").and_then(Value::as_str).unwrap_or("") {
        "notifications/initialized" | "notifications/cancelled" => StatusCode::ACCEPTED.into_response(),
        "initialize" => result(id, json!({"protocolVersion":"2025-03-26", "capabilities":{"tools":{}}, "serverInfo":{"name":"rushdino-space", "version":env!("CARGO_PKG_VERSION")}})),
        "ping" => result(id, json!({})),
        "tools/list" => result(id, json!({"tools":[
            {"name":"space_tree", "description":"List paths in the approved linked desktop folder.", "inputSchema":{"type":"object", "properties":{}, "additionalProperties":false}},
            {"name":"space_read_file", "description":"Read a text file in the approved linked desktop folder by relative path.", "inputSchema":{"type":"object", "properties":{"path":{"type":"string"}}, "required":["path"], "additionalProperties":false}}
        ]})),
        "tools/call" => {
            if !state.available().await {
                return tool_result(id, "The linked folder is unavailable".into(), true);
            }
            let root = state.root.clone();
            let params = req["params"].clone();
            let outcome = tokio::task::spawn_blocking(move || call_tool(&root, &params))
                .await
                .unwrap_or_else(|_| Err("Could not access the linked folder".into()));
            // Discard even a successful disk result if the grant changed while it ran.
            if !state.available().await {
                return tool_result(id, "The linked folder is unavailable".into(), true);
            }
            match outcome {
                Ok(text) => tool_result(id, text, false),
                Err(message) => tool_result(id, message, true),
            }
        }
        _ => Json(json!({"jsonrpc":"2.0", "id":id, "error":{"code":-32601, "message":"Method not found"}})).into_response(),
    }
}

impl BridgeState {
    async fn available(&self) -> bool {
        use std::sync::atomic::Ordering;
        if self.cancellation.load(Ordering::Acquire) {
            return false;
        }
        let verified = self.api.verified_local_root(&self.space).await;
        !self.cancellation.load(Ordering::Acquire)
            && verified.ok().as_deref() == Some(self.root.as_path())
    }
}

fn call_tool(root: &std::path::Path, params: &Value) -> Result<String, String> {
    match params["name"].as_str().unwrap_or("") {
        "space_tree" => {
            let entries = super::local_disk::scan(root)
                .map_err(|_| "Could not read the linked folder".to_owned())?;
            let truncated = entries.len() > MAX_ENTRIES;
            let entries: Vec<_> = entries
                .into_iter()
                .take(MAX_ENTRIES)
                .filter_map(|entry| {
                    let path = entry["path"].as_str()?.strip_prefix("@local/")?;
                    safe_path(path)
                        .then(|| json!({"path": path, "directory": entry["kind"] == "folder"}))
                })
                .collect();
            Ok(json!({"entries": entries, "truncated": truncated}).to_string())
        }
        "space_read_file" => {
            let path = params["arguments"]["path"]
                .as_str()
                .filter(|p| safe_path(p))
                .ok_or("A safe relative path is required")?;
            let content = super::local_disk::read_for_bot(root, &format!("@local/{path}"))
                .map_err(|_| "Could not read the linked file".to_owned())?;
            Ok(json!({"path": path, "content": content}).to_string())
        }
        _ => Err("Unknown tool".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_are_safe() {
        for path in [
            "@local/file",
            "/absolute",
            "../secret",
            "a/../secret",
            "a\\b",
            ".env",
            ".git/config",
            "a//b",
        ] {
            assert!(!safe_path(path), "{path}");
        }
        assert!(safe_path("docs/readme.md"));
    }
    #[tokio::test]
    async fn bridge_reads_only_linked_desktop_files() {
        use axum::{body::to_bytes, routing::post};
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new().route("/api/spaces/:id/local", post(|| async { Json(json!({})) })),
            )
            .await
            .unwrap();
        });
        let api = ApiClient::new(format!("http://{addr}"), &"33".repeat(32)).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("bridge-test-")
            .tempdir()
            .unwrap();
        std::fs::write(dir.path().join("notes.txt"), "local content").unwrap();
        std::fs::write(dir.path().join(".env"), "private").unwrap();
        let space = uuid::Uuid::new_v4().to_string();
        api.link_local_space(&space, dir.path()).await.unwrap();
        let root = api.local_space_root(&space).unwrap();
        let cancellation = api.cancellation(&space);
        let (_tx, shutdown) = watch::channel(false);
        let state = BridgeState {
            api,
            space,
            root,
            cancellation,
            token: Arc::from("token"),
            shutdown,
        };
        let call = |name: &str, path: &str| json!({"id":1,"method":"tools/call","params":{"name":name,"arguments":{"path":path}}});
        let unauthenticated = rpc(
            State(state.clone()),
            HeaderMap::new(),
            Json(call("space_read_file", "notes.txt")),
        )
        .await;
        assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);
        let response = dispatch(state.clone(), call("space_read_file", "notes.txt")).await;
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains("local content"));
        let response = dispatch(state.clone(), call("space_read_file", ".env")).await;
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("private"));
        let response = dispatch(state.clone(), call("space_tree", "")).await;
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8_lossy(&body);
        assert!(body.contains("notes.txt"));
        assert!(!body.contains(".env"));
        state
            .cancellation
            .store(true, std::sync::atomic::Ordering::Release);
        let response = dispatch(state, call("space_read_file", "notes.txt")).await;
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("local content"));
        server.abort();
    }
    #[tokio::test]
    async fn revoked_grant_discards_results_without_server_file_fallback() {
        use axum::{body::to_bytes, http::StatusCode, routing::get};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let checks = Arc::new(AtomicUsize::new(0));
        let fallback = Arc::new(AtomicUsize::new(0));
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let check_count = checks.clone();
        let fallback_count = fallback.clone();
        let server = tokio::spawn(async move {
            let app = Router::new()
                .route(
                    "/api/spaces/:id/local",
                    post(move |Json(body): Json<Value>| {
                        let checks = check_count.clone();
                        async move {
                            if body["action"] == "check"
                                && checks.fetch_add(1, Ordering::SeqCst) > 0
                            {
                                (
                                    StatusCode::FORBIDDEN,
                                    Json(json!({"code":"local_link_forbidden","error":"revoked"})),
                                )
                            } else {
                                (StatusCode::OK, Json(json!({})))
                            }
                        }
                    }),
                )
                .route(
                    "/api/spaces/:id/file",
                    get(move || {
                        fallback_count.fetch_add(1, Ordering::SeqCst);
                        async { Json(json!({"content":"server secret"})) }
                    }),
                );
            axum::serve(listener, app).await.unwrap();
        });
        let api = ApiClient::new(format!("http://{addr}"), &"44".repeat(32)).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("bridge-revoked-")
            .tempdir()
            .unwrap();
        std::fs::write(dir.path().join("notes.txt"), "local secret").unwrap();
        let space = uuid::Uuid::new_v4().to_string();
        api.link_local_space(&space, dir.path()).await.unwrap();
        let (_tx, shutdown) = watch::channel(false);
        let state = BridgeState {
            root: api.local_space_root(&space).unwrap(),
            cancellation: api.cancellation(&space),
            api,
            space,
            token: Arc::from("token"),
            shutdown,
        };
        let request = json!({"id":1,"method":"tools/call","params":{"name":"space_read_file","arguments":{"path":"notes.txt"}}});
        // The first check succeeds; the post-read check is revoked.
        let response = dispatch(state.clone(), request.clone()).await;
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["result"]["isError"], true);
        assert!(!body.to_string().contains("local secret"));
        // A subsequent call fails before reading and must not fall back to server files.
        let response = dispatch(state.clone(), request).await;
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert!(!String::from_utf8_lossy(&body).contains("server secret"));
        assert_eq!(fallback.load(Ordering::SeqCst), 0);
        // Replacing a revoked grant without a local unlink also retires existing tasks.
        state
            .api
            .link_local_space(&state.space, dir.path())
            .await
            .unwrap();
        assert!(state.cancellation.load(Ordering::Acquire));
        assert!(!state.api.cancellation(&state.space).load(Ordering::Acquire));
        server.abort();
    }
}
