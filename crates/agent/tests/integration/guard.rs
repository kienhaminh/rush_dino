use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use async_trait::async_trait;
use rushdino_agent::{
    guard::{CommandGuard, GuardAction, LoopGuard, ToolGuard, ToolInterceptor, redact_secrets},
    provider::types::{ChatChunk, Usage},
    react_loop::{self, LoopConfig, StopReason, ToolExecutor, ToolOutput},
    tool_registry::{Tool, ToolRegistry},
    trace::{TraceScope, TraceStore},
};
use rushdino_common::{
    db::{open_pool, run_migrations},
    models::{Message, Role, ToolCall},
};
use serde_json::{Value, json};

use crate::common::{MockModel, text_chunk, tool_chunk};

struct EchoTool {
    name: &'static str,
    reply: ToolOutput,
    hits: Arc<AtomicUsize>,
}

#[async_trait]
impl Tool for EchoTool {
    fn name(&self) -> &str {
        self.name
    }

    fn description(&self) -> &str {
        "Test echo tool"
    }

    fn parameters(&self) -> Value {
        json!({ "type": "object" })
    }

    async fn execute(&self, _args: Value) -> ToolOutput {
        self.hits.fetch_add(1, Ordering::SeqCst);
        self.reply.clone()
    }
}

fn bash_call(command: &str) -> ToolCall {
    ToolCall {
        id: "c1".into(),
        name: "bash".into(),
        arguments: json!({ "command": command }),
    }
}

#[test]
fn secret_redactor_scrubs_tokens_keys_headers_urls_and_env_without_corrupting_code() {
    let input = concat!(
        "normal url: https://github.com/rushdino/app\n",
        "key: sk-ant-api03-abcdefghijklmnopqrstuvwxyz123456\n",
        "gh: ghp_1234567890abcdefghijklmnopqrstuvwx\n",
        "aws: AKIAIOSFODNN7EXAMPLE\n",
        "auth: Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.payload\n",
        "hmac: HMAC-SHA256 1700000000.nonce-1.abcdef0123456789\n",
        "db: postgres://admin:supersecret99@db.internal:5432/app\n",
        "export RUSH_DINO_API_SECRET=0123456789abcdef0123456789abcdef\n",
        "API_KEY=placeholder\n",
        "-----BEGIN OPENSSH PRIVATE KEY-----\n",
        "b3BlbnNzaC1rZXktdjEAAAAABG5vbmU=\n",
        "-----END OPENSSH PRIVATE KEY-----\n",
    );

    let out = redact_secrets(input);
    assert!(out.contains("https://github.com/rushdino/app"));
    assert!(out.contains("API_KEY=placeholder"));
    assert!(!out.contains("sk-ant-api03-"));
    assert!(!out.contains("ghp_1234567890"));
    assert!(!out.contains("AKIAIOSFODNN7EXAMPLE"));
    assert!(!out.contains("eyJhbGciOiJIUzI1Ni"));
    assert!(!out.contains("abcdef0123456789"));
    assert!(!out.contains("supersecret99"));
    assert!(!out.contains("0123456789abcdef"));
    assert!(!out.contains("b3BlbnNzaC1rZXktdjE"));
    assert!(out.contains("[REDACTED:token]"));
    assert!(out.contains("[REDACTED:auth]"));
    assert!(out.contains("[REDACTED:credentials]@db.internal:5432/app"));
    assert!(out.contains("RUSH_DINO_API_SECRET=[REDACTED:env]"));
    assert!(out.contains("[REDACTED:private_key]"));
}

#[test]
fn command_guard_blocks_catastrophic_and_unconfirmed_irreversible_commands() {
    let direct_unconfirmed = CommandGuard::new(Some("check git status".into()), false);
    assert!(matches!(
        direct_unconfirmed.before(&bash_call("git status")),
        GuardAction::Continue
    ));
    assert!(matches!(
        direct_unconfirmed.before(&bash_call("rm -rf /tmp/scratch-dir")),
        GuardAction::Continue
    ));
    for blocked in [
        "rm -rf /",
        "rm -rf ~/",
        "dd if=/dev/zero of=/dev/disk0",
        "git push --force origin main",
        "git reset --hard HEAD~1",
        "git clean -fdx",
        "rm -rf ~/Code/app",
        "psql -c 'DROP TABLE users;'",
        "kubectl delete pod api-1",
    ] {
        assert!(
            matches!(
                direct_unconfirmed.before(&bash_call(blocked)),
                GuardAction::Block(_)
            ),
            "expected '{blocked}' to be blocked"
        );
    }

    // Explicit Operator confirmation unlocks non-catastrophic irreversible command in direct chat...
    let confirmed = CommandGuard::new(Some("ok force push len branch di".into()), false);
    assert_eq!(
        confirmed.before(&bash_call("git push --force origin feat")),
        GuardAction::Continue
    );
    // ...but NEVER unlocks catastrophic commands or unrelated destructive categories.
    assert!(matches!(
        confirmed.before(&bash_call("rm -rf /")),
        GuardAction::Block(_)
    ));
    assert!(matches!(
        confirmed.before(&bash_call("git reset --hard HEAD~1")),
        GuardAction::Block(_)
    ));

    // Background runs NEVER allow irreversible commands even if text mentions them.
    let bg = CommandGuard::new(Some("force push now".into()), true);
    assert!(matches!(
        bg.before(&bash_call("git push --force origin feat")),
        GuardAction::Block(_)
    ));
}

#[test]
fn loop_guard_blocks_fourth_identical_error_and_resets_on_change_or_success() {
    let guard = LoopGuard::new(3);
    let call_a = ToolCall {
        id: "1".into(),
        name: "read_file".into(),
        arguments: json!({ "b": 2, "a": 1 }),
    };
    let call_a_reordered = ToolCall {
        id: "2".into(),
        name: "read_file".into(),
        arguments: json!({ "a": 1, "b": 2 }),
    };

    for _ in 0..3 {
        assert_eq!(guard.before(&call_a), GuardAction::Continue);
        let _ = guard.after(&call_a_reordered, ToolOutput::err("not found"));
    }
    assert!(matches!(guard.before(&call_a), GuardAction::Block(_)));

    // Different arguments pass through and reset the streak on success.
    let call_b = ToolCall {
        id: "3".into(),
        name: "read_file".into(),
        arguments: json!({ "a": 2 }),
    };
    assert_eq!(guard.before(&call_b), GuardAction::Continue);
    let _ = guard.after(&call_b, ToolOutput::ok("content"));
    assert_eq!(guard.before(&call_a), GuardAction::Continue);
}

#[tokio::test]
async fn tool_guard_preserves_definitions_and_redacts_before_trace_persistence() {
    let hits = Arc::new(AtomicUsize::new(0));
    let mut reg = ToolRegistry::new();
    reg.register(Arc::new(EchoTool {
        name: "bash",
        reply: ToolOutput::ok("leaked sk-ant-api03-secretvalue1234567890abcdef"),
        hits: Arc::clone(&hits),
    }));
    let raw_defs = reg.definitions();

    let guarded = ToolGuard::for_turn(Arc::new(reg), None, true);
    assert_eq!(
        serde_json::to_value(guarded.definitions()).unwrap(),
        serde_json::to_value(raw_defs).unwrap()
    );

    let pool = open_pool("sqlite::memory:").await.unwrap();
    run_migrations(&pool).await.unwrap();
    let traces = TraceStore::from_pool(pool).await.unwrap();
    let scope = TraceScope::start(traces.clone(), "routine", "main", None, Some("check"))
        .await
        .unwrap();
    let traced = scope.wrap_tools(guarded);

    // Safe command runs, returns redacted output, AND TraceStore only sees the redacted text.
    let out = traced.execute(&bash_call("echo ok")).await;
    assert!(!out.is_error);
    assert!(!out.content.contains("secretvalue1234567890"));
    assert!(out.content.contains("[REDACTED:token]"));
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // Blocked command never invokes underlying tool but still records an error span.
    let blocked = traced.execute(&bash_call("git push --force")).await;
    assert!(blocked.is_error);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    let trace_id = scope.trace_id().to_owned();
    scope.finish_ok(Some("done")).await;
    let detail = traces.get_trace(&trace_id).await.unwrap().unwrap();
    let tool_spans: Vec<_> = detail
        .spans
        .iter()
        .filter(|s| s.kind == "tool_call")
        .collect();
    assert_eq!(tool_spans.len(), 2);
    assert!(
        !tool_spans[0]
            .output_excerpt
            .as_deref()
            .unwrap_or("")
            .contains("secretvalue1234567890")
    );
    assert!(
        tool_spans[0]
            .output_excerpt
            .as_deref()
            .unwrap_or("")
            .contains("[REDACTED:token]")
    );
    assert_eq!(tool_spans[1].status, "error");
}

#[tokio::test]
async fn react_loop_stops_with_budget_exceeded_when_token_cap_is_reached() {
    let mut chunk_with_heavy_usage = tool_chunk("c1", "echo", json!({}));
    chunk_with_heavy_usage.usage = Some(Usage {
        prompt_tokens: 400_000,
        completion_tokens: 120_000,
        total_tokens: 520_000,
        ..Default::default()
    });
    let (model, _) = MockModel::new(vec![
        chunk_with_heavy_usage,
        ChatChunk {
            ..text_chunk("should never be called")
        },
    ]);
    let hits = Arc::new(AtomicUsize::new(0));
    let mut reg = ToolRegistry::new();
    reg.register(Arc::new(EchoTool {
        name: "echo",
        reply: ToolOutput::ok("ok"),
        hits: Arc::clone(&hits),
    }));

    let cfg = LoopConfig {
        max_total_tokens: Some(500_000),
        ..LoopConfig::default()
    };
    let out = react_loop::run(
        &model,
        &reg,
        vec![Message::new("m1", Role::User, "run nightly check")],
        &cfg,
        None,
        None,
    )
    .await
    .unwrap();

    assert_eq!(out.stop_reason, StopReason::BudgetExceeded);
    assert_eq!(out.usage.total_tokens, 520_000);
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    assert!(out.response.content.contains("500000-token budget"));
}
