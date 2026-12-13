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
    root: std::path::PathBuf,
    cancellation: Arc<std::sync::atomic::AtomicBool>,
    command: &mut Command,
) -> Result<Bridge, String> {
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
        .with_state(state);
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
    Ok(Bridge { handle, shutdown })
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
            let params = &req["params"];
            if state.cancellation.load(std::sync::atomic::Ordering::Acquire)
                || state.api.local_space_root(&state.space).ok().as_deref() != Some(state.root.as_path())
            {
                return tool_result(id, "The linked folder is unavailable".into(), true);
            }
            let root = state.root.clone();
            let params = params.clone();
            let response_id = id.clone();
            let response = tokio::task::spawn_blocking(move || {
            let id = response_id;
            match params["name"].as_str().unwrap_or("") {
                "space_tree" => match super::local_disk::scan(&root) {
                    Ok(entries) => {
                        let truncated = entries.len() > MAX_ENTRIES;
                        let entries: Vec<_> = entries.into_iter().take(MAX_ENTRIES).map(|e| {
                            json!({"path": e["path"].as_str().unwrap_or("").trim_start_matches("@local/"), "directory": e["kind"] == "folder"})
                        }).collect();
                        tool_result(id.clone(), json!({"entries":entries, "truncated":truncated}).to_string(), false)
                    }
                    Err(_) => tool_result(id.clone(), "Could not read the linked folder".into(), true),
                },
                "space_read_file" => {
                    let Some(path) = params["arguments"]["path"].as_str().filter(|p| safe_path(p)) else {
                        return tool_result(id, "A safe relative path is required".into(), true);
                    };
                    match super::local_disk::read_for_bot(&root, &format!("@local/{path}")) {
                        Ok(content) => tool_result(id.clone(), json!({"path":path, "content":content}).to_string(), false),
                        Err(_) => tool_result(id.clone(), "Could not read the linked file".into(), true),
                    }
                }
                _ => tool_result(id.clone(), "Unknown tool".into(), true),
            }
            }).await.unwrap_or_else(|_| tool_result(id.clone(), "Could not access the linked folder".into(), true));
            if state.cancellation.load(std::sync::atomic::Ordering::Acquire)
                || state.api.local_space_root(&state.space).ok().as_deref() != Some(state.root.as_path())
            {
                return tool_result(id, "The linked folder is unavailable".into(), true);
            }
            response
        }
        _ => Json(json!({"jsonrpc":"2.0", "id":id, "error":{"code":-32601, "message":"Method not found"}})).into_response(),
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
}
