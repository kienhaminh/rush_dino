//! Short-lived, read-only access to one server Space for an approved local Codex task.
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
const MAX_CONTENT: usize = 128 * 1024;
const MAX_ENTRIES: usize = 1000;

#[derive(Clone)]
struct BridgeState {
    api: ApiClient,
    space: String,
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

fn clipped(s: &str, max: usize) -> (&str, bool) {
    if s.len() <= max {
        return (s, false);
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    (&s[..end], true)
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
            {"name":"space_tree", "description":"List paths in the approved server Space.", "inputSchema":{"type":"object", "properties":{}, "additionalProperties":false}},
            {"name":"space_read_file", "description":"Read a text file in the approved server Space by relative path.", "inputSchema":{"type":"object", "properties":{"path":{"type":"string"}}, "required":["path"], "additionalProperties":false}}
        ]})),
        "tools/call" => {
            let params = &req["params"];
            match params["name"].as_str().unwrap_or("") {
                "space_tree" => match state.api.space_tree(&state.space).await {
                    Ok(tree) => {
                        let entries: Vec<_> = tree.entries.iter().filter(|e| safe_path(&e.path)).take(MAX_ENTRIES)
                            .map(|e| json!({"path":e.path, "directory":e.is_folder()})).collect();
                        let truncated = tree.truncated || tree.entries.len() > MAX_ENTRIES;
                        tool_result(id, json!({"entries":entries, "truncated":truncated}).to_string(), false)
                    }
                    Err(_) => tool_result(id, "Could not read the Space tree".into(), true),
                },
                "space_read_file" => {
                    let Some(path) = params["arguments"]["path"].as_str().filter(|p| safe_path(p)) else {
                        return tool_result(id, "A safe relative path is required".into(), true);
                    };
                    match state.api.space_read_file(&state.space, path).await {
                        Ok(file) if !file.file.binary => {
                            let (text, clipped) = clipped(file.file.content.as_deref().unwrap_or(""), MAX_CONTENT);
                            tool_result(id, json!({"path":path, "content":text, "truncated":clipped || file.file.truncated}).to_string(), false)
                        }
                        Ok(_) => tool_result(id, "Binary files are not available".into(), true),
                        Err(_) => tool_result(id, "Could not read the Space file".into(), true),
                    }
                }
                _ => tool_result(id, "Unknown tool".into(), true),
            }
        }
        _ => Json(json!({"jsonrpc":"2.0", "id":id, "error":{"code":-32601, "message":"Method not found"}})).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;

    #[test]
    fn paths_and_utf8_limits_are_safe() {
        for path in [
            "@local",
            "@local/file.md",
            "/absolute",
            "../secret",
            "a/../secret",
            "a\\b",
            "C:/secret",
            ".env.local",
            ".git/config",
            "a//b",
            "a\nb",
        ] {
            assert!(!safe_path(path), "{path}");
        }
        assert!(safe_path("docs/readme.md"));
        assert_eq!(clipped("ađb", 2), ("a", true));
    }

    #[tokio::test]
    async fn bridge_authenticates_scopes_reads_and_stops() {
        let api_listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let api_addr = api_listener.local_addr().unwrap();
        let api_server = tokio::spawn(async move {
            let app = Router::new()
                .route("/api/spaces/space-1/tree", get(|| async { Json(json!({"entries":[{"path":"docs/a.md", "kind":"doc"}, {"path":".env", "kind":"text"}]})) }))
                .route("/api/spaces/space-1/file", get(|| async { Json(json!({"kind":"doc", "file":{"path":"docs/a.md", "content":"hello"}})) }));
            axum::serve(api_listener, app).await.unwrap();
        });
        let api = ApiClient::new(format!("http://{api_addr}"), &"11".repeat(32)).unwrap();
        let mut command = Command::new("codex");
        let bridge = attach(api, "space-1".into(), &mut command).await.unwrap();
        let std_command = command.as_std();
        let args: Vec<_> = std_command
            .get_args()
            .map(|x| x.to_string_lossy().into_owned())
            .collect();
        let url = args
            .iter()
            .find_map(|arg| {
                arg.strip_prefix("mcp_servers.rushdino.url=\"")
                    .and_then(|s| s.strip_suffix('"'))
            })
            .unwrap();
        let token = std_command
            .get_envs()
            .find_map(|(key, value)| {
                (key == TOKEN_ENV).then(|| value.unwrap().to_string_lossy().into_owned())
            })
            .unwrap();
        let http = reqwest::Client::new();
        let request = json!({"jsonrpc":"2.0", "id":1, "method":"tools/call", "params":{"name":"space_tree", "arguments":{}}});
        assert_eq!(
            http.post(url).json(&request).send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        let response: Value = http
            .post(url)
            .bearer_auth(&token)
            .json(&request)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let text = response["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("docs/a.md"));
        assert!(!text.contains(".env"));
        let read = json!({"jsonrpc":"2.0", "id":2, "method":"tools/call", "params":{"name":"space_read_file", "arguments":{"path":"docs/a.md"}}});
        let response: Value = http
            .post(url)
            .bearer_auth(&token)
            .json(&read)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert!(response.to_string().contains("hello"));
        let invalid = json!({"jsonrpc":"2.0", "id":3, "method":"tools/call", "params":{"name":"space_read_file", "arguments":{"path":"../outside"}}});
        let response: Value = http
            .post(url)
            .bearer_auth(&token)
            .json(&invalid)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(response["result"]["isError"], true);
        drop(bridge);
        assert!(
            http.post(url)
                .bearer_auth(&token)
                .json(&request)
                .send()
                .await
                .map_or(true, |r| r.status() == StatusCode::SERVICE_UNAVAILABLE)
        );
        api_server.abort();
    }
}
