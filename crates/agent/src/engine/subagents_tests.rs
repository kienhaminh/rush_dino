use std::{
    path::PathBuf,
    sync::{Arc, RwLock},
    time::Duration,
};

use async_trait::async_trait;
use rushdino_common::{
    config::LimitsConfig,
    models::{Message, Role},
    Result,
};
use rushdino_providers::{types::OpenAIAuth, OpenAIHybridProvider, Provider};
use serde_json::json;

use super::*;
use crate::{
    runtime::{AgentRuntime, RunState},
    tool_contract::{Tool, ToolCategory, ToolMetadata},
    tool_registry::ToolRegistry,
    tracing::ModelIdentity,
    user_input::supports_user_input,
};

fn test_provider() -> Provider {
    Provider::OpenAI(OpenAIHybridProvider::new(
        "https://api.openai.com/v1".into(),
        "gpt-6.2-sol".into(),
        OpenAIAuth::Codex {
            access_token: "test".into(),
        },
    ))
}

struct StubTool(&'static str);

#[async_trait]
impl Tool for StubTool {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        "stub"
    }
    fn parameters(&self) -> serde_json::Value {
        json!({ "type": "object", "properties": {} })
    }
    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(self.0, ToolCategory::Files)
    }
    async fn execute(&self, _args: serde_json::Value) -> Result<String> {
        Ok("ok".to_owned())
    }
    async fn execute_with_context(
        &self,
        _ctx: &ToolExecutionContext,
        args: serde_json::Value,
    ) -> Result<String> {
        self.execute(args).await
    }
}

async fn test_runner(
    max_subagents: usize,
) -> (
    Arc<SubagentRunner>,
    Arc<SqlitePool>,
    Arc<AgentRuntime>,
    Arc<ConversationManager>,
    Arc<Safety>,
    Arc<ToolRegistry>,
    Arc<SessionToolContext>,
) {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    let runtime = Arc::new(AgentRuntime::new(pool.clone()));
    let limits = LimitsConfig {
        max_concurrent_subagents: max_subagents,
        ..Default::default()
    };
    let safety = Arc::new(
        Safety::load(
            pool.as_ref().clone(),
            limits.consecutive_failures_before_pause,
        )
        .await
        .unwrap()
        .with_limits(limits),
    );
    let conversation = Arc::new(ConversationManager::new(pool.clone()));
    let provider = Arc::new(test_provider());
    let tmp = std::env::temp_dir().join(format!("rushdino-subagent-test-{}", Uuid::new_v4()));
    let agent_manager = Arc::new(AgentManager::with_pool(pool.clone(), tmp.join("agents")));
    let processes = BackgroundProcesses::new(tmp.join("bg"));
    let tracer = TraceStore::new(pool.clone(), Vec::new(), 4096, 64);
    let spans = SpanOpener::new(
        tracer.clone(),
        ModelIdentity {
            provider: "stub".to_owned(),
            model: "stub-model".to_owned(),
            auth_method: "apikey".to_owned(),
        },
    );
    let runner = Arc::new(SubagentRunner::new(
        pool.clone(),
        runtime.clone(),
        safety.clone(),
        conversation.clone(),
        provider,
        agent_manager,
        processes,
        tracer,
        spans,
        AgentConfig::default(),
        None,
    ));

    let registry = Arc::new(ToolRegistry::new());
    for name in [
        "read",
        "glob",
        "grep",
        "write",
        "edit",
        "bash",
        "background_process",
        "routines",
        "manage_bots",
        "message_agent",
        "team_tasks",
        "group_chat",
        "follow_up",
        "send_user",
        "request_user_input",
        "render_ui",
        "render_preview",
        "runtime",
        "channel_send",
        "channel_react",
        "channel_profile",
        "channel_schedule",
        "channel_delivery",
        "channel_roles",
        "subagent",
    ] {
        registry.register(StubTool(name));
    }
    let session_ctx = Arc::new(SessionToolContext::with_external(
        registry.enabled_tools(),
        registry.clone(),
    ));
    runner.bind_tools(&registry, &session_ctx);
    (
        runner,
        pool,
        runtime,
        conversation,
        safety,
        registry,
        session_ctx,
    )
}

#[test]
fn read_only_and_default_filters_strip_disallowed_tools() {
    let registry = Arc::new(ToolRegistry::new());
    for name in [
        "read",
        "glob",
        "grep",
        "web_search",
        "web_fetch",
        "write",
        "edit",
        "bash",
        "background_process",
        "routines",
        "manage_bots",
        "message_agent",
        "team_tasks",
        "group_chat",
        "follow_up",
        "send_user",
        "request_user_input",
        "render_ui",
        "render_preview",
        "runtime",
        "channel_send",
        "channel_react",
        "channel_profile",
        "channel_schedule",
        "channel_delivery",
        "channel_roles",
        "subagent",
    ] {
        registry.register(StubTool(name));
    }
    let base = SessionToolContext::with_external(registry.enabled_tools(), registry.clone());

    let ro = SubagentRunner::build_child_session_ctx(&base, true);
    let ro_names: Vec<String> = ro
        .active_definitions()
        .into_iter()
        .map(|d| d.name)
        .collect();
    for allowed in ["read", "glob", "grep", "web_search", "web_fetch"] {
        assert!(ro_names.contains(&allowed.to_owned()), "missing {allowed}");
    }
    for blocked in [
        "write",
        "edit",
        "bash",
        "background_process",
        "routines",
        "manage_bots",
        "message_agent",
        "team_tasks",
        "group_chat",
        "follow_up",
        "send_user",
        "request_user_input",
        "render_ui",
        "render_preview",
        "runtime",
        "channel_send",
        "channel_react",
        "channel_profile",
        "channel_schedule",
        "channel_delivery",
        "channel_roles",
        "subagent",
    ] {
        assert!(
            !ro_names.contains(&blocked.to_owned()),
            "read_only unexpectedly exposed {blocked}"
        );
    }

    let rw = SubagentRunner::build_child_session_ctx(&base, false);
    let rw_names: Vec<String> = rw
        .active_definitions()
        .into_iter()
        .map(|d| d.name)
        .collect();
    assert!(rw_names.contains(&"write".to_owned()));
    assert!(rw_names.contains(&"bash".to_owned()));
    for blocked in DENIED_SUBAGENT_TOOLS {
        assert!(
            !rw_names.contains(&(*blocked).to_owned()),
            "subagent unexpectedly exposed {blocked}"
        );
    }
}

#[test]
fn depth_limit_and_channel_group_refused() {
    let mut ctx = ToolExecutionContext {
        conversation_id: Some("conv-1".to_owned()),
        delegation_depth: 0,
        ..Default::default()
    };
    assert!(SubagentRunner::validate_spawn_context(&ctx).is_ok());

    ctx.delegation_depth = 1;
    assert!(SubagentRunner::validate_spawn_context(&ctx).is_err());

    ctx.delegation_depth = 0;
    ctx.channel_group = true;
    assert!(SubagentRunner::validate_spawn_context(&ctx).is_err());

    // Non-group outside channel turn refused.
    ctx.channel_group = false;
    ctx.conversation_id = Some("channel-tg-1".to_owned());
    assert!(!SubagentRunner::is_spawn_context_allowed(&ctx));
    assert!(SubagentRunner::validate_spawn_context(&ctx).is_err());

    // Background turn refused.
    ctx.conversation_id = Some("conv-1".to_owned());
    ctx.turn = Turn::Background;
    assert!(!SubagentRunner::is_spawn_context_allowed(&ctx));
    assert!(SubagentRunner::validate_spawn_context(&ctx).is_err());

    // Provisional routine turn refused.
    ctx.turn = Turn::Main;
    ctx.root_chat = Some(crate::runtime_context::RootChat {
        session_id: Some("routine:abc".to_owned()),
        conversation_id: "routine:abc".to_owned(),
    });
    assert!(!SubagentRunner::is_spawn_context_allowed(&ctx));
    assert!(SubagentRunner::validate_spawn_context(&ctx).is_err());
}

#[tokio::test]
async fn child_context_preserves_taint_and_fence_while_stripping_authority() {
    let reads = SourceReads::default();
    reads.record_outside("web_fetch");
    let parent = ToolExecutionContext {
        actor_id: "main".to_owned(),
        actor_is_main: true,
        desktop_turn: true,
        turn: Turn::Main,
        delegation_depth: 0,
        conversation_id: Some("desktop".to_owned()),
        session_id: Some("desktop".to_owned()),
        run_id: Some("parent-run".to_owned()),
        workspace_override: Some(PathBuf::from("/tmp/space-a")),
        workspace_fenced: true,
        source_reads: reads,
        channel_receipt_id: Some("rcpt-1".to_owned()),
        telegram_card_dm_id: Some("tg-1".to_owned()),
        loop_id: Some("loop-1".to_owned()),
        operator_chat_id: Some("desktop".to_owned()),
        root_chat: Some(crate::runtime_context::RootChat {
            session_id: Some("desktop".to_owned()),
            conversation_id: "desktop".to_owned(),
        }),
        background_process_allowed: true,
        ..Default::default()
    };
    parent
        .operator_messages
        .write()
        .unwrap()
        .push(crate::runtime_context::OperatorMessage {
            id: "op-1".to_owned(),
            text: "secret".to_owned(),
            conversation_id: "desktop".to_owned(),
            said_at: chrono::Utc::now(),
        });

    let child = SubagentRunner::build_child_context(
        &parent,
        "subagent:child-1",
        "child-1",
        SubagentMode::Fresh,
        true,
        Arc::new(test_provider()),
        "stub-model",
        CancellationToken::new(),
        Arc::new(
            sqlx::sqlite::SqlitePoolOptions::new()
                .connect_lazy("sqlite::memory:")
                .unwrap(),
        ),
    );

    assert_eq!(child.turn, Turn::Background);
    assert!(!child.actor_is_main);
    assert!(!child.desktop_turn);
    assert_eq!(child.delegation_depth, 1);
    assert_eq!(child.conversation_id.as_deref(), Some("subagent:child-1"));
    assert_eq!(child.root_run_id.as_deref(), Some("parent-run"));
    assert_eq!(
        child.workspace_override,
        Some(PathBuf::from("/tmp/space-a"))
    );
    assert!(child.workspace_fenced);
    assert_eq!(child.source_reads.outside(), vec!["web_fetch".to_owned()]);
    assert!(child.operator_messages.read().unwrap().is_empty());
    assert!(child.root_chat.is_none());
    assert!(child.operator_chat_id.is_none());
    assert!(child.channel_receipt_id.is_none());
    assert!(child.telegram_card_dm_id.is_none());
    assert!(child.loop_id.is_none());
    assert!(child.pause_operator.is_none());
    assert!(child.desktop_cli_redactor.is_none());
    assert!(!child.background_process_allowed);
    assert!(!supports_user_input(&child));
}

#[tokio::test]
async fn fork_clones_exact_prefix_with_cache_breakpoints_without_mutating_parent() {
    let (runner, _pool, _runtime, conversation, _safety, _reg, session_ctx) = test_runner(4).await;
    conversation
        .create_user_conversation_with_id("parent-conv", "Parent", "local", "desktop")
        .await
        .unwrap();
    let user_msg = Message::new("u1".to_owned(), Role::User, "Initial question".to_owned());
    conversation
        .save_message("parent-conv", &user_msg)
        .await
        .unwrap();

    let mut sys = Message::new("sys-1".to_owned(), Role::System, "SYSTEM PREFIX".to_owned());
    sys.cache_breakpoint = Some(true);
    let mut h1 = Message::new("m1".to_owned(), Role::User, "Earlier user".to_owned());
    h1.cache_breakpoint = Some(true);
    let h2 = Message::new(
        "m2".to_owned(),
        Role::Assistant,
        "Earlier answer".to_owned(),
    );
    let mut h3 = h2.clone();
    h3.cache_breakpoint = Some(true);
    let prefix = Arc::new(vec![sys.clone(), h1.clone(), h3.clone()]);

    let parent_ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        actor_is_main: true,
        conversation_id: Some("parent-conv".to_owned()),
        turn_prefix_snapshot: Arc::new(RwLock::new(Some(prefix.clone()))),
        ..Default::default()
    };

    let child_session = SubagentRunner::build_child_session_ctx(&session_ctx, true);
    let (fork_msgs, _) = runner
        .prepare_messages(
            &parent_ctx,
            "parent-conv",
            "subagent:r1",
            "Focused fork task",
            SubagentMode::Fork,
            "stub-model",
            &child_session,
        )
        .await
        .unwrap();

    assert_eq!(fork_msgs.len(), 4);
    for (idx, expected) in prefix.iter().enumerate() {
        assert_eq!(fork_msgs[idx].role, expected.role);
        assert_eq!(fork_msgs[idx].content, expected.content);
        assert_eq!(fork_msgs[idx].cache_breakpoint, expected.cache_breakpoint);
    }
    assert_eq!(fork_msgs[3].role, Role::User);
    assert_eq!(fork_msgs[3].content, "Focused fork task");

    // Parent history untouched.
    let parent_history = conversation.get_messages("parent-conv").await.unwrap();
    assert_eq!(parent_history.len(), 1);
    assert_eq!(parent_history[0].content, "Initial question");

    // Fallback path when snapshot is absent loads prior history cleanly.
    let no_snap_ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        actor_is_main: true,
        conversation_id: Some("parent-conv".to_owned()),
        ..Default::default()
    };
    let (fallback_msgs, _) = runner
        .prepare_messages(
            &no_snap_ctx,
            "parent-conv",
            "subagent:r2",
            "Fallback fork task",
            SubagentMode::Fork,
            "stub-model",
            &child_session,
        )
        .await
        .unwrap();
    assert_eq!(fallback_msgs[0].role, Role::System);
    assert_eq!(fallback_msgs[0].cache_breakpoint, Some(true));
    assert!(fallback_msgs
        .iter()
        .any(|m| m.content == "Initial question" && m.cache_breakpoint == Some(true)));
    assert_eq!(
        fallback_msgs.last().map(|m| m.content.as_str()),
        Some("Fallback fork task")
    );
}

#[tokio::test]
async fn ownership_enforcement_and_parent_abort_cascade() {
    let (runner, _pool, runtime, conversation, _safety, _reg, _session_ctx) = test_runner(4).await;
    conversation
        .create_user_conversation_with_id("parent-a", "A", "local", "desktop")
        .await
        .unwrap();
    conversation
        .create_user_conversation_with_id("parent-b", "B", "local", "desktop")
        .await
        .unwrap();

    runtime
        .insert_assistant_run(
            "parent-run-a",
            AssistantRunParams {
                session_id: "parent-a",
                conversation_id: "parent-a",
                title: "Parent A",
                input_text: "hi",
                provider: "stub",
                model: "stub-model",
                fallback_profile_id: None,
                origin: RunOriginMetadata::default(),
                parent_session_id: None,
                parent_run_id: None,
                selected_skills: &[],
            },
        )
        .await
        .unwrap();
    runtime
        .insert_assistant_run(
            "child-run-a",
            AssistantRunParams {
                session_id: "subagent:child-run-a",
                conversation_id: "subagent:child-run-a",
                title: "Child A",
                input_text: "work",
                provider: "stub",
                model: "stub-model",
                fallback_profile_id: None,
                origin: RunOriginMetadata {
                    source: Some(SUBAGENT_SOURCE_FRESH.to_owned()),
                },
                parent_session_id: Some("parent-a"),
                parent_run_id: Some("parent-run-a"),
                selected_skills: &[],
            },
        )
        .await
        .unwrap();

    let ctx_a = ToolExecutionContext {
        conversation_id: Some("parent-a".to_owned()),
        ..Default::default()
    };
    let ctx_b = ToolExecutionContext {
        conversation_id: Some("parent-b".to_owned()),
        ..Default::default()
    };

    // Owner sees its subagent; non-owner is rejected on status, wait, and cancel.
    assert_eq!(runner.status(&ctx_a, None).await.unwrap().len(), 1);
    assert!(runner.status(&ctx_b, None).await.unwrap().is_empty());
    assert!(runner.status(&ctx_b, Some("child-run-a")).await.is_err());
    assert!(runner
        .wait_for_runs(&ctx_b, &["child-run-a".to_owned()], 1)
        .await
        .is_err());
    assert!(runner.cancel(&ctx_b, "child-run-a").await.is_err());

    // Parent abort cascades to child cancellation token (the worker transitions the run to Aborted).
    let child_token = runtime.cancellation_token("child-run-a").await;
    assert!(!child_token.is_cancelled());
    runtime.abort_run("parent-run-a").await.unwrap();
    assert!(child_token.is_cancelled());
    assert_eq!(
        runtime.get_run("parent-run-a").await.unwrap().state,
        RunState::Aborted
    );
}

#[tokio::test]
async fn subagent_gate_respects_dynamic_limit() {
    let (_runner, _pool, _runtime, _conv, safety, _reg, _session_ctx) = test_runner(2).await;
    let p1 = safety.subagent_gate.acquire().await;
    let p2 = safety.subagent_gate.acquire().await;
    assert_eq!(safety.subagent_gate.snapshot(), (2, 2));

    let gate = safety.subagent_gate.clone();
    let waiter = tokio::spawn(async move { gate.acquire().await });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!waiter.is_finished());

    let mut limits = safety.limits();
    limits.max_concurrent_subagents = 3;
    safety.set_limits(limits);

    let p3 = tokio::time::timeout(Duration::from_secs(1), waiter)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(safety.subagent_gate.snapshot(), (3, 3));
    drop((p1, p2, p3));
    assert_eq!(safety.subagent_gate.snapshot(), (0, 3));
}

#[tokio::test]
async fn subagent_and_routines_tools_hidden_and_refused_in_subagent_turns() {
    let (runner, pool, _runtime, _conv, _safety, _reg, _session_ctx) = test_runner(2).await;
    let subagent_tool = crate::tools::subagent::SubagentTool::new(runner);
    let tmp = std::env::temp_dir().join(format!("rushdino-subagent-mgr-{}", Uuid::new_v4()));
    let manager = Arc::new(AgentManager::with_pool(pool.clone(), tmp.join("agents")));
    let routines_tool = crate::tools::routines::RoutinesTool::new(pool, manager);

    let parent_ctx = ToolExecutionContext {
        conversation_id: Some("conv-1".to_owned()),
        delegation_depth: 0,
        ..Default::default()
    };
    let child_ctx = ToolExecutionContext {
        conversation_id: Some("subagent:r1".to_owned()),
        delegation_depth: 1,
        turn: Turn::Background,
        ..Default::default()
    };
    let group_ctx = ToolExecutionContext {
        conversation_id: Some("conv-1".to_owned()),
        channel_group: true,
        ..Default::default()
    };

    assert!(subagent_tool.offered(&parent_ctx));
    assert!(!subagent_tool.offered(&child_ctx));
    assert!(!subagent_tool.offered(&group_ctx));
    assert!(subagent_tool
        .execute_with_context(&child_ctx, json!({ "action": "status" }))
        .await
        .is_err());

    assert!(routines_tool.offered(&parent_ctx));
    assert!(!routines_tool.offered(&child_ctx));
    assert!(routines_tool
        .execute_with_context(&child_ctx, json!({ "action": "list" }))
        .await
        .is_err());
}

#[tokio::test]
async fn read_only_preserves_tool_metrics_and_secret_redactor() {
    let (_runner, pool, _runtime, _conv, _safety, registry, _session_ctx) = test_runner(2).await;
    let redactor = Arc::new(rushdino_security::SecretRedactor::new(vec![
        "super-secret-token-value".to_owned(),
    ]));
    let metrics = Arc::new(
        crate::tool_call_metrics::ToolCallMetricsStore::with_redactor(pool, None, redactor),
    );
    let base = SessionToolContext::with_external(registry.enabled_tools(), registry.clone())
        .with_tool_metrics(metrics);
    let ro = SubagentRunner::build_child_session_ctx(&base, true);
    assert!(ro.secret_redactor().is_some());
}

#[tokio::test]
async fn fresh_subagent_omits_ui_action_and_tainted_parent_omits_pins() {
    let (runner, pool, _runtime, _conv, _safety, _reg, session_ctx) = test_runner(2).await;
    sqlx::query(
        "INSERT INTO pinned_instructions (id, text, subject, attribute, created_at, updated_at) \
         VALUES ('pin-1', 'TOP_SECRET_OPERATOR_PIN', 'user', 'response tone', datetime('now'), datetime('now'))",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();

    let child_session = SubagentRunner::build_child_session_ctx(&session_ctx, true);
    let clean_ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        conversation_id: Some("desktop".to_owned()),
        ..Default::default()
    };
    let (clean_msgs, _) = runner
        .prepare_messages(
            &clean_ctx,
            "desktop",
            "subagent:clean",
            "check status",
            SubagentMode::Fresh,
            "stub-model",
            &child_session,
        )
        .await
        .unwrap();
    let clean_sys = &clean_msgs[0].content;
    assert!(
        clean_sys.contains("TOP_SECRET_OPERATOR_PIN"),
        "untainted subagent should receive team pins"
    );
    assert!(
        !clean_sys.contains(rushdino_common::chat_prompt!(desktop.ui_action)),
        "fresh subagent must not include desktop.ui_action"
    );

    let tainted_reads = SourceReads::default();
    tainted_reads.record_outside("web_fetch");
    let tainted_ctx = ToolExecutionContext {
        actor_id: "main".to_owned(),
        conversation_id: Some("desktop".to_owned()),
        source_reads: tainted_reads,
        ..Default::default()
    };
    let (tainted_msgs, _) = runner
        .prepare_messages(
            &tainted_ctx,
            "desktop",
            "subagent:tainted",
            "check status",
            SubagentMode::Fresh,
            "stub-model",
            &child_session,
        )
        .await
        .unwrap();
    assert!(
        !tainted_msgs[0].content.contains("TOP_SECRET_OPERATOR_PIN"),
        "tainted subagent must not receive operator pins"
    );
}

#[tokio::test]
async fn wait_for_runs_returns_immediately_on_parent_cancellation() {
    let (runner, _pool, runtime, conversation, _safety, _reg, _session_ctx) = test_runner(2).await;
    conversation
        .create_user_conversation_with_id("parent-wait", "Parent", "local", "desktop")
        .await
        .unwrap();
    runtime
        .insert_assistant_run(
            "child-wait",
            AssistantRunParams {
                session_id: "subagent:child-wait",
                conversation_id: "subagent:child-wait",
                title: "Child",
                input_text: "work",
                provider: "stub",
                model: "stub-model",
                fallback_profile_id: None,
                origin: RunOriginMetadata {
                    source: Some(SUBAGENT_SOURCE_FRESH.to_owned()),
                },
                parent_session_id: Some("parent-wait"),
                parent_run_id: None,
                selected_skills: &[],
            },
        )
        .await
        .unwrap();

    let token = CancellationToken::new();
    let cancel_soon = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(20)).await;
        cancel_soon.cancel();
    });
    let ctx = ToolExecutionContext {
        conversation_id: Some("parent-wait".to_owned()),
        cancellation_token: Some(token),
        ..Default::default()
    };
    let err = tokio::time::timeout(
        Duration::from_secs(2),
        runner.wait_for_runs(&ctx, &["child-wait".to_owned()], 60),
    )
    .await
    .expect("wait must abort promptly when parent token is cancelled")
    .unwrap_err();
    assert!(err.to_string().contains("parent run was aborted"));
}

#[tokio::test]
async fn subagent_conversation_leaves_background_kind_null() {
    let (_runner, pool, _runtime, conversation, _safety, _reg, _session_ctx) = test_runner(2).await;
    conversation
        .create_user_conversation_with_id("parent-bg", "Parent", "local", "desktop")
        .await
        .unwrap();
    conversation
        .create_subagent_conversation("subagent:bg1", "Child", "parent-bg")
        .await
        .unwrap();
    let (source, bg_kind): (String, Option<String>) = sqlx::query_as(
        "SELECT source, background_kind FROM conversations WHERE id = 'subagent:bg1'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(source, "subagent");
    assert_eq!(bg_kind, None);
}

#[tokio::test]
async fn subagent_run_guard_fails_run_when_dropped_armed_and_noop_when_disarmed() {
    let (_runner, pool, runtime, conversation, _safety, _reg, _session_ctx) = test_runner(2).await;
    conversation
        .create_user_conversation_with_id("parent-guard", "Parent", "local", "desktop")
        .await
        .unwrap();
    conversation
        .create_subagent_conversation("subagent:g-armed", "Armed", "parent-guard")
        .await
        .unwrap();
    conversation
        .create_subagent_conversation("subagent:g-disarmed", "Disarmed", "parent-guard")
        .await
        .unwrap();
    for (rid, cid) in [
        ("g-armed", "subagent:g-armed"),
        ("g-disarmed", "subagent:g-disarmed"),
    ] {
        runtime
            .insert_assistant_run(
                rid,
                AssistantRunParams {
                    session_id: cid,
                    conversation_id: cid,
                    title: rid,
                    input_text: "task",
                    provider: "stub",
                    model: "stub-model",
                    fallback_profile_id: None,
                    origin: RunOriginMetadata {
                        source: Some(SUBAGENT_SOURCE_FRESH.to_owned()),
                    },
                    parent_session_id: Some("parent-guard"),
                    parent_run_id: None,
                    selected_skills: &[],
                },
            )
            .await
            .unwrap();
    }

    {
        let _guard = SubagentRunGuard::new(runtime.clone(), "g-armed".to_owned());
        // Dropped while armed.
    }
    {
        let mut guard = SubagentRunGuard::new(runtime.clone(), "g-disarmed".to_owned());
        guard.disarm();
    }

    tokio::time::sleep(Duration::from_millis(50)).await;
    let armed_state: String =
        sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id = 'g-armed'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    let disarmed_state: String =
        sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id = 'g-disarmed'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(armed_state, "failed");
    assert_eq!(disarmed_state, "queued");
}

#[tokio::test]
async fn fork_child_context_sets_prompt_cache_key_override_and_read_only_flag() {
    let parent = ToolExecutionContext {
        actor_id: "main".to_owned(),
        actor_is_main: true,
        conversation_id: Some("parent-cache-conv".to_owned()),
        ..Default::default()
    };
    let lazy_pool = Arc::new(
        sqlx::sqlite::SqlitePoolOptions::new()
            .connect_lazy("sqlite::memory:")
            .unwrap(),
    );
    let fork_ctx = SubagentRunner::build_child_context(
        &parent,
        "subagent:fork-1",
        "fork-1",
        SubagentMode::Fork,
        true,
        Arc::new(test_provider()),
        "stub-model",
        CancellationToken::new(),
        lazy_pool.clone(),
    );
    assert_eq!(
        fork_ctx.prompt_cache_key_override.as_deref(),
        Some("parent-cache-conv")
    );
    assert!(fork_ctx.subagent_read_only);

    let fresh_ctx = SubagentRunner::build_child_context(
        &parent,
        "subagent:fresh-1",
        "fresh-1",
        SubagentMode::Fresh,
        false,
        Arc::new(test_provider()),
        "stub-model",
        CancellationToken::new(),
        lazy_pool,
    );
    assert!(fresh_ctx.prompt_cache_key_override.is_none());
    assert!(!fresh_ctx.subagent_read_only);
}
