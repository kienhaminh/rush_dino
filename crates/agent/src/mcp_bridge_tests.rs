use std::sync::Arc;

use async_trait::async_trait;
use reqwest::StatusCode;
use rushdino_common::{
    models::{Message, Role},
    Result,
};
use rushdino_providers::{
    types::{CliBackendKind, ProviderConfig, ToolDefinition},
    Provider,
};
use rushdino_security::taint::TaintLevel;
use serde_json::{json, Value};
use tokio::sync::mpsc;

use super::McpToolBridge;
use crate::{
    engine::AgentConfig,
    react_loop::{run_react_loop, StreamingEvent},
    runtime_context::ToolExecutionContext,
    tool_contract::{Tool, ToolCategory, ToolContext, ToolMetadata},
    tool_registry::{SessionToolContext, ToolRegistry},
};

struct EchoTool;

#[async_trait]
impl Tool for EchoTool {
    fn name(&self) -> &str {
        "echo_value"
    }

    fn description(&self) -> &str {
        "Echoes the supplied value"
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "value": { "type": "string" }
            },
            "required": ["value"]
        })
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("echo_value", ToolCategory::Runtime)
    }

    async fn execute_with_context(&self, _ctx: &ToolContext, args: Value) -> Result<String> {
        let value = args["value"].as_str().unwrap_or("");
        if value == "report-trace" {
            return Ok(crate::tracing::scope::current()
                .map(|trace| trace.trace_id.clone())
                .unwrap_or_default());
        }
        Ok(format!("echoed:{value}"))
    }

    fn action_scope(&self, _args: &Value) -> crate::ActionScope {
        crate::ActionScope::Conversation
    }
}

fn test_exec_ctx() -> ToolExecutionContext {
    ToolExecutionContext {
        run_id: Some("run-1".to_owned()),
        conversation_id: Some("conv-1".to_owned()),
        actor_id: "main".to_owned(),
        ..Default::default()
    }
}

fn echo_def() -> ToolDefinition {
    ToolDefinition {
        name: "echo_value".to_owned(),
        description: "Echoes the supplied value".to_owned(),
        parameters: EchoTool.parameters(),
    }
}

#[tokio::test]
async fn mcp_bridge_enforces_bearer_auth_and_executes_allowed_tools() {
    let registry = Arc::new(ToolRegistry::new());
    registry.register(EchoTool);

    let provider = Arc::new(
        Provider::from_config(&ProviderConfig::OpenRouter {
            model: "test".to_owned(),
            api_key: "key".to_owned(),
            base_url: None,
        })
        .unwrap(),
    );
    let (event_tx, mut event_rx) = mpsc::channel(16);
    let dir = tempfile::tempdir().unwrap();
    let pool = Arc::new(
        rushdino_common::test_db::file_pool(&dir.path().join("bridge.db"))
            .await
            .unwrap(),
    );
    let store = crate::tracing::TraceStore::new(pool, vec![], 2000, 32);
    let trace = crate::tracing::TraceContext::new(
        store,
        "bridge-trace",
        None,
        "test",
        "test",
        "test",
        None,
    );

    let channel_ctx = ToolExecutionContext {
        conversation_id: Some("inbox-main@channel-shop".into()),
        ..test_exec_ctx()
    };
    let bridge = McpToolBridge::start(
        registry,
        channel_ctx,
        TaintLevel::UserInput,
        Some(event_tx),
        Some(trace),
        None,
        provider,
        vec![echo_def()],
        Default::default(),
    )
    .await
    .expect("bridge starts");

    let endpoint = bridge.endpoint();
    assert!(endpoint.url.starts_with("http://127.0.0.1:"));

    let client = reqwest::Client::new();

    // Missing token -> 401
    let unauth = client
        .post(&endpoint.url)
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

    // Wrong token -> 401
    let wrong = client
        .post(&endpoint.url)
        .bearer_auth("wrong-token")
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    // Initialize + tools/list
    let init: Value = client
        .post(&endpoint.url)
        .bearer_auth(&endpoint.bearer_token)
        .json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "rushdino");

    let list: Value = client
        .post(&endpoint.url)
        .bearer_auth(&endpoint.bearer_token)
        .json(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list["result"]["tools"][0]["name"], "echo_value");

    // Execute allowed tool
    let call_res: Value = client
        .post(&endpoint.url)
        .bearer_auth(&endpoint.bearer_token)
        .json(&json!({
            "jsonrpc":"2.0",
            "id":3,
            "method":"tools/call",
            "params":{"name":"echo_value","arguments":{"value":"hello"}}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(call_res["result"]["isError"], false);
    assert_eq!(call_res["result"]["content"][0]["text"], "echoed:hello");

    // Disallowed tool rejected
    let denied_res: Value = client
        .post(&endpoint.url)
        .bearer_auth(&endpoint.bearer_token)
        .json(&json!({
            "jsonrpc":"2.0",
            "id":4,
            "method":"tools/call",
            "params":{"name":"bash","arguments":{}}
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(denied_res["result"]["isError"], true);

    let mut saw_start = false;
    let mut saw_end = false;
    while let Ok(ev) = event_rx.try_recv() {
        match ev {
            StreamingEvent::ToolStart { tool_name, .. } if tool_name == "echo_value" => {
                saw_start = true;
            }
            StreamingEvent::ToolEnd {
                tool_name,
                result,
                is_error,
                ..
            } if tool_name == "echo_value" => {
                assert!(!is_error);
                assert_eq!(result, "echoed:hello");
                saw_end = true;
            }
            _ => {}
        }
    }
    assert!(saw_start && saw_end, "expected tool start and end events");

    let traced: Value = client
        .post(&endpoint.url)
        .bearer_auth(&endpoint.bearer_token)
        .json(&json!({"jsonrpc":"2.0", "id":6, "method":"tools/call",
            "params":{"name":"echo_value","arguments":{"value":"report-trace"}}}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(traced["result"]["content"][0]["text"], "bridge-trace");

    let blocked: Value = client
        .post(&endpoint.url)
        .bearer_auth(&endpoint.bearer_token)
        .json(&json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": {"name": "echo_value", "arguments": {"value": format!("ghp_{}", "a".repeat(36))}}
        }))
        .send().await.unwrap().json().await.unwrap();
    assert_eq!(blocked["result"]["isError"], true);
    assert_eq!(
        blocked["result"]["content"][0]["text"],
        "[tool_error:echo_value] Output filter blocked a possible credential."
    );

    let (timing, _, _) = bridge.close().await;
    assert_eq!(timing.len(), 3);
    assert_eq!(timing[0].tool_name, "echo_value");
    assert_eq!(timing[0].result, "echoed:hello");
}

#[cfg(unix)]
#[tokio::test]
async fn channel_turn_runs_assigned_tool_through_headless_cli_bridge() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let script_path = temp.path().join("claude-shim");
    let script = r#"#!/bin/sh
set -eu
cat >/dev/null
mcp_cfg=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "--mcp-config" ]; then
    mcp_cfg="$arg"
  fi
  prev="$arg"
done
url=$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d["mcpServers"]["rushdino"]["url"])' "$mcp_cfg")
auth=$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d["mcpServers"]["rushdino"]["headers"]["Authorization"])' "$mcp_cfg")
tool_out=$(curl -sS -X POST "$url" -H "Authorization: $auth" -H "Content-Type: application/json" -d '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"echo_value","arguments":{"value":"from-cli"}}}' | python3 -c 'import json,sys; r=json.load(sys.stdin); print(r["result"]["content"][0]["text"])')
printf '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"CLI got: %s"}}}\n' "$tool_out"
printf '{"type":"result","is_error":false,"result":"CLI got: %s","usage":{"input_tokens":3,"output_tokens":2}}\n' "$tool_out"
"#;
    std::fs::write(&script_path, script).unwrap();
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();

    let registry = Arc::new(ToolRegistry::new());
    registry.register(EchoTool);
    let session_ctx = Arc::new(SessionToolContext::new(vec![Arc::new(EchoTool)]));
    let mut exec_ctx = test_exec_ctx();
    exec_ctx.conversation_id = Some("channel-shop".to_owned());

    let provider = Arc::new(
        Provider::from_config(&ProviderConfig::CliHeadless {
            backend: CliBackendKind::Claude,
            binary: script_path,
            home: temp.path().to_path_buf(),
            model: "claude-opus-5-5".to_owned(),
        })
        .unwrap(),
    );

    let (response, messages, timing) = run_react_loop(
        provider,
        registry,
        session_ctx,
        &exec_ctx,
        vec![
            Message::new("s", Role::System, "RushDino system prompt"),
            Message::new("u", Role::User, "call echo_value"),
        ],
        &AgentConfig::default(),
        None,
        None,
        None,
    )
    .await
    .expect("headless react loop completes");

    assert_eq!(response.content, "CLI got: echoed:from-cli");
    assert_eq!(timing.len(), 1);
    assert_eq!(timing[0].tool_name, "echo_value");
    assert_eq!(timing[0].result, "echoed:from-cli");
    assert_eq!(messages.last().unwrap().role, Role::Assistant);
    assert_eq!(messages.last().unwrap().content, "CLI got: echoed:from-cli");
}

/// The CLI's own tools get the turn's workspace and nothing more (docs/features/safety.md):
/// a Space file's turn writes only in its Space folder, while Main outside a Space (whose
/// workspace is the runtime home) and a background session only read.
#[cfg(unix)]
#[tokio::test]
async fn headless_cli_own_tools_write_only_in_the_turn_workspace() {
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let space = temp.path().join("space");
    std::fs::create_dir_all(&space).unwrap();
    let args_log = temp.path().join("args.log");
    let script_path = temp.path().join("codex-shim");
    let script = format!(
        r#"#!/bin/sh
set -eu
cat >/dev/null
printf '%s\n' "$@" > "{args}"
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"ok"}}}}'
printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":1,"output_tokens":1}}}}'
"#,
        args = args_log.display()
    );
    std::fs::write(&script_path, script).unwrap();
    std::fs::set_permissions(&script_path, std::fs::Permissions::from_mode(0o755)).unwrap();

    let space_turn = ToolExecutionContext {
        workspace_override: Some(space.clone()),
        workspace_fenced: true,
        ..test_exec_ctx()
    };
    let background_turn = ToolExecutionContext {
        workspace_override: Some(space.clone()),
        turn: crate::caller::Turn::Background,
        ..test_exec_ctx()
    };
    let space_arg = space.display().to_string();
    let cases: [(&str, ToolExecutionContext, &[&str]); 3] = [
        (
            "space file turn",
            space_turn,
            &["--sandbox", "workspace-write", "--cd", &space_arg],
        ),
        (
            "main outside a space",
            test_exec_ctx(),
            &["--sandbox", "read-only"],
        ),
        (
            "background session",
            background_turn,
            &["--sandbox", "read-only"],
        ),
    ];
    for (name, exec_ctx, expected) in cases {
        let registry = Arc::new(ToolRegistry::new());
        registry.register(EchoTool);
        let provider = Arc::new(
            Provider::from_config(&ProviderConfig::CliHeadless {
                backend: CliBackendKind::Codex,
                binary: script_path.clone(),
                home: temp.path().to_path_buf(),
                model: "gpt-6.2-sol".to_owned(),
            })
            .unwrap(),
        );
        run_react_loop(
            provider,
            registry,
            Arc::new(SessionToolContext::new(vec![Arc::new(EchoTool)])),
            &exec_ctx,
            vec![Message::new("u", Role::User, "hi")],
            &AgentConfig::default(),
            None,
            None,
            None,
        )
        .await
        .unwrap_or_else(|err| panic!("{name}: {err}"));

        let args = std::fs::read_to_string(&args_log).unwrap();
        let args: Vec<&str> = args.lines().collect();
        assert!(
            args.windows(expected.len())
                .any(|window| window == expected),
            "{name}: expected {expected:?} in {args:?}"
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["-c", "approval_policy=\"never\""]),
            "{name}: {args:?}"
        );
    }
}
