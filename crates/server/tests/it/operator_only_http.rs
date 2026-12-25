//! Operator-only HTTP boundary and in-process backend tool execution without caller tokens.
use axum::{
    body::Body,
    http::{Method, Request, StatusCode},
};
use serde_json::json;
use tower::ServiceExt;

use rushdino_agent::runtime_context::ToolExecutionContext;

use crate::support::{
    build_test_app_with_state,
    mock_provider::{setup_with_state, Mock},
    tool_llm::ToolHarness,
};

const FAKE_CALLER_TOKEN: &str =
    "rdct_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn http_api_rejects_caller_tokens_browser_sessions_and_removed_routes_while_in_process_tools_work(
) {
    let home = tempfile::tempdir().expect("home");
    let (api, state) = setup_with_state(home.path(), Mock::new("ok".into())).await;
    let client = reqwest::Client::new();

    // 1. Both fake caller tokens and unauthenticated requests are refused with 401 on HTTP API routes.
    for (method, path) in [
        (reqwest::Method::GET, "/api/conversations/summaries"),
        (reqwest::Method::GET, "/api/metrics/dreaming"),
        (reqwest::Method::GET, "/api/metrics/dreaming/proposals"),
        (
            reqwest::Method::GET,
            "/api/metrics/dreaming/proposals/example",
        ),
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
        (
            "x-rushdino-session",
            "rdbs2.9999999999.0123456789abcdef0123456789abcdef.00",
        ),
        (
            "sec-websocket-protocol",
            "rushdino-session.rdbs2.9999999999.00.00",
        ),
    ] {
        let resp = client
            .get(format!("{}/api/conversations/summaries", api.base))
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
            "/api/bots/main/handoff",
            Some(json!({"to": "main", "message": "x"})),
        ),
        (
            reqwest::Method::POST,
            "/api/agent-tools/memory",
            Some(json!({"args": {"query": "x"}})),
        ),
        (
            reqwest::Method::POST,
            "/api/web/launch-tokens",
            Some(json!({})),
        ),
        (
            reqwest::Method::POST,
            "/api/web/launch-tokens/redeem",
            Some(json!({"token": "rdlt_x"})),
        ),
        (reqwest::Method::GET, "/api/dictation/client", None),
        (reqwest::Method::GET, "/api/providers/main/verify", None),
    ] {
        let (status, _) = api.call(method.clone(), path, body).await;
        assert_eq!(status, reqwest::StatusCode::NOT_FOUND, "{method} {path}");
    }

    // 3. Operator HMAC keeps working on operator routes.
    for path in [
        "/api/conversations/summaries",
        "/api/tasks",
        "/api/system/capabilities",
    ] {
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
    assert_eq!(
        status,
        reqwest::StatusCode::OK,
        "HMAC POST /api/search/memory"
    );

    // 4. In-process tools run via ToolExecutionContext with no HTTP token.
    let engine = state.engine().expect("engine");
    let ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        conversation_id: Some("desktop".to_owned()),
        run_id: Some("run-inproc-1".to_owned()),
        background_process_allowed: true,
        ..Default::default()
    };
    let registry = engine.tool_registry();

    let created = registry
        .get("team_tasks")
        .expect("team_tasks")
        .execute_with_context(
            &ctx,
            json!({
                "action": "create",
                "title": "In-process board task"
            }),
        )
        .await
        .expect("team_tasks create");
    assert!(created.contains("In-process board task"), "{created}");

    let recalled = registry
        .get("memory")
        .expect("memory")
        .execute_with_context(
            &ctx,
            json!({
                "action": "search_memory",
                "query": "nonexistent"
            }),
        )
        .await
        .expect("memory search");
    assert!(recalled.contains("memory"), "{recalled}");

    let caps = registry
        .get("codex_request_guide")
        .expect("codex_request_guide")
        .execute_with_context(&ctx, json!({}))
        .await
        .expect("codex_request_guide");
    assert!(caps.contains("Check Codex CLI"), "{caps}");
    assert!(!caps.contains("local_clis"), "{caps}");

    let spaces = registry
        .get("space")
        .expect("space")
        .execute_with_context(&ctx, json!({"action": "list_spaces"}))
        .await
        .expect("space list_spaces");
    assert!(spaces.contains("items"), "{spaces}");

    let bg = registry
        .get("bash")
        .expect("bash")
        .execute_with_context(&ctx, json!({"process": {"action": "list"}}))
        .await
        .expect("bash process list");
    assert!(bg.contains("items"), "{bg}");

    // Direct Router check: the API router refuses caller tokens.
    let config =
        rushdino_common::AppConfig::load_from_path(&home.path().join("config.toml")).unwrap();
    let (app, _) = build_test_app_with_state(
        home.path(),
        config,
        rushdino_common::CredentialsConfig::default(),
    )
    .await;
    let res = app
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/api/conversations/summaries")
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
    // Bot shells may not add entries to the runtime home itself; they work in `work/`.
    let out_file = rushdino_common::init::work_dir(home.path()).join("shell_env.txt");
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

#[tokio::test]
async fn middleware_rejects_oversized_unauthenticated_before_buffering_and_rate_limits_bad_auth() {
    let home = tempfile::tempdir().expect("home");
    let (api, _) = setup_with_state(home.path(), Mock::new("ok".into())).await;
    let client = reqwest::Client::new();

    // Unauthenticated >2 MiB payload must fail auth with 401 before buffering up to 413.
    let huge = vec![b'a'; 2 * 1024 * 1024 + 64];
    let resp = client
        .post(format!("{}/api/chat", api.base))
        .header("content-type", "application/json")
        .body(huge)
        .send()
        .await
        .expect("oversized unauth request");
    assert_eq!(resp.status(), reqwest::StatusCode::UNAUTHORIZED);

    // Repeated bad-HMAC requests on /api/chat must still hit 429 rate limiting.
    let mut saw_rate_limited = false;
    for _ in 0..40 {
        let resp = client
            .post(format!("{}/api/chat", api.base))
            .header("authorization", "HMAC invalid")
            .header("content-type", "application/json")
            .body("{}")
            .send()
            .await
            .expect("bad auth request");
        if resp.status() == reqwest::StatusCode::TOO_MANY_REQUESTS {
            saw_rate_limited = true;
            break;
        }
        assert_eq!(resp.status(), reqwest::StatusCode::UNAUTHORIZED);
    }
    assert!(
        saw_rate_limited,
        "repeated unauthenticated / bad HMAC requests to /api/chat must be rate-limited"
    );
}
