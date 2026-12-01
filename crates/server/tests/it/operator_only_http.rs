//! Operator-only HTTP boundary and in-process backend tool execution without caller tokens.
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use serde_json::json;
use tower::ServiceExt;

use rushdino_agent::runtime_context::{with_tool_execution_context, ToolExecutionContext};

use crate::support::{
    build_test_app_with_state, mock_provider::{setup_with_state, Mock},
    tool_llm::ToolHarness,
};

const FAKE_CALLER_TOKEN: &str = "rdct_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_api_rejects_caller_tokens_browser_sessions_and_removed_routes_while_in_process_tools_work() {
    let home = tempfile::tempdir().expect("home");
    let (api, state) = setup_with_state(home.path(), Mock::new("ok".into())).await;
    let client = reqwest::Client::new();

    // 1. Both fake caller tokens and unauthenticated requests are refused with 401 on HTTP API routes.
    for (method, path) in [
        (reqwest::Method::GET, "/api/sessions"),
        (reqwest::Method::GET, "/api/tasks"),
        (reqwest::Method::GET, "/api/system/capabilities"),
        (reqwest::Method::POST, "/api/chat"),
        (reqwest::Method::POST, "/api/runs"),
        (reqwest::Method::POST, "/api/search/memory"),
    ] {
        let resp = client
            .request(method.clone(), format!("{}{path}", api.base))
            .header("x-rushdino-caller-token", FAKE_CALLER_TOKEN)
            .header("content-type", "application/json")
            .body("{}")
            .send()
            .await
            .expect("request");
        assert_eq!(
            resp.status(),
            reqwest::StatusCode::UNAUTHORIZED,
            "{method} {path} must reject caller tokens"
        );
    }

    // 1b. A browser session credential is not an operator credential: no web listener admits it.
    for (name, value) in [
        ("x-rushdino-session", "rdbs2.9999999999.0123456789abcdef0123456789abcdef.00"),
        ("sec-websocket-protocol", "rushdino-session.rdbs2.9999999999.00.00"),
    ] {
        let resp = client
            .get(format!("{}/api/sessions", api.base))
            .header(name, value)
            .send()
            .await
            .expect("request");
        assert_eq!(resp.status(), reqwest::StatusCode::UNAUTHORIZED, "{name}");
    }

    // 2. Removed loopback endpoints return 404 even with operator HMAC auth.
    for (method, path, body) in [
        (
            reqwest::Method::POST,
            "/api/agents/main/handoff",
            Some(json!({"to": "main", "message": "x"})),
        ),
        (
            reqwest::Method::POST,
            "/api/agent-tools/memory",
            Some(json!({"args": {"query": "x"}})),
        ),
        (reqwest::Method::POST, "/api/web/launch-tokens", Some(json!({}))),
        (
            reqwest::Method::POST,
            "/api/web/launch-tokens/redeem",
            Some(json!({"token": "rdlt_x"})),
        ),
    ] {
        let (status, _) = api.call(method.clone(), path, body).await;
        assert_eq!(status, reqwest::StatusCode::NOT_FOUND, "{method} {path}");
    }

    // 3. Operator HMAC keeps working on operator routes.
    for path in ["/api/sessions", "/api/tasks", "/api/system/capabilities"] {
        let (status, _) = api.call(reqwest::Method::GET, path, None).await;
        assert_eq!(status, reqwest::StatusCode::OK, "HMAC GET {path}");
    }
    let (status, _) = api
        .call(
            reqwest::Method::POST,
            "/api/search/memory",
            Some(json!({"args": {"query": "nonexistent"}})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::OK, "HMAC POST /api/search/memory");

    // 4. In-process tools run via ToolExecutionContext with no HTTP token.
    let engine = state.engine().expect("engine");
    let ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        conversation_id: Some("desktop".to_owned()),
        run_id: Some("run-inproc-1".to_owned()),
        ..Default::default()
    };
    let registry = engine.tool_registry();

    let created = with_tool_execution_context(
        ctx.clone(),
        registry.get("team_tasks").expect("team_tasks").execute(json!({
            "action": "create",
            "title": "In-process board task"
        })),
    )
    .await
    .expect("team_tasks create");
    assert!(created.contains("In-process board task"), "{created}");

    let recalled = with_tool_execution_context(
        ctx.clone(),
        registry.get("memory").expect("memory").execute(json!({
            "action": "search_memory",
            "query": "nonexistent"
        })),
    )
    .await
    .expect("memory search");
    assert!(recalled.contains("memory"), "{recalled}");

    let caps = with_tool_execution_context(
        ctx.clone(),
        registry.get("capabilities").expect("capabilities").execute(json!({})),
    )
    .await
    .expect("capabilities");
    assert!(caps.contains("localClis"), "{caps}");

    let spaces = with_tool_execution_context(
        ctx.clone(),
        registry
            .get("list_spaces")
            .expect("list_spaces")
            .execute(json!({})),
    )
    .await
    .expect("list_spaces");
    assert!(spaces.contains("items"), "{spaces}");

    let bg = with_tool_execution_context(
        ctx,
        registry
            .get("background_process")
            .expect("background_process")
            .execute(json!({"action": "list"})),
    )
    .await
    .expect("background_process list");
    assert!(bg.contains("items"), "{bg}");

    // Direct Router check: the API router refuses caller tokens.
    let config = rushdino_common::AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    let (app, _) = build_test_app_with_state(home.path(), config, rushdino_common::CredentialsConfig::default()).await;
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/sessions")
                .header("x-rushdino-caller-token", FAKE_CALLER_TOKEN)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agent_bash_shell_receives_no_caller_token_or_endpoint_env() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let out_file = home.path().join("shell_env.txt");
    let cmd = format!(
        "printf '%s:%s:%s' \"${{RUSHDINO_CALLER_TOKEN:-none}}\" \"${{RUSHDINO_HOST:-none}}\" \"${{RUSHDINO_PORT:-none}}\" > {}",
        out_file.display()
    );
    let task = json!({"steps": [[{
        "tool": "bash",
        "args": {"command": cmd}
    }]]})
    .to_string();
    let (status, run) = h
        .api
        .call(
            reqwest::Method::POST,
            "/api/runs",
            Some(json!({"conversationId": "desktop", "message": task})),
        )
        .await;
    assert!(status.is_success(), "{run}");
    let id = run["id"].as_str().unwrap();
    for _ in 0..100 {
        let snap = h.api.get(&format!("/api/runs/{id}")).await;
        if snap["state"] == "completed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let observed = std::fs::read_to_string(&out_file).expect("shell output");
    assert_eq!(observed, "none:none:none");
    h.stop().await;
}
