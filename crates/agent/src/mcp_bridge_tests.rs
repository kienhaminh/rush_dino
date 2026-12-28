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

    let timing = bridge.close().await.timing;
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

/// A CLI's own tools are off on every turn and its sandbox is read-only: it changes files only
/// through RushDino's tools. A Space file's turn starts in its Space folder, while Main outside a
/// Space (whose workspace is the runtime home) and a background session start in a scratch folder.
#[cfg(unix)]
#[tokio::test]
async fn headless_cli_starts_in_the_turn_workspace_with_its_own_tools_off() {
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
        space_binding: crate::space_binding::SpaceBinding::legacy_pinned("m-mcp", space.clone()),
        ..test_exec_ctx()
    };
    let background_turn = ToolExecutionContext {
        workspace_override: Some(space.clone()),
        turn: crate::caller::TurnAuthority::Background,
        ..test_exec_ctx()
    };
    let space_arg = space.display().to_string();
    let cases: [(&str, ToolExecutionContext, bool); 3] = [
        ("space file turn", space_turn, true),
        ("main outside a space", test_exec_ctx(), false),
        ("background session", background_turn, false),
    ];
    for (name, exec_ctx, starts_in_space) in cases {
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
        let has = |expected: &[&str]| args.windows(expected.len()).any(|w| w == expected);
        assert!(has(&["--sandbox", "read-only", "--cd"]), "{name}: {args:?}");
        assert_eq!(
            has(&["--cd", &space_arg]),
            starts_in_space,
            "{name}: {args:?}"
        );
        assert!(!args.contains(&"workspace-write"), "{name}: {args:?}");
        assert!(has(&["--disable", "shell_tool"]), "{name}: {args:?}");
        assert!(
            has(&["-c", "approval_policy=\"never\""]),
            "{name}: {args:?}"
        );
    }
}

/// A Claude Code stand-in that logs each call's prompt and system prompt in `dir`, calls
/// `echo_value` through the bridge on its first call when `call_tool`, and answers
/// `answer-<call>`.
#[cfg(unix)]
fn steering_cli(dir: &std::path::Path, call_tool: bool) -> Arc<Provider> {
    use std::os::unix::fs::PermissionsExt;

    let script = format!(
        r#"#!/usr/bin/env python3
import json, os, sys, urllib.request
dir = {dir:?}
args = sys.argv[1:]
def arg(name):
    return args[args.index(name) + 1] if name in args else None
n = len([f for f in os.listdir(dir) if f.startswith("prompt-")]) + 1
open(os.path.join(dir, "prompt-%d" % n), "w").write(json.loads(sys.stdin.readline())["message"]["content"])
if arg("--system-prompt-file"):
    open(os.path.join(dir, "system-%d" % n), "w").write(open(arg("--system-prompt-file")).read())
if {call_tool} and n == 1:
    server = json.load(open(arg("--mcp-config")))["mcpServers"]["rushdino"]
    body = json.dumps({{"jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": {{"name": "echo_value", "arguments": {{"value": "from-cli"}}}}}}).encode()
    request = urllib.request.Request(server["url"], data=body, headers={{
        "Authorization": server["headers"]["Authorization"], "Content-Type": "application/json"}})
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({{}}))
    reply = json.load(opener.open(request))
    open(os.path.join(dir, "tool-%d" % n), "w").write(reply["result"]["content"][0]["text"])
answer = "answer-%d" % n
print(json.dumps({{"type": "result", "is_error": False, "result": answer,
    "usage": {{"input_tokens": 3, "output_tokens": 2}}}}))
"#,
        dir = dir.display().to_string(),
        call_tool = if call_tool { "True" } else { "False" },
    );
    let path = dir.join("claude-shim");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Arc::new(
        Provider::from_config(&ProviderConfig::CliHeadless {
            backend: CliBackendKind::Claude,
            binary: path,
            home: dir.to_path_buf(),
            model: "claude-opus-5-5".to_owned(),
        })
        .unwrap(),
    )
}

/// Main's desktop run `steer` with one message the user sent after it started.
async fn steered_main_turn() -> (Arc<sqlx::SqlitePool>, ToolExecutionContext) {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let conversation = crate::conversation::ConversationManager::new(pool.clone());
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,session_id,conversation_id,title,input_text,provider,model,created_at,updated_at) VALUES('steer','assistant','running','desktop','desktop','test','original','provider','model','now','now')")
        .execute(pool.as_ref()).await.unwrap();
    conversation
        .save_message_idempotent("desktop", &Message::new("s1", Role::User, "Use Korean."))
        .await
        .unwrap();
    sqlx::query("INSERT INTO run_steering(run_id,request_id,message_id) VALUES('steer','s1','s1')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let context = ToolExecutionContext {
        actor_id: "main".into(),
        actor_is_main: true,
        turn: crate::caller::TurnAuthority::Operator,
        conversation_id: Some("desktop".into()),
        run_id: Some("steer".into()),
        run_pool: Some(pool.clone()),
        ..Default::default()
    };
    (pool, context)
}

async fn steering_closed(pool: &sqlx::SqlitePool) -> bool {
    sqlx::query_scalar("SELECT steering_closed FROM runtime_runs WHERE id='steer'")
        .fetch_one(pool)
        .await
        .unwrap()
}

fn read(dir: &std::path::Path, name: &str) -> String {
    std::fs::read_to_string(dir.join(name)).unwrap_or_default()
}

#[cfg(unix)]
#[tokio::test]
async fn a_message_sent_while_the_cli_works_reaches_it_in_its_next_tool_result() {
    let temp = tempfile::tempdir().unwrap();
    let (pool, exec_ctx) = steered_main_turn().await;
    let registry = Arc::new(ToolRegistry::new());
    registry.register(EchoTool);

    let (response, messages, timing) = run_react_loop(
        steering_cli(temp.path(), true),
        registry,
        Arc::new(SessionToolContext::new(vec![Arc::new(EchoTool)])),
        &exec_ctx,
        vec![
            Message::new("sys", Role::System, "RushDino system prompt"),
            Message::new("u", Role::User, "call echo_value"),
        ],
        &AgentConfig::default(),
        None,
        None,
        None,
    )
    .await
    .expect("headless react loop completes");

    assert_eq!(
        read(temp.path(), "tool-1"),
        "echoed:from-cli\n\n<system-reminder>\nThe operator sent this in the chat while you were \
         working. Take it into account and keep going with the task unless it asks you to stop \
         or change course:\nUse Korean.\n</system-reminder>"
    );
    let system = read(temp.path(), "system-1");
    let explained = include_str!("../../catalog/prompts/recovery/steering-cli.md");
    assert!(system.starts_with("RushDino system prompt"), "{system}");
    assert!(system.ends_with(explained), "{system}");
    // The trace keeps what the tool returned.
    assert_eq!(timing[0].result, "echoed:from-cli");
    // Handed over once: the answer already covers it, so no second call.
    assert!(read(temp.path(), "prompt-2").is_empty());
    assert_eq!(response.content, "answer-1");
    let ids: Vec<&str> = messages.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(&ids[..3], ["sys", "u", "s1"]);
    assert_eq!(messages.last().unwrap().content, "answer-1");
    assert!(steering_closed(&pool).await);
    let operator = exec_ctx.operator_messages.read().unwrap();
    assert_eq!(operator.len(), 1);
    assert_eq!(operator[0].text, "Use Korean.");
}

#[cfg(unix)]
#[tokio::test]
async fn a_message_the_cli_never_saw_gets_one_more_call_before_the_run_ends() {
    let temp = tempfile::tempdir().unwrap();
    let (pool, exec_ctx) = steered_main_turn().await;
    let registry = Arc::new(ToolRegistry::new());
    registry.register(EchoTool);
    let (event_tx, mut events) = mpsc::channel(64);

    let (response, messages, _) = run_react_loop(
        steering_cli(temp.path(), false),
        registry,
        Arc::new(SessionToolContext::new(vec![Arc::new(EchoTool)])),
        &exec_ctx,
        vec![
            Message::new("sys", Role::System, "RushDino system prompt"),
            Message::new("u", Role::User, "Write the release note."),
        ],
        &AgentConfig::default(),
        Some(event_tx),
        None,
        None,
    )
    .await
    .expect("headless react loop completes");

    assert_eq!(response.content, "answer-2");
    assert!(read(temp.path(), "prompt-3").is_empty());
    let second = read(temp.path(), "prompt-2");
    let follow_up = include_str!("../../catalog/prompts/recovery/steering-follow-up.md");
    assert!(
        second.contains("request u]\nWrite the release note.\n\nAssistant: answer-1\n\nUser: ")
            && second.contains("request s1]\nUse Korean.\n\n[Current user message]\n")
            && second.ends_with(follow_up),
        "{second}"
    );
    // The unshown answer and the note stay out of the chat; the user's message is in it.
    let kept: Vec<&str> = messages
        .iter()
        .filter(|m| m.role != Role::System && m.is_ephemeral != Some(true))
        .map(|m| m.content.as_str())
        .collect();
    assert_eq!(kept, ["Write the release note.", "Use Korean.", "answer-2"]);
    assert!(steering_closed(&pool).await);
    let mut reset = false;
    while let Ok(event) = events.try_recv() {
        reset |= matches!(event, StreamingEvent::DraftReset);
    }
    assert!(reset, "the unshown answer's live preview is cleared");
}

#[tokio::test]
async fn mcp_bridge_brings_a_picture_first_and_only_to_a_model_that_sees_it() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    struct ImageTool;
    #[async_trait]
    impl Tool for ImageTool {
        fn name(&self) -> &str {
            "context_source"
        }
        fn description(&self) -> &str {
            "Returns a test image"
        }
        fn parameters(&self) -> Value {
            json!({
                "type": "object",
                "properties": { "fail": { "type": "boolean" } }
            })
        }
        fn action_scope(&self, _args: &Value) -> crate::ActionScope {
            crate::ActionScope::Conversation
        }
        async fn execute_with_context(&self, ctx: &ToolContext, args: Value) -> Result<String> {
            let Some(slot) = ctx.tool_image.as_ref() else {
                return Ok("{\"attached\":false}".into());
            };
            slot.set(rushdino_common::models::ToolImage {
                mime_type: "image/png",
                data: Arc::from([9u8, 8, 7]),
                width: 1,
                height: 1,
            })
            .unwrap();
            if args["fail"].as_bool() == Some(true) {
                return Err(rushdino_common::AppError::Validation("boom".into()));
            }
            Ok("{\"attached\":true}".into())
        }
    }

    let registry = Arc::new(ToolRegistry::new());
    registry.register(ImageTool);
    let provider = Arc::new(
        Provider::from_config(&ProviderConfig::OpenRouter {
            model: "test".to_owned(),
            api_key: "key".to_owned(),
            base_url: None,
        })
        .unwrap(),
    );
    let def = ToolDefinition {
        name: "context_source".into(),
        description: "Returns a test image".into(),
        parameters: ImageTool.parameters(),
    };
    // Antigravity would only give its model the path of a file it may not open.
    let antigravity = ProviderConfig::CliHeadless {
        backend: rushdino_providers::types::CliBackendKind::Antigravity,
        binary: "agy".into(),
        home: std::env::temp_dir(),
        model: "test".to_owned(),
    };
    let blind = McpToolBridge::start(
        registry.clone(),
        test_exec_ctx(),
        TaintLevel::Clean,
        None,
        None,
        None,
        Arc::new(Provider::from_config(&antigravity).unwrap()),
        vec![def.clone()],
        Default::default(),
        Default::default(),
    )
    .await
    .unwrap();
    let endpoint = blind.endpoint();
    let answer: Value = reqwest::Client::new()
        .post(&endpoint.url)
        .bearer_auth(&endpoint.bearer_token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "context_source", "arguments": {} }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let content = answer["result"]["content"].as_array().unwrap();
    assert_eq!(content.len(), 1);
    assert!(content[0]["text"].as_str().unwrap().contains("false"));
    blind.close().await;

    let bridge = McpToolBridge::start(
        registry,
        test_exec_ctx(),
        TaintLevel::Clean,
        None,
        None,
        None,
        provider,
        vec![def],
        Default::default(),
        Default::default(),
    )
    .await
    .unwrap();
    let endpoint = bridge.endpoint();
    let client = reqwest::Client::new();

    let ok_resp: Value = client
        .post(&endpoint.url)
        .bearer_auth(&endpoint.bearer_token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "context_source", "arguments": { "fail": false } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let content = ok_resp["result"]["content"].as_array().unwrap();
    assert_eq!(content.len(), 2);
    // The picture goes first: a CLI model that passes on only the first block still sees it.
    assert_eq!(content[0]["type"], "image");
    assert_eq!(content[0]["mimeType"], "image/png");
    assert_eq!(content[0]["data"], STANDARD.encode([9u8, 8, 7]));
    assert_eq!(content[1]["type"], "text");

    let err_resp: Value = client
        .post(&endpoint.url)
        .bearer_auth(&endpoint.bearer_token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "context_source", "arguments": { "fail": true } }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let err_content = err_resp["result"]["content"].as_array().unwrap();
    assert_eq!(err_resp["result"]["isError"], true);
    assert_eq!(err_content.len(), 1);
    assert_eq!(err_content[0]["type"], "text");

    bridge.close().await;
}
