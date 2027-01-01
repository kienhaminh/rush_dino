mod common;

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use common::{MockModel, text_chunk, tool_chunk, user};
use rushdino_agent::provider::types::ToolDefinition;
use rushdino_agent::react_loop::{
    LoopConfig, LoopEvent, StopReason, ToolExecutor, ToolOutput, run,
};
use rushdino_common::models::{Role, ToolCall};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

struct MockTools {
    outputs: Mutex<VecDeque<ToolOutput>>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl MockTools {
    fn new(outputs: Vec<ToolOutput>) -> (Self, Arc<Mutex<Vec<String>>>) {
        let calls = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                outputs: Mutex::new(outputs.into()),
                calls: Arc::clone(&calls),
            },
            calls,
        )
    }
}

#[async_trait]
impl ToolExecutor for MockTools {
    fn definitions(&self) -> Vec<ToolDefinition> {
        vec![ToolDefinition {
            name: "read".into(),
            description: "Read a file".into(),
            parameters: serde_json::json!({"type": "object"}),
        }]
    }

    async fn execute(&self, call: &ToolCall) -> ToolOutput {
        self.calls.lock().unwrap().push(call.name.clone());
        self.outputs
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected tool call")
    }
}

#[tokio::test]
async fn direct_answer_without_tools() {
    let (model, _) = MockModel::new(vec![text_chunk("Hello")]);
    let (tools, calls) = MockTools::new(vec![]);
    let out = run(
        &model,
        &tools,
        user("hi"),
        &LoopConfig::default(),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(out.response.content, "Hello");
    assert_eq!(out.steps, 0);
    assert_eq!(out.stop_reason, StopReason::Completed);
    assert!(calls.lock().unwrap().is_empty());
    assert_eq!(out.usage.total_tokens, 15);
}

#[tokio::test]
async fn think_act_observe_loop_completes() {
    let (model, _) = MockModel::new(vec![
        tool_chunk("c1", "read", serde_json::json!({"path": "a.txt"})),
        text_chunk("File says ok"),
    ]);
    let (tools, calls) = MockTools::new(vec![ToolOutput::ok("ok")]);
    let out = run(
        &model,
        &tools,
        user("read a.txt"),
        &LoopConfig::default(),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(out.response.content, "File says ok");
    assert_eq!(out.steps, 1);
    assert_eq!(out.stop_reason, StopReason::Completed);
    assert_eq!(calls.lock().unwrap().as_slice(), ["read"]);
    assert_eq!(out.usage.total_tokens, 30);
}

#[tokio::test]
async fn soft_tool_error_lets_model_recover_or_ask_user() {
    let (model, seen) = MockModel::new(vec![
        tool_chunk("c1", "read", serde_json::json!({"path": "secret.env"})),
        text_chunk("Cannot read that file. Want another?"),
    ]);
    let (tools, _) = MockTools::new(vec![ToolOutput::err("access denied")]);
    let out = run(
        &model,
        &tools,
        user("check secret.env"),
        &LoopConfig::default(),
        None,
        None,
    )
    .await
    .unwrap();
    assert_eq!(out.response.content, "Cannot read that file. Want another?");
    let second_req = &seen.lock().unwrap()[1];
    assert!(
        second_req
            .messages
            .iter()
            .any(|m| m.role == Role::Tool && m.content == "[tool_error:read] access denied")
    );
}

#[tokio::test]
async fn max_steps_stops_cleanly_without_injecting_prompts() {
    let (model, seen) = MockModel::new(vec![tool_chunk(
        "c1",
        "read",
        serde_json::json!({"path": "1.txt"}),
    )]);
    let (tools, calls) = MockTools::new(vec![ToolOutput::ok("one")]);
    let cfg = LoopConfig {
        max_steps: 1,
        ..Default::default()
    };
    let out = run(&model, &tools, user("work"), &cfg, None, None)
        .await
        .unwrap();
    assert_eq!(out.stop_reason, StopReason::MaxSteps);
    assert_eq!(out.steps, 1);
    assert_eq!(calls.lock().unwrap().len(), 1);
    assert_eq!(seen.lock().unwrap().len(), 1);
    assert!(out.messages.iter().all(|m| m.is_ephemeral != Some(true)));
}

#[tokio::test]
async fn emits_draft_reset_tool_and_text_events() {
    let (model, _) = MockModel::new(vec![
        tool_chunk("c1", "read", serde_json::json!({"path": "a.txt"})),
        text_chunk("Done"),
    ]);
    let (tools, _) = MockTools::new(vec![ToolOutput::ok("ok")]);
    let (tx, mut rx) = mpsc::channel(16);

    let out = run(
        &model,
        &tools,
        user("read a.txt"),
        &LoopConfig::default(),
        None,
        Some(&tx),
    )
    .await
    .unwrap();
    drop(tx);

    let mut events = Vec::new();
    while let Some(ev) = rx.recv().await {
        events.push(ev);
    }

    assert_eq!(out.response.content, "Done");
    assert_eq!(events.len(), 4);
    assert!(matches!(events[0], LoopEvent::DraftReset));
    assert!(matches!(
        &events[1],
        LoopEvent::ToolStart { id, name, .. } if id == "c1" && name == "read"
    ));
    assert!(matches!(
        &events[2],
        LoopEvent::ToolEnd { id, name, output, is_error }
            if id == "c1" && name == "read" && output == "ok" && !is_error
    ));
    assert!(matches!(
        &events[3],
        LoopEvent::TextDelta(text) if text == "Done"
    ));
}

#[tokio::test]
async fn cancellation_token_stops_run() {
    let (model, seen) = MockModel::new(vec![]);
    let (tools, _) = MockTools::new(vec![]);
    let cancel = CancellationToken::new();
    cancel.cancel();

    let err = run(
        &model,
        &tools,
        user("hi"),
        &LoopConfig::default(),
        Some(&cancel),
        None,
    )
    .await
    .unwrap_err();

    assert!(seen.lock().unwrap().is_empty());
    assert!(err.to_string().contains("cancelled"));
}
