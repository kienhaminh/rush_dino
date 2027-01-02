use crate::common::{MockModel, dino, text_chunk, tool_chunk};
use async_trait::async_trait;
use rushdino_agent::provider::types::ToolDefinition;
use rushdino_agent::{
    react_loop::{self, LoopConfig, ToolExecutor, ToolOutput},
    session::{
        CompactionConfig, Session, SessionStore,
        compaction::{compact_history, safe_split_index},
    },
    tool_registry::ToolRegistry,
};
use rushdino_common::models::{Message, Role, ToolCall};
use serde_json::json;

#[test]
fn safe_split_index_never_separates_tool_call_from_tool_result() {
    let assistant_with_call = Message {
        tool_calls: Some(vec![ToolCall {
            id: "c1".into(),
            name: "read_file".into(),
            arguments: json!({"path": "a.txt"}),
        }]),
        ..Message::new("m3", Role::Assistant, "")
    };
    let history = vec![
        Message::new("m1", Role::User, "first"),
        Message::new("m2", Role::Assistant, "ok"),
        assistant_with_call,
        Message::new("c1", Role::Tool, "file contents"),
        Message::new("m5", Role::Assistant, "done"),
    ];

    // keep_recent=2 would naively cut at index 3 (before Role::Tool), leaving m3/c1 split.
    // safe_split_index must step back to index 2 so m3 + c1 stay together.
    assert_eq!(safe_split_index(&history, 2), 2);
    // keep_recent=1 would cut at index 4 (after Role::Tool), which is already clean.
    assert_eq!(safe_split_index(&history, 1), 4);
    // keep_recent >= len leaves nothing to compact.
    assert_eq!(safe_split_index(&history, 5), 0);
}

#[tokio::test]
async fn compact_history_skips_when_below_threshold() {
    let (model, seen) = MockModel::new(vec![]);
    let history = vec![
        Message::new("m1", Role::User, "hi"),
        Message::new("m2", Role::Assistant, "hello"),
    ];
    let cfg = CompactionConfig {
        max_tokens: 10_000,
        keep_recent: 1,
        ..CompactionConfig::default()
    };

    let res = compact_history(&model, None, &history, &cfg).await.unwrap();
    assert!(res.is_none());
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn compact_history_summarizes_prefix_and_folds_previous_summary() {
    let (model, seen) = MockModel::new(vec![text_chunk("User builds RushDino in Rust.")]);
    let history = vec![
        Message::new("m1", Role::User, "We are rewriting RushDino core in Rust."),
        Message::new("m2", Role::Assistant, "Got it, starting fresh."),
        Message::new("m3", Role::User, "Next add compaction."),
        Message::new("m4", Role::Assistant, "Sure."),
    ];
    let cfg = CompactionConfig {
        max_tokens: 1,
        keep_recent: 2,
        model: Some("fast-model".into()),
        ..CompactionConfig::default()
    };

    let res = compact_history(&model, Some("Earlier note."), &history, &cfg)
        .await
        .unwrap()
        .expect("should compact");

    assert_eq!(res.compacted_count, 2);
    assert_eq!(res.state.upto_message_id, "m2");
    assert_eq!(res.state.summary, "User builds RushDino in Rust.");
    assert_eq!(res.remaining.len(), 2);
    assert_eq!(res.remaining[0].id, "m3");

    let req = &seen.lock().unwrap()[0];
    assert_eq!(req.model.as_deref(), Some("fast-model"));
    assert!(req.tools.is_none());
    assert!(req.messages[1].content.contains("Earlier note."));
    assert!(req.messages[1].content.contains("rewriting RushDino core"));
}

#[tokio::test]
async fn session_compact_trims_active_context_while_preserving_full_transcript() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let tools = ToolRegistry::new();
    let (model, seen) = MockModel::new(vec![
        text_chunk("Reply 1"),
        text_chunk("Reply 2"),
        text_chunk("Summary of turn 1"),
        text_chunk("Reply 3 using summary"),
    ]);

    let mut session = Session::open("s-compact", &dino(), store.clone())
        .await
        .unwrap();
    session
        .send(
            "Turn 1 long message",
            &model,
            &tools,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();
    session
        .send(
            "Turn 2 recent message",
            &model,
            &tools,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();

    let compacted = session
        .compact(
            &model,
            &CompactionConfig {
                max_tokens: 1,
                keep_recent: 2,
                ..CompactionConfig::default()
            },
        )
        .await
        .unwrap();
    assert!(compacted);
    assert_eq!(session.history().len(), 2);
    assert_eq!(session.compaction().unwrap().summary, "Summary of turn 1");

    // Reopening for model context returns only the summary + last 2 messages.
    let loaded = store.load("s-compact").await.unwrap();
    assert_eq!(
        loaded.compaction.as_ref().unwrap().summary,
        "Summary of turn 1"
    );
    assert_eq!(loaded.messages.len(), 2);
    assert_eq!(loaded.messages[0].content, "Turn 2 recent message");

    // Multi-device UI pagination still sees all 4 original messages across cursor pages.
    let page2 = store.load_full_history("s-compact", None, 2).await.unwrap();
    assert_eq!(page2.len(), 2);
    assert_eq!(page2[0].message.content, "Turn 2 recent message");
    assert_eq!(page2[1].message.content, "Reply 2");

    let page1 = store
        .load_full_history("s-compact", Some(page2[0].seq), 10)
        .await
        .unwrap();
    assert_eq!(page1.len(), 2);
    assert_eq!(page1[0].message.content, "Turn 1 long message");
    assert_eq!(page1[1].message.content, "Reply 1");

    // Next turn sends [System, Summary, Turn2 User, Turn2 Assistant, Turn3 User].
    session
        .send("Turn 3", &model, &tools, &LoopConfig::default(), None, None)
        .await
        .unwrap();
    {
        let seen_guard = seen.lock().unwrap();
        let turn3_req = &seen_guard[3];
        assert_eq!(turn3_req.messages.len(), 5);
        assert!(turn3_req.messages[1].content.contains("Summary of turn 1"));
        assert_eq!(turn3_req.messages[1].cache_breakpoint, Some(true));
    }

    // Reopening from store restores compaction summary + post-compaction messages only.
    let reopened = Session::open("s-compact", &dino(), store).await.unwrap();
    assert_eq!(reopened.compaction().unwrap().summary, "Summary of turn 1");
    assert_eq!(reopened.history().len(), 4);
}

#[tokio::test]
async fn session_compact_with_tools_reuses_exact_warm_prefix_and_prompt_cache_key() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let tools = rushdino_agent::tools::basic_registry(
        rushdino_agent::tools::BasicToolsConfig::new(std::env::temp_dir()),
    );
    let tool_defs = rushdino_agent::react_loop::ToolExecutor::definitions(&tools);
    let (model, seen) = MockModel::new(vec![
        text_chunk("Reply 1"),
        text_chunk("Reply 2"),
        text_chunk("Warm-cache summary of earlier turns."),
    ]);

    let mut session = Session::open("s-warm-cache", &dino(), store)
        .await
        .unwrap()
        .with_memory_context(Some("[Long-term memory]\n- User prefers Rust".into()))
        .with_skills_context(Some(
            "[Available skills]\n- skill-creator: create skills".into(),
        ));

    session
        .send("Turn 1", &model, &tools, &LoopConfig::default(), None, None)
        .await
        .unwrap();
    session
        .send("Turn 2", &model, &tools, &LoopConfig::default(), None, None)
        .await
        .unwrap();

    let compacted = session
        .compact_with_tools(
            &model,
            Some(&tool_defs),
            &CompactionConfig {
                max_tokens: 1,
                keep_recent: 2,
                ..CompactionConfig::default()
            },
        )
        .await
        .unwrap();
    assert!(compacted);

    let reqs = seen.lock().unwrap();
    let turn2_req = &reqs[1];
    let compact_req = &reqs[2];

    // Both regular turn and warm-cache compaction stamp the session ID as prompt_cache_key.
    assert_eq!(turn2_req.prompt_cache_key.as_deref(), Some("s-warm-cache"));
    assert_eq!(
        compact_req.prompt_cache_key.as_deref(),
        Some("s-warm-cache")
    );
    // Compaction keeps tools[], tool_choice (tools_off=false), and thinking_level identical to
    // the warm turn so Anthropic/OpenAI keep all cached message blocks valid.
    assert_eq!(
        compact_req
            .tools
            .as_deref()
            .unwrap()
            .iter()
            .map(|t| &t.name)
            .collect::<Vec<_>>(),
        turn2_req
            .tools
            .as_deref()
            .unwrap()
            .iter()
            .map(|t| &t.name)
            .collect::<Vec<_>>()
    );
    assert!(!compact_req.tools_off);
    assert_eq!(compact_req.thinking_level, turn2_req.thinking_level);
    // Every prefix message from Turn 2 appears identically at the start of the compaction request.
    for i in 0..turn2_req.messages.len() {
        assert_eq!(
            compact_req.messages[i].content, turn2_req.messages[i].content,
            "compaction prefix diverged at index {i}"
        );
    }
    assert!(
        compact_req
            .messages
            .last()
            .unwrap()
            .content
            .contains("[Compaction]")
    );
}

struct BigOutputTool {
    output: String,
}

#[async_trait]
impl ToolExecutor for BigOutputTool {
    fn definitions(&self) -> Vec<ToolDefinition> {
        vec![ToolDefinition {
            name: "read_log".into(),
            description: "Reads a large log".into(),
            parameters: json!({"type": "object"}),
        }]
    }

    async fn execute(&self, _call: &ToolCall) -> ToolOutput {
        ToolOutput::ok(self.output.clone())
    }
}

#[test]
fn context_window_cap_and_threshold_scale_by_model_window() {
    // Models larger than 500k are clamped to the 500k ceiling.
    assert_eq!(CompactionConfig::effective_window(Some(1_050_000)), 500_000);
    assert_eq!(CompactionConfig::effective_window(Some(1_000_000)), 500_000);
    assert_eq!(CompactionConfig::effective_window(Some(500_000)), 500_000);
    // Smaller models retain their exact reported context window.
    assert_eq!(CompactionConfig::effective_window(Some(200_000)), 200_000);
    assert_eq!(CompactionConfig::effective_window(Some(32_000)), 32_000);
    // Missing or zero windows fall back safely to 128k.
    assert_eq!(CompactionConfig::effective_window(None), 128_000);
    assert_eq!(CompactionConfig::effective_window(Some(0)), 128_000);

    // Thresholds are 80% of the effective window.
    assert_eq!(
        CompactionConfig::for_context_window(Some(1_050_000)).max_tokens,
        400_000
    );
    assert_eq!(
        CompactionConfig::for_context_window(Some(32_000)).max_tokens,
        25_600
    );
    assert_eq!(
        CompactionConfig::for_context_window(None).max_tokens,
        102_400
    );
}

#[tokio::test]
async fn session_respond_compacts_mid_loop_when_tool_output_exceeds_threshold() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let tools = BigOutputTool {
        output: "log line with lots of detail ".repeat(80),
    };
    let (model, seen) = MockModel::new(vec![
        tool_chunk("call-big-1", "read_log", json!({})),
        text_chunk("Mid-loop summary: log showed database timeout on shard 3."),
        text_chunk("Shard 3 timed out."),
    ]);

    let mut session = Session::open("s-mid-loop", &dino(), store.clone())
        .await
        .unwrap();
    let cfg = LoopConfig {
        compact_threshold: Some(120),
        ..LoopConfig::default()
    };

    let outcome = session
        .send("Investigate the log", &model, &tools, &cfg, None, None)
        .await
        .unwrap();
    assert_eq!(outcome.response.content, "Shard 3 timed out.");

    {
        let reqs = seen.lock().unwrap();
        // Request 0: step 1 tool call, Request 1: warm-cache mid-loop compaction, Request 2: final answer.
        assert_eq!(reqs.len(), 3);
        assert!(
            reqs[1]
                .messages
                .last()
                .unwrap()
                .content
                .contains("[Compaction]")
        );
        assert_eq!(reqs[1].prompt_cache_key.as_deref(), Some("s-mid-loop"));
        assert!(reqs[1].tools.as_deref().is_some_and(|t| !t.is_empty()));

        // Request 2 sees the compacted summary instead of the huge raw tool output.
        assert!(reqs[2].messages.iter().any(|m| {
            m.content
                .contains("Mid-loop summary: log showed database timeout")
        }));
        assert!(
            !reqs[2]
                .messages
                .iter()
                .any(|m| m.content.contains("log line with lots of detail"))
        );
    }

    // Full uncompacted transcript remains intact in SQLite, while reopening restores checkpoint.
    let full = store
        .load_full_history("s-mid-loop", None, 100)
        .await
        .unwrap();
    assert_eq!(full.len(), 4);
    let reopened = Session::open("s-mid-loop", &dino(), store).await.unwrap();
    assert_eq!(
        reopened.compaction().unwrap().summary,
        "Mid-loop summary: log showed database timeout on shard 3."
    );
}

#[tokio::test]
async fn session_compaction_keeps_leading_assistant_tool_pair_intact() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let tools = BigOutputTool {
        output: "short result".into(),
    };
    let (model, seen) = MockModel::new(vec![
        tool_chunk("c-keep", "read_log", json!({})),
        text_chunk("Done reading."),
        text_chunk("Summary before tool round."),
        text_chunk("Follow-up answer."),
    ]);

    let mut session = Session::open("s-tool-head", &dino(), store).await.unwrap();
    session
        .send(
            "Please inspect the log",
            &model,
            &tools,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();

    // History is [User, Assistant(tool_calls), Tool(c-keep), Assistant("Done reading.")].
    // keep_recent=3 leaves [Assistant(tool_calls), Tool(c-keep), Assistant("Done reading.")].
    let compacted = session
        .compact(
            &model,
            &CompactionConfig {
                max_tokens: 1,
                keep_recent: 3,
                ..CompactionConfig::default()
            },
        )
        .await
        .unwrap();
    assert!(compacted);
    assert_eq!(session.history().len(), 3);
    assert!(session.history()[0].tool_calls.is_some());

    // Next turn must include [System, Summary(User), Assistant(tool_calls), Tool(c-keep), ...],
    // never dropping the leading Assistant(tool_calls) and orphaning Role::Tool.
    session
        .send(
            "Anything else?",
            &model,
            &tools,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();
    let reqs = seen.lock().unwrap();
    let next_req = reqs.last().unwrap();
    let assistant_idx = next_req
        .messages
        .iter()
        .position(|m| m.role == Role::Assistant && m.tool_calls.is_some())
        .expect("leading assistant tool_calls must not be dropped after summary");
    assert_eq!(next_req.messages[assistant_idx + 1].role, Role::Tool);
}

#[tokio::test]
async fn standalone_react_loop_compacts_mid_loop_for_background_runs() {
    let tools = BigOutputTool {
        output: "dream session transcript chunk ".repeat(80),
    };
    let (model, seen) = MockModel::new(vec![
        tool_chunk("d1", "read_log", json!({})),
        text_chunk("Dream summary: user prefers concise Vietnamese replies."),
        text_chunk("Consolidated 1 rule."),
    ]);
    let messages = vec![
        Message::new("sys", Role::System, "You are the nightly dreamer."),
        Message::new("u1", Role::User, "Review recent sessions."),
    ];
    let cfg = LoopConfig {
        compact_threshold: Some(120),
        ..LoopConfig::default()
    };

    let outcome = react_loop::run(&model, &tools, messages, &cfg, None, None)
        .await
        .unwrap();
    assert_eq!(outcome.response.content, "Consolidated 1 rule.");

    let reqs = seen.lock().unwrap();
    assert_eq!(reqs.len(), 3);
    assert!(
        reqs[1]
            .messages
            .last()
            .unwrap()
            .content
            .contains("[Compaction]")
    );
    assert_eq!(reqs[2].messages[0].role, Role::System);
    assert!(reqs[2].messages.iter().any(|m| {
        m.content
            .contains("Dream summary: user prefers concise Vietnamese replies.")
    }));
    assert!(
        !reqs[2]
            .messages
            .iter()
            .any(|m| m.content.contains("dream session transcript chunk"))
    );
}
