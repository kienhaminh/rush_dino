mod common;

use std::sync::Arc;

use common::{MockModel, TempDir, dino, tool_chunk};
use rushdino_agent::provider::types::{ChatChunk, Usage};
use rushdino_agent::{
    react_loop::{LoopConfig, ToolExecutor},
    session::{CompactionConfig, Session, SessionStore},
    tools::{BasicToolsConfig, basic_registry},
    trace::{MetricsQuery, TraceQuery, TraceScope, TraceStore},
};
use serde_json::json;

fn cached_text_chunk(text: &str, prompt: u32, completion: u32, cache_read: u32) -> ChatChunk {
    ChatChunk {
        delta: text.into(),
        usage: Some(Usage {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: prompt + completion,
            cache_read_tokens: Some(cache_read),
            cache_write_tokens: Some(prompt.saturating_sub(cache_read)),
            context_tokens: Some(prompt + completion),
        }),
        finish_reason: Some("stop".into()),
        ..ChatChunk::end()
    }
}

#[tokio::test]
async fn trace_scope_records_turn_llm_and_tool_spans_with_usage_and_bot_id() {
    let dir = TempDir::new("trace-turn");
    std::fs::write(dir.0.join("note.txt"), "hello rust").unwrap();

    let session_store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let traces = TraceStore::from_pool(session_store.pool().clone())
        .await
        .unwrap();
    let tools = basic_registry(BasicToolsConfig::new(dir.0.clone()));
    let (model, _) = MockModel::new(vec![
        tool_chunk("call_1", "read_file", json!({ "path": "note.txt" })),
        cached_text_chunk("File says hello rust", 1000, 40, 800),
    ]);
    let model = Arc::new(model);

    let trace = TraceScope::start(
        traces.clone(),
        "turn",
        "coder",
        Some("conv-1"),
        Some("Read note.txt"),
    )
    .await
    .unwrap();
    let traced_model = trace.wrap_model(
        model,
        Some("anthropic".into()),
        Some("claude-opus-5-5".into()),
    );
    let traced_tools = trace.wrap_tools(tools);

    let mut session = Session::open("conv-1", &dino(), session_store)
        .await
        .unwrap()
        .with_bot_id("coder");
    let outcome = session
        .send(
            "Read note.txt",
            &traced_model,
            &traced_tools,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();
    let trace_id = trace.trace_id().to_owned();
    trace.finish_ok(Some(&outcome.response.content)).await;

    let detail = traces.get_trace(&trace_id).await.unwrap().unwrap();
    assert_eq!(detail.spans.len(), 4); // root turn + 2 llm_calls + 1 tool_call
    assert!(detail.spans.iter().all(|s| s.bot_id == "coder"));
    assert!(
        detail
            .spans
            .iter()
            .all(|s| s.conversation_id.as_deref() == Some("conv-1"))
    );

    let root = detail
        .spans
        .iter()
        .find(|s| s.parent_span_id.is_none())
        .unwrap();
    assert_eq!(root.kind, "turn");
    assert_eq!(root.status, "ok");
    assert!(root.duration_ms.is_some());

    let tool_span = detail.spans.iter().find(|s| s.kind == "tool_call").unwrap();
    assert_eq!(tool_span.name, "read_file");
    assert_eq!(tool_span.status, "ok");
    assert_eq!(
        tool_span.parent_span_id.as_deref(),
        Some(root.span_id.as_str())
    );

    let llm_spans: Vec<_> = detail
        .spans
        .iter()
        .filter(|s| s.kind == "llm_call")
        .collect();
    assert_eq!(llm_spans.len(), 2);
    assert_eq!(llm_spans[1].provider.as_deref(), Some("anthropic"));
    assert_eq!(llm_spans[1].model.as_deref(), Some("claude-opus-5-5"));
    assert_eq!(llm_spans[1].prompt_tokens, Some(1000));
    assert_eq!(llm_spans[1].completion_tokens, Some(40));
    assert_eq!(llm_spans[1].cache_read_tokens, Some(800));
    assert_eq!(llm_spans[1].cache_write_tokens, Some(200));
}

#[tokio::test]
async fn trace_scope_records_compaction_cache_metrics_and_discards_skipped_root() {
    let dir = TempDir::new("trace-compact");
    let session_store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let traces = TraceStore::from_pool(session_store.pool().clone())
        .await
        .unwrap();
    let tools = basic_registry(BasicToolsConfig::new(dir.0.clone()));
    let tool_defs = tools.definitions();
    let (model, _) = MockModel::new(vec![
        cached_text_chunk("Reply 1", 200, 20, 0),
        cached_text_chunk("Reply 2", 400, 20, 200),
        cached_text_chunk("Warm compacted summary.", 500, 30, 450),
    ]);
    let model = Arc::new(model);

    let mut session = Session::open("conv-compact", &dino(), session_store)
        .await
        .unwrap();
    session
        .send(
            "Turn 1",
            model.as_ref(),
            &tools,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();
    session
        .send(
            "Turn 2",
            model.as_ref(),
            &tools,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();

    // Skipped compaction discards its empty root span.
    let skipped = TraceScope::start(
        traces.clone(),
        "compaction",
        "main",
        Some("conv-compact"),
        None,
    )
    .await
    .unwrap();
    let skipped_id = skipped.trace_id().to_owned();
    skipped.discard().await;
    assert!(traces.get_trace(&skipped_id).await.unwrap().is_none());

    // Actual compaction records an llm_call span with prompt-cache read tokens.
    let compact_trace = TraceScope::start(
        traces.clone(),
        "compaction",
        "main",
        Some("conv-compact"),
        None,
    )
    .await
    .unwrap();
    let traced_model =
        compact_trace.wrap_model(model, Some("openai".into()), Some("gpt-6.3-astra".into()));
    let compacted = session
        .compact_with_tools(
            &traced_model,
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
    let compact_trace_id = compact_trace.trace_id().to_owned();
    compact_trace.finish_ok(None).await;

    let detail = traces.get_trace(&compact_trace_id).await.unwrap().unwrap();
    assert_eq!(detail.spans.len(), 2);
    let llm = detail.spans.iter().find(|s| s.kind == "llm_call").unwrap();
    assert_eq!(llm.name, "compaction");
    assert_eq!(llm.prompt_tokens, Some(500));
    assert_eq!(llm.cache_read_tokens, Some(450));
}

#[tokio::test]
async fn trace_store_filters_traces_and_aggregates_metrics_by_bot_model_and_kind() {
    let dir = TempDir::new("trace-metrics");
    let session_store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let traces = TraceStore::from_pool(session_store.pool().clone())
        .await
        .unwrap();
    let tools = basic_registry(BasicToolsConfig::new(dir.0.clone()));

    // Bot 1 ("main") succeeds with 80% cache hit.
    let (m1, _) = MockModel::new(vec![cached_text_chunk("Done", 1000, 100, 800)]);
    let t1 = TraceScope::start(traces.clone(), "turn", "main", Some("desktop"), Some("hi"))
        .await
        .unwrap();
    let tm1 = t1.wrap_model(
        Arc::new(m1),
        Some("anthropic".into()),
        Some("claude-opus-5-5".into()),
    );
    let mut s1 = Session::open("desktop", &dino(), session_store.clone())
        .await
        .unwrap();
    s1.send("hi", &tm1, &tools, &LoopConfig::default(), None, None)
        .await
        .unwrap();
    t1.finish_ok(Some("Done")).await;

    // Bot 2 ("coder") executes a failing tool call and ends with error.
    let (m2, _) = MockModel::new(vec![
        tool_chunk("call_missing", "read_file", json!({ "path": "nope.txt" })),
        cached_text_chunk("Missing", 500, 50, 200),
    ]);
    let t2 = TraceScope::start(
        traces.clone(),
        "turn",
        "coder",
        Some("bot:coder"),
        Some("read"),
    )
    .await
    .unwrap();
    let tm2 = t2.wrap_model(
        Arc::new(m2),
        Some("openai".into()),
        Some("gpt-6.3-astra".into()),
    );
    let tt2 = t2.wrap_tools(tools);
    let mut s2 = Session::open("bot:coder", &dino(), session_store)
        .await
        .unwrap()
        .with_bot_id("coder");
    s2.send("read", &tm2, &tt2, &LoopConfig::default(), None, None)
        .await
        .unwrap();
    t2.finish_err("file missing", Some("tool_error")).await;

    // Filter traces by botId and status.
    let all = traces.list_traces(&TraceQuery::default()).await.unwrap();
    assert_eq!(all.total, 2);
    let coder_only = traces
        .list_traces(&TraceQuery {
            bot_id: Some("coder".into()),
            status: Some("error".into()),
            ..TraceQuery::default()
        })
        .await
        .unwrap();
    assert_eq!(coder_only.total, 1);
    assert_eq!(coder_only.items[0].bot_id, "coder");
    assert_eq!(
        coder_only.items[0].failure_class.as_deref(),
        Some("tool_error")
    );

    // Aggregated metrics across both bots.
    let metrics = traces.metrics(&MetricsQuery::default()).await.unwrap();
    assert_eq!(metrics.llm_calls, 3); // 1 for main + 2 for coder
    assert_eq!(metrics.tool_calls, 1);
    assert_eq!(metrics.tool_errors, 1);
    assert_eq!(metrics.failed_traces, 1);
    assert_eq!(metrics.prompt_tokens, 1510); // 1000 + 10 (tool_chunk) + 500
    assert_eq!(metrics.cache_read_tokens, 1000); // 800 + 200
    assert!(metrics.cache_hit_rate.unwrap() > 0.65 && metrics.cache_hit_rate.unwrap() < 0.67);
    assert_eq!(metrics.by_bot.len(), 2);
    assert_eq!(metrics.by_model.len(), 2);
    assert_eq!(metrics.by_kind.len(), 1); // both root traces are "turn"
}
