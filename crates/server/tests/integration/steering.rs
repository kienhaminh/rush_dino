use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};

use crate::common::{send_json, signed_request, test_app, text_chunk, tool_chunk};
use async_trait::async_trait;
use axum::http::{Method, StatusCode};
use rushdino_agent::provider::types::{ChatChunk, ChatRequest};
use rushdino_agent::react_loop::ModelClient;
use rushdino_common::Result;
use serde_json::json;
use tokio::sync::{Notify, mpsc};

type ScriptedStep = (Option<Arc<Notify>>, Option<Arc<Notify>>, ChatChunk);

struct ScriptedModel {
    replies: Mutex<VecDeque<ScriptedStep>>,
    requests: Mutex<Vec<ChatRequest>>,
}

impl ScriptedModel {
    fn new(replies: Vec<ScriptedStep>) -> Arc<Self> {
        Arc::new(Self {
            replies: Mutex::new(replies.into()),
            requests: Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> Vec<ChatRequest> {
        self.requests.lock().unwrap().clone()
    }
}

#[async_trait]
impl ModelClient for ScriptedModel {
    async fn stream(&self, request: ChatRequest) -> Result<mpsc::Receiver<ChatChunk>> {
        self.requests.lock().unwrap().push(request);
        let (entered, gate, chunk) = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected model call");
        let (tx, rx) = mpsc::channel(2);
        tokio::spawn(async move {
            if let Some(n) = entered {
                n.notify_one();
            }
            if let Some(g) = gate {
                g.notified().await;
            }
            let _ = tx.send(chunk).await;
        });
        Ok(rx)
    }
}

#[tokio::test]
async fn post_runs_steers_active_run_without_killing_it_when_triage_says_steer() {
    let step1_entered = Arc::new(Notify::new());
    let step1_release = Arc::new(Notify::new());
    let triage_entered = Arc::new(Notify::new());

    // Call 1 (gated): returns a quick tool call after release.
    // Call 2 (triage after 250ms grace window): returns "steer".
    // Call 3 (step 2 after tool finishes + drains steered msg): returns final answer.
    let model = ScriptedModel::new(vec![
        (
            Some(Arc::clone(&step1_entered)),
            Some(Arc::clone(&step1_release)),
            tool_chunk(
                "c1",
                "write_file",
                json!({ "path": "out.txt", "content": "v1" }),
            ),
        ),
        (Some(Arc::clone(&triage_entered)), None, text_chunk("steer")),
        (
            None,
            None,
            text_chunk("Wrote out.txt and noted your extra request."),
        ),
    ]);
    let (app, _state, _tmp) = test_app(Some(model.clone())).await;

    // Start first run.
    let (status, run1) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/runs",
            Some(json!({ "message": "Create out.txt" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let run_id = run1["id"].as_str().unwrap().to_owned();
    assert_eq!(run1["steered"], false);

    step1_entered.notified().await;

    // Send a second chat message while run 1 is still running -> steers into run 1.
    let (status, steered) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/runs",
            Some(json!({ "message": "Also keep it short" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(steered["id"], run_id);
    assert_eq!(steered["steered"], true);

    // Advance past STEERING_TRIAGE_DELAY (250ms) instantaneously so triage fires and returns "steer".
    tokio::time::pause();
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_millis(300)).await;
    tokio::time::resume();

    triage_entered.notified().await;
    tokio::task::yield_now().await;
    step1_release.notify_one();

    // Poll until run completes cleanly.
    for _ in 0..200 {
        let (_, detail) = send_json(
            &app,
            signed_request(Method::GET, &format!("/api/runs/{run_id}"), None),
        )
        .await;
        if detail["snapshot"]["state"] != "running" {
            assert_eq!(detail["snapshot"]["state"], "completed");
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }

    // Verify final conversation has both user messages and the combined reply.
    let (_, updates) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations/desktop/updates", None),
    )
    .await;
    let msgs = updates["messages"].as_array().unwrap();
    assert!(
        msgs.iter()
            .any(|m| m["message"]["content"] == "Create out.txt")
    );
    assert!(
        msgs.iter()
            .any(|m| m["message"]["content"] == "Also keep it short")
    );
    assert_eq!(
        msgs.last().unwrap()["message"]["content"],
        "Wrote out.txt and noted your extra request."
    );
    assert_eq!(model.requests().len(), 3);
}

#[tokio::test]
async fn triage_stop_cancels_slow_run_and_replies_naturally() {
    let step1_entered = Arc::new(Notify::new());
    let step1_never_release = Arc::new(Notify::new());

    // Call 1 (stuck forever until cancelled).
    // Call 2 (triage after 250ms): returns "stop" -> cancels call 1!
    // Call 3 (natural follow-up reply confirming stop).
    let model = ScriptedModel::new(vec![
        (
            Some(Arc::clone(&step1_entered)),
            Some(step1_never_release),
            text_chunk("This should never arrive"),
        ),
        (None, None, text_chunk("stop")),
        (None, None, text_chunk("Stopped right away.")),
    ]);
    let (app, _state, _tmp) = test_app(Some(model)).await;

    let (status, _) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/runs",
            Some(json!({ "message": "Do something slow" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    step1_entered.notified().await;

    // User says "Stop now!" -> triage cancels the stuck run and bot replies naturally.
    let (status, steered) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/runs",
            Some(json!({ "message": "Stop now!" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(steered["steered"], true);

    // Advance past STEERING_TRIAGE_DELAY (250ms) instantaneously so triage cancels the slow run.
    tokio::time::pause();
    tokio::task::yield_now().await;
    tokio::time::advance(Duration::from_millis(300)).await;
    tokio::time::resume();

    for _ in 0..200 {
        let (_, updates) = send_json(
            &app,
            signed_request(Method::GET, "/api/conversations/desktop/updates", None),
        )
        .await;
        let msgs = updates["messages"].as_array().unwrap();
        if msgs
            .last()
            .is_some_and(|m| m["message"]["content"] == "Stopped right away.")
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    panic!("expected triage stop to cancel slow run and deliver natural confirmation reply");
}
