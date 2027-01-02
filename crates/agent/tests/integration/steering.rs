use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use crate::common::{MockModel, TempDir, dino, text_chunk, tool_chunk};
use async_trait::async_trait;
use rushdino_agent::provider::types::{ChatChunk, ToolDefinition};
use rushdino_agent::{
    react_loop::{LoopConfig, LoopEvent, ToolExecutor, ToolOutput},
    session::{Session, SessionStore},
    steering::{SteeringInbox, TriageDecision, triage_message},
    tool_registry::Tool,
    tools::{BashTool, WriteFileTool},
};
use rushdino_common::models::{Message, Role, ToolCall};
use serde_json::json;
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

struct GatedTools {
    entered: Arc<Notify>,
    release: Arc<Notify>,
    calls: Arc<AtomicUsize>,
    on_first_call: Option<Box<dyn Fn() + Send + Sync>>,
}

#[async_trait]
impl ToolExecutor for GatedTools {
    fn definitions(&self) -> Vec<ToolDefinition> {
        vec![
            ToolDefinition {
                name: "slow_op".into(),
                description: "Slow operation".into(),
                parameters: json!({ "type": "object", "properties": {} }),
            },
            ToolDefinition {
                name: "second_op".into(),
                description: "Second operation".into(),
                parameters: json!({ "type": "object", "properties": {} }),
            },
        ]
    }

    async fn execute(&self, _call: &ToolCall) -> ToolOutput {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            if let Some(cb) = &self.on_first_call {
                cb();
            }
            self.entered.notify_one();
            self.release.notified().await;
        }
        ToolOutput::ok("tool done")
    }
}

#[test]
fn steering_inbox_closing_barrier_prevents_lost_messages() {
    let inbox = SteeringInbox::new();
    let msg = Message::new("m1", Role::User, "Wait, keep comments");
    let seq = inbox.push(msg.clone()).unwrap();
    assert!(inbox.has_pending());
    assert!(!inbox.is_drained(seq));

    // Closing barrier refuses to close while a message is still unread.
    let pending = inbox.try_close().unwrap_err();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].id, "m1");
    assert!(inbox.is_drained(seq));

    // Once empty, closing barrier succeeds and rejects subsequent pushes.
    assert!(inbox.try_close().is_ok());
    let late = Message::new("m2", Role::User, "Next turn");
    assert!(inbox.push(late).is_none());
}

#[tokio::test]
async fn session_respond_drains_steered_message_after_tool_without_duplicating_storage() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let inbox = SteeringInbox::new();
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let calls = Arc::new(AtomicUsize::new(0));

    let (model, seen) = MockModel::new(vec![
        tool_chunk("call_1", "slow_op", json!({})),
        text_chunk("Done with both requests."),
    ]);

    let mut session = Session::open("s-steer", &dino(), store.clone())
        .await
        .unwrap();
    session.push_user_message("Start work").await.unwrap();

    // Simulate user steering while `slow_op` is in flight: pre-persist user message, push to inbox.
    let store_bg = store.clone();
    let inbox_bg = inbox.clone();
    let entered_bg = Arc::clone(&entered);
    let release_bg = Arc::clone(&release);
    tokio::spawn(async move {
        entered_bg.notified().await;
        let steered = Message::new("steer-msg-1", Role::User, "Also keep Vietnamese comments");
        store_bg
            .append_for_bot("s-steer", "main", std::slice::from_ref(&steered))
            .await
            .unwrap();
        inbox_bg.push(steered).unwrap();
        release_bg.notify_one();
    });

    let tools = GatedTools {
        entered,
        release,
        calls,
        on_first_call: None,
    };
    let cfg = LoopConfig {
        steering: Some(inbox),
        ..LoopConfig::default()
    };
    let outcome = session
        .respond(&model, &tools, &cfg, None, None)
        .await
        .unwrap();
    assert_eq!(outcome.response.content, "Done with both requests.");

    // Second LLM call received the steered user message appended at the tail after tool_result.
    {
        let reqs = seen.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        let last_msg = reqs[1].messages.last().unwrap();
        assert_eq!(last_msg.role, Role::User);
        assert_eq!(last_msg.content, "Also keep Vietnamese comments");
    }

    // SQLite contains the steered message exactly once (no duplicate insert).
    let persisted = store.load("s-steer").await.unwrap().messages;
    let steer_count = persisted.iter().filter(|m| m.id == "steer-msg-1").count();
    assert_eq!(steer_count, 1);
    assert_eq!(
        persisted.last().unwrap().content,
        "Done with both requests."
    );
}

#[tokio::test]
async fn session_respond_closing_barrier_reopens_loop_when_message_arrives_at_completion() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let inbox = SteeringInbox::new();
    let (ev_tx, mut ev_rx) = mpsc::channel(32);

    // Push a message before the model even finishes its first direct reply so try_close() catches it.
    let steered = Message::new("steer-close-1", Role::User, "One more thing");
    store
        .append_for_bot("s-close", "main", std::slice::from_ref(&steered))
        .await
        .unwrap();
    inbox.push(steered).unwrap();

    let (model, seen) = MockModel::new(vec![
        text_chunk("First answer."),
        text_chunk("Answered the follow-up too."),
    ]);
    let tools = GatedTools {
        entered: Arc::new(Notify::new()),
        release: Arc::new(Notify::new()),
        calls: Arc::new(AtomicUsize::new(0)),
        on_first_call: None,
    };

    let mut session = Session::open("s-close", &dino(), store.clone())
        .await
        .unwrap();
    session.push_user_message("Hello").await.unwrap();
    let cfg = LoopConfig {
        steering: Some(inbox),
        ..LoopConfig::default()
    };
    let outcome = session
        .respond(&model, &tools, &cfg, None, Some(&ev_tx))
        .await
        .unwrap();
    drop(ev_tx);

    assert_eq!(outcome.response.content, "Answered the follow-up too.");
    assert_eq!(seen.lock().unwrap().len(), 2);

    let mut saw_reset = false;
    while let Some(ev) = ev_rx.recv().await {
        if matches!(ev, LoopEvent::DraftReset) {
            saw_reset = true;
        }
    }
    assert!(
        saw_reset,
        "expected DraftReset when reopening after steering"
    );
}

#[tokio::test]
async fn safe_cancel_mid_tool_batch_persists_synthetic_tool_results_for_next_turn() {
    let store = SessionStore::connect("sqlite::memory:").await.unwrap();
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let calls = Arc::new(AtomicUsize::new(0));
    let cancel = CancellationToken::new();

    // Model asks for TWO tools in one turn; cancel fires while the first is still running.
    let two_tools = ChatChunk {
        tool_calls: vec![
            ToolCall {
                id: "tc_1".into(),
                name: "slow_op".into(),
                arguments: json!({}),
            },
            ToolCall {
                id: "tc_2".into(),
                name: "second_op".into(),
                arguments: json!({}),
            },
        ],
        finish_reason: Some("tool_calls".into()),
        ..ChatChunk::end()
    };
    let (model, _) = MockModel::new(vec![two_tools, text_chunk("Next turn works cleanly.")]);

    let entered_bg = Arc::clone(&entered);
    let cancel_bg = cancel.clone();
    tokio::spawn(async move {
        entered_bg.notified().await;
        cancel_bg.cancel();
    });

    let tools = GatedTools {
        entered,
        release,
        calls: Arc::clone(&calls),
        on_first_call: None,
    };

    let mut session = Session::open("s-cancel", &dino(), store.clone())
        .await
        .unwrap();
    session.push_user_message("Run two tools").await.unwrap();
    let err = session
        .respond(&model, &tools, &LoopConfig::default(), Some(&cancel), None)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("cancelled"));
    // Second tool must never execute after cancellation.
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // Every tool_use has a matching persisted Role::Tool result so the next turn is 100% valid.
    let persisted = store.load("s-cancel").await.unwrap().messages;
    let tool_msgs: Vec<_> = persisted.iter().filter(|m| m.role == Role::Tool).collect();
    assert_eq!(tool_msgs.len(), 2);
    assert_eq!(tool_msgs[0].id, "tc_1");
    assert!(tool_msgs[0].content.contains("interrupted"));
    assert_eq!(tool_msgs[1].id, "tc_2");
    assert!(tool_msgs[1].content.contains("skipped"));

    // Next turn on the reopened session succeeds cleanly.
    let mut reopened = Session::open("s-cancel", &dino(), store).await.unwrap();
    let next = reopened
        .send(
            "Continue",
            &model,
            &tools,
            &LoopConfig::default(),
            None,
            None,
        )
        .await
        .unwrap();
    assert_eq!(next.response.content, "Next turn works cleanly.");
}

#[cfg(unix)]
#[tokio::test]
async fn bash_drop_kills_child_process_group_and_write_file_is_atomic() {
    let dir = TempDir::new("safe-tools");
    let pid_file = dir.0.join("child.pid");

    // Spawn a child `sleep 30` inside `sh -c`, wait for its PID, then abort/drop the future mid-run.
    let exec = tokio::spawn({
        let dir_path = dir.0.clone();
        let pid_file = pid_file.clone();
        async move {
            let bash = BashTool::new(&dir_path);
            let cmd = format!("sleep 30 & echo $! > {} && wait", pid_file.display());
            let _ = bash.execute(json!({ "command": cmd })).await;
        }
    });

    let start_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let pid = loop {
        if let Ok(raw) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = raw.trim().parse::<i32>()
        {
            break pid;
        }
        assert!(
            tokio::time::Instant::now() < start_deadline,
            "child pid file was not created"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    };

    exec.abort();
    let _ = exec.await;

    let reap_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let alive = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success());
        if !alive {
            break;
        }
        assert!(
            tokio::time::Instant::now() < reap_deadline,
            "expected child pid {pid} in process group to be killed"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    // Atomic WriteFileTool writes destination cleanly without leaving temporary files behind.
    let writer = WriteFileTool::new(&dir.0);
    let out = writer
        .execute(json!({ "path": "nested/doc.txt", "content": "atomic hello" }))
        .await;
    assert!(!out.is_error, "write_file failed: {}", out.content);
    assert_eq!(
        std::fs::read_to_string(dir.0.join("nested/doc.txt")).unwrap(),
        "atomic hello"
    );
    let leftovers: Vec<_> = std::fs::read_dir(dir.0.join("nested"))
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".rushdino-tmp-")
        })
        .collect();
    assert!(leftovers.is_empty());
}

#[tokio::test]
async fn triage_message_classifies_stop_vs_steer() {
    let (stop_model, _) = MockModel::new(vec![text_chunk("stop")]);
    assert_eq!(
        triage_message(&stop_model, "Dừng lại ngay!", Some("bash")).await,
        TriageDecision::Stop
    );

    let (steer_model, _) = MockModel::new(vec![text_chunk("steer")]);
    assert_eq!(
        triage_message(&steer_model, "À nhớ giữ comment nhé", Some("bash")).await,
        TriageDecision::Steer
    );

    let (ambiguous_model, _) = MockModel::new(vec![text_chunk("something unexpected")]);
    assert_eq!(
        triage_message(&ambiguous_model, "hmm", None).await,
        TriageDecision::Steer
    );
}
