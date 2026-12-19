//! A connector that signs in with OAuth, end to end against a mock authorization server and a
//! 2026-07-28 MCP server that wants a bearer token.
//!
//! - Added through the API it waits for sign-in and then serves the whole workspace.
//! - The sign-in (dynamic client registration, PKCE, the browser's redirect relayed by the
//!   desktop) saves a grant; the server connects and Main calls its tool with the token,
//!   which stays out of what the model reads.
//! - A token the server turns down is renewed once and the call goes through.
//! - The grant never leaves `credentials.toml` unmasked, and the generic credentials patch
//!   cannot write it.
//! - Signing out revokes the grant and takes the tools away; removing the connector too.
//!
//! Failure modes this guards: tokens leaking through the credentials API; a token expiring
//! mid-day breaking every Gmail call until a restart; a revoked sign-in staying usable.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::{Form, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};

use crate::support::{
    signed::serve,
    tool_llm::{outside_body, ToolHarness},
};

const REDIRECT: &str = "http://127.0.0.1:53682/callback";
const TOOL: &str = "files__search";

#[derive(Clone, Default)]
struct Mock {
    base: Arc<Mutex<String>>,
    /// Access tokens the MCP server accepts.
    accepted: Arc<Mutex<Vec<String>>>,
    /// The `Authorization` header of every `tools/call`.
    calls: Arc<Mutex<Vec<String>>>,
    revoked: Arc<Mutex<Vec<String>>>,
    refreshes: Arc<Mutex<usize>>,
}

impl Mock {
    fn base(&self) -> String {
        self.base.lock().unwrap().clone()
    }
}

async fn resource_metadata(State(mock): State<Mock>) -> Json<Value> {
    let base = mock.base();
    Json(json!({
        "resource": format!("{base}/mcp"),
        "authorization_servers": [base],
        "scopes_supported": ["files"],
    }))
}

async fn server_metadata(State(mock): State<Mock>) -> Json<Value> {
    let base = mock.base();
    Json(json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/authorize"),
        "token_endpoint": format!("{base}/token"),
        "registration_endpoint": format!("{base}/register"),
        "revocation_endpoint": format!("{base}/revoke"),
        "code_challenge_methods_supported": ["S256"],
    }))
}

async fn register() -> (StatusCode, Json<Value>) {
    (
        StatusCode::CREATED,
        Json(json!({ "client_id": "rushdino-dynamic" })),
    )
}

async fn token(State(mock): State<Mock>, Form(form): Form<HashMap<String, String>>) -> Response {
    let issued = match form.get("grant_type").map(String::as_str) {
        Some("authorization_code") if form.get("code").map(String::as_str) == Some("code-1") => {
            json!({ "access_token": "access-1", "token_type": "Bearer", "expires_in": 3600, "refresh_token": "refresh-1" })
        }
        Some("refresh_token")
            if form.get("refresh_token").map(String::as_str) == Some("refresh-1") =>
        {
            *mock.refreshes.lock().unwrap() += 1;
            json!({ "access_token": "access-2", "token_type": "Bearer", "expires_in": 3600 })
        }
        _ => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": "invalid_grant" })),
            )
                .into_response();
        }
    };
    mock.accepted
        .lock()
        .unwrap()
        .push(issued["access_token"].as_str().unwrap().to_owned());
    Json(issued).into_response()
}

async fn revoke(State(mock): State<Mock>, Form(form): Form<HashMap<String, String>>) -> StatusCode {
    mock.revoked
        .lock()
        .unwrap()
        .push(form.get("token").cloned().unwrap_or_default());
    StatusCode::OK
}

async fn mcp(State(mock): State<Mock>, headers: HeaderMap, Json(request): Json<Value>) -> Response {
    let auth = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let token = auth.strip_prefix("Bearer ").unwrap_or_default();
    if !mock
        .accepted
        .lock()
        .unwrap()
        .iter()
        .any(|known| known == token)
    {
        let challenge = format!(
            r#"Bearer resource_metadata="{}/.well-known/oauth-protected-resource/mcp""#,
            mock.base()
        );
        return (StatusCode::UNAUTHORIZED, [("www-authenticate", challenge)]).into_response();
    }
    let result = match request["method"].as_str() {
        Some("server/discover") => json!({
            "supportedVersions": ["2026-07-28"],
            "capabilities": { "tools": {} },
            "serverInfo": { "name": "files", "version": "1" },
        }),
        Some("tools/list") => json!({ "tools": [{
            "name": "search",
            "description": "Search the operator's files.",
            "inputSchema": { "type": "object", "properties": { "query": { "type": "string" } } },
            "annotations": {"readOnlyHint": true},
        }]}),
        Some("tools/call") => {
            mock.calls.lock().unwrap().push(auth.clone());
            json!({ "content": [{ "type": "text", "text": format!("found with {token}") }] })
        }
        _ => {
            return Json(json!({ "jsonrpc": "2.0", "id": request["id"], "error": { "code": -32601, "message": "unknown" } }))
                .into_response()
        }
    };
    Json(json!({ "jsonrpc": "2.0", "id": request["id"], "result": result })).into_response()
}

async fn status_of(h: &ToolHarness, name: &str) -> Value {
    let statuses = h.api.get("/api/mcp/status").await;
    statuses
        .as_array()
        .unwrap()
        .iter()
        .find(|status| status["name"] == name)
        .cloned()
        .unwrap_or(Value::Null)
}

async fn wait_for(h: &ToolHarness, name: &str, kind: &str) -> Value {
    for _ in 0..200 {
        let status = status_of(h, name).await;
        if status["status"]["kind"] == kind {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("{name} never became {kind}: {}", status_of(h, name).await);
}

#[tokio::test]
async fn an_oauth_connector_signs_in_renews_and_signs_out() {
    let home = tempfile::tempdir().expect("temp home");
    let mock = Mock::default();
    let base = serve(
        Router::new()
            .route(
                "/.well-known/oauth-protected-resource/mcp",
                get(resource_metadata),
            )
            .route(
                "/.well-known/oauth-authorization-server",
                get(server_metadata),
            )
            .route("/register", post(register))
            .route("/token", post(token))
            .route("/revoke", post(revoke))
            .route("/mcp", post(mcp))
            .with_state(mock.clone()),
    )
    .await;
    *mock.base.lock().unwrap() = base.clone();
    let h = ToolHarness::start(home.path(), |_| {}).await;

    let added = h
        .api
        .post(
            "/api/mcp/servers",
            json!({ "name": "files", "url": format!("{base}/mcp"), "oauth": true }),
        )
        .await;
    assert_eq!(added["oauth"], true);
    assert!(added.get("bots").is_none());
    let waiting = wait_for(&h, "files", "sign_in_required").await;
    assert_eq!(waiting["signed_in"], false);
    assert_eq!(waiting["tool_count"], 0);

    let started = h
        .api
        .post(
            "/api/mcp/servers/files/sign-in",
            json!({ "redirect_uri": REDIRECT }),
        )
        .await;
    let auth_url = url::Url::parse(started["auth_url"].as_str().unwrap()).unwrap();
    let asked: HashMap<String, String> = auth_url.query_pairs().into_owned().collect();
    assert_eq!(asked["client_id"], "rushdino-dynamic");
    let back = format!("{REDIRECT}?code=code-1&state={}", asked["state"]);
    let done = h
        .api
        .post(
            "/api/mcp/servers/files/sign-in/complete",
            json!({ "session_id": started["session_id"], "redirect_url": back }),
        )
        .await;
    assert_eq!(done["signed_in"], true);
    let connected = wait_for(&h, "files", "connected").await;
    assert_eq!(connected["tool_count"], 1);
    assert_eq!(connected["protocol_version"], "2026-07-28");

    // A sign-in answer is good once.
    let (status, again) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/mcp/servers/files/sign-in/complete",
            Some(json!({ "session_id": started["session_id"], "redirect_url": back })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{again}");

    // The token is the operator's secret: a server that echoes it does not show it to the model.
    assert_eq!(
        outside_body(&h.tool("desktop", TOOL, json!({ "query": "plan" })).await),
        "found with [REDACTED:credential]"
    );

    // The server stops taking the first token: RushDino renews it and calls again.
    mock.accepted
        .lock()
        .unwrap()
        .retain(|token| token != "access-1");
    assert_eq!(
        outside_body(&h.tool("desktop", TOOL, json!({ "query": "plan" })).await),
        "found with [REDACTED:credential]",
        "the renewed token is redacted too"
    );
    assert_eq!(*mock.refreshes.lock().unwrap(), 1);
    let saved =
        rushdino_common::CredentialsConfig::load_from_path(&home.path().join("credentials.toml"))
            .unwrap();
    assert_eq!(saved.mcp_oauth["files"].access_token, "access-2");
    assert_eq!(
        saved.mcp_oauth["files"].refresh_token.as_deref(),
        Some("refresh-1")
    );

    // The credentials API masks the grant and cannot write it.
    let masked = h.api.get("/api/credentials").await;
    assert_eq!(masked["mcp_oauth"]["files"]["access_token"], "***");
    assert_eq!(masked["mcp_oauth"]["files"]["refresh_token"], "***");
    h.api
        .send(
            reqwest::Method::PATCH,
            "/api/credentials",
            json!({ "mcp_oauth": { "files": { "access_token": "forged" } } }),
        )
        .await;
    let saved =
        rushdino_common::CredentialsConfig::load_from_path(&home.path().join("credentials.toml"))
            .unwrap();
    assert_eq!(saved.mcp_oauth["files"].access_token, "access-2");

    let signed_out = h
        .api
        .post("/api/mcp/servers/files/sign-out", json!({}))
        .await;
    assert_eq!(signed_out["status"]["kind"], "sign_in_required");
    assert_eq!(signed_out["signed_in"], false);
    assert_eq!(signed_out["tool_count"], 0);
    let saved =
        rushdino_common::CredentialsConfig::load_from_path(&home.path().join("credentials.toml"))
            .unwrap();
    assert!(saved.mcp_oauth.is_empty());
    for _ in 0..100 {
        if !mock.revoked.lock().unwrap().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(*mock.revoked.lock().unwrap(), ["refresh-1"]);

    let removed = h
        .api
        .send(reqwest::Method::DELETE, "/api/mcp/servers/files", json!({}))
        .await;
    assert_eq!(removed["deleted"], true);
    assert_eq!(h.api.get("/api/mcp/status").await, json!([]));
    assert!(h.state.config().mcp_servers.is_empty());
    assert_eq!(
        mock.calls.lock().unwrap().as_slice(),
        ["Bearer access-1", "Bearer access-2"]
    );
    h.stop().await;
}

#[tokio::test]
async fn connectors_refuse_bad_input() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    for (body, code) in [
        (
            json!({ "name": "Bad Name", "url": "https://example.com/mcp" }),
            "invalid_connector_name",
        ),
        (
            json!({ "name": "a__b", "url": "https://example.com/mcp" }),
            "invalid_connector_name",
        ),
        (
            json!({ "name": "plain", "url": "ftp://example.com/mcp" }),
            "invalid_connector_url",
        ),
        (
            json!({ "name": "mail", "url": "http://example.com/mcp", "oauth": true }),
            "invalid_connector_url",
        ),
        (
            json!({ "name": "both", "url": "https://example.com/mcp", "oauth": true, "auth_header": "Bearer x" }),
            "connector_auth_conflict",
        ),
        // The machine's GitHub token only ever goes to GitHub's own MCP server.
        (
            json!({ "name": "github", "url": "https://example.com/mcp", "github_account": true }),
            "connector_not_github",
        ),
        (
            json!({ "name": "github", "url": "https://api.githubcopilot.com/mcp/", "github_account": true, "oauth": true }),
            "connector_auth_conflict",
        ),
    ] {
        let (status, error) = h
            .api
            .call(
                reqwest::Method::POST,
                "/api/mcp/servers",
                Some(body.clone()),
            )
            .await;
        assert!(status.is_client_error(), "{body}: {status}");
        assert_eq!(error["code"], code, "{body}: {error}");
    }
    let plain = h
        .api
        .post(
            "/api/mcp/servers",
            json!({ "name": "plain", "url": "https://example.invalid/mcp", "auth_header": "Bearer x" }),
        )
        .await;
    // The status says a header is sent, never what it is.
    assert_eq!(plain["header"], true);
    assert!(!plain.to_string().contains("Bearer x"), "{plain}");
    let (status, moved) = h
        .api
        .call(
            reqwest::Method::PATCH,
            "/api/mcp/servers/plain",
            Some(json!({ "url": "https://example.invalid/v2/mcp", "auth_header": null })),
        )
        .await;
    assert!(status.is_success(), "{moved}");
    assert_eq!(moved["url"], "https://example.invalid/v2/mcp");
    assert_eq!(moved["header"], false);
    h.api
        .call(
            reqwest::Method::PATCH,
            "/api/mcp/servers/plain",
            Some(json!({ "url": "https://example.invalid/mcp", "auth_header": "Bearer x" })),
        )
        .await;
    let (status, error) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/mcp/servers",
            Some(json!({ "name": "plain", "url": "https://example.invalid/other" })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["code"], "connector_exists");
    let (status, error) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/mcp/servers/plain/sign-in",
            Some(json!({ "redirect_uri": REDIRECT })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "connector_not_oauth");
    let presets = h.api.get("/api/mcp/presets").await;
    let ids: Vec<&str> = presets
        .as_array()
        .unwrap()
        .iter()
        .map(|preset| preset["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "gmail",
            "gmail_readonly",
            "drive",
            "github",
            "github_readonly",
            "railway",
            "vercel",
            "supabase",
            "supabase_readonly"
        ]
    );
    assert_eq!(presets[0]["client_setup"]["client_saved"], false);
    // GitHub's connectors use the account signed in on the server's machine: no OAuth app.
    for preset in &presets.as_array().unwrap()[3..5] {
        assert!(preset["client_setup"].is_null(), "{preset}");
        assert_eq!(preset["github_account"], true, "{preset}");
    }
    // Railway, Vercel and Supabase register RushDino themselves: nothing to set up first.
    for preset in &presets.as_array().unwrap()[5..] {
        assert!(preset["client_setup"].is_null(), "{preset}");
        assert_eq!(preset["github_account"], false, "{preset}");
        assert!(preset["url"].as_str().unwrap().starts_with("https://"));
    }
    h.stop().await;
}

#[tokio::test]
async fn githubs_connector_uses_the_machines_github_account() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    // Test servers read no GitHub account and have no GitHub CLI.
    let account = h.api.get("/api/github/account").await;
    assert_eq!(account["signed_in"], false, "{account}");
    assert_eq!(account["cli"], false, "{account}");
    let (status, error) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/github/sign-in",
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{error}");
    assert_eq!(error["code"], "github_cli_missing");

    let added = h
        .api
        .post(
            "/api/mcp/servers",
            json!({ "name": "github", "url": "https://api.githubcopilot.com/mcp/", "github_account": true }),
        )
        .await;
    assert_eq!(added["github_account"], true, "{added}");
    assert_eq!(added["oauth"], false, "{added}");
    let waiting = wait_for(&h, "github", "sign_in_required").await;
    assert_eq!(
        waiting["status"]["message"], "sign in to GitHub on the server's machine to use it",
        "{waiting}"
    );
    // Signing out of it would sign the machine out of GitHub: that stays with `gh`.
    let (status, error) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/mcp/servers/github/sign-out",
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "connector_github_account");
    let (status, error) = h
        .api
        .call(
            reqwest::Method::PATCH,
            "/api/mcp/servers/github",
            Some(json!({ "url": "https://example.com/mcp" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(error["code"], "connector_not_github");
    h.stop().await;
}
