use std::time::Duration;

use serde_json::json;

use crate::support::tool_llm::{strip_sent_header, ToolHarness};

const ACK: &str = "Để mình xem danh sách spec nhé.";

async fn acknowledged_steps(h: &ToolHarness) -> Vec<(String, Option<String>)> {
    sqlx::query_as(
        "SELECT content, tool_calls FROM messages WHERE conversation_id='desktop' AND role='assistant' AND content=?",
    )
    .bind(ACK)
    .fetch_all(h.state.pool().as_ref())
    .await
    .expect("assistant messages")
}

#[tokio::test]
async fn main_keeps_tool_preambles_internal_and_uses_plain_text_as_fallback() {
    let home = tempfile::tempdir().expect("home");
    let h = ToolHarness::start(home.path(), |config| {
        config.agent.acknowledge_tool_work = true;
    })
    .await;
    *h.llm.no_tools_reply.lock().unwrap() = Some(ACK.to_owned());
    *h.llm.call_id.lock().unwrap() = Some("call_ack_probe".to_owned());
    let follow_up = h.llm.pause_request_containing("call_ack_probe");

    let turn = h.tool("desktop", "bash", json!({"command": "pwd"}));
    let watch = async {
        follow_up.wait_for_request().await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let shown = acknowledged_steps(&h).await;
        follow_up.release();
        shown
    };
    let (_, shown) = tokio::join!(turn, watch);

    assert!(
        shown.is_empty(),
        "no acknowledgement while the turn is running"
    );
    assert!(acknowledged_steps(&h).await.is_empty());
    let detail = h.api.get("/api/conversations/desktop").await;
    assert!(
        detail["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| {
                message["role"] == "assistant"
                    && message["tool_calls"].is_null()
                    && message["content"] == "done"
            }),
        "plain text still works without send_user: {detail}"
    );
    {
        let requests = h.requests.lock().unwrap();
        let tools = requests
            .iter()
            .find_map(|request| request["tools"].as_array())
            .expect("model tools");
        assert!(!tools
            .iter()
            .any(|tool| tool["function"]["name"] == "message"));
        assert!(tools
            .iter()
            .any(|tool| tool["function"]["name"] == "send_user"));
    }
    h.stop().await;
}

#[tokio::test]
async fn choice_message_completes_the_run_and_accepts_a_new_chat_turn() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let effect = rushdino_common::init::work_dir(home.path()).join("draft.txt");
    // The signed client waits for a terminal run without sending an input resolution.
    h.api.turn("desktop", &json!({"calls":[
        {"tool":"bash","args":{"command":format!("printf draft > '{}'", effect.display())}},
        {"tool":"send_user","args":{"text":"Which version?","choices":["Short","Detailed"],"final":true}}
    ]}).to_string()).await;
    assert_eq!(std::fs::read_to_string(effect).unwrap(), "draft");
    let detail = h.api.get("/api/conversations/desktop").await;
    assert!(detail["activeRun"].is_null(), "{detail}");
    let question = detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| {
            m["role"] == "assistant"
                && m["content"] == "Which version?"
                && m["tool_calls"].is_null()
        })
        .expect("visible question")
        .to_string();
    assert!(question.contains("ui_widget"), "{question}");
    for label in ["Short", "Detailed"] {
        assert!(
            question.contains(&json!({"send":label}).to_string()),
            "{question}"
        );
    }
    let response = h.api.turn("desktop", "Detailed").await;
    assert_eq!(response["content"], "done");
    h.stop().await;
}

#[tokio::test]
async fn sent_bubbles_keep_their_identity_when_the_run_completes() {
    let home = tempfile::tempdir().expect("home");
    let notes = home.path().join("notes.txt");
    // Bot shells may not add entries to the runtime home itself; they work in `work/`.
    let effect = rushdino_common::init::work_dir(home.path()).join("chat-effect.txt");
    std::fs::write(&notes, "Local reference: 37 blue widgets, 12 red widgets.").unwrap();
    let h = ToolHarness::start(home.path(), |config| {
        config.agent.max_iterations = Some(3);
    })
    .await;
    *h.llm.call_id.lock().unwrap() = Some("call_bubble_probe".to_owned());
    let barrier = h.llm.pause_every_request_containing("call_bubble_probe");
    let turn = h.steps(
        "desktop",
        vec![
            vec![("send_user", json!({"text": "**Reading** the local notes."}))],
            vec![
                ("send_user", json!({"text": "**Reading** the local notes."})),
                ("read", json!({"path": notes})),
            ],
            vec![(
                "bash",
                json!({"command": format!("printf 'chat-controlled-49' > '{}'", effect.display())}),
            )],
        ],
    );
    let watch = async {
        barrier.wait_for_request().await;
        barrier.release();
        barrier.wait_for_matching(2).await;
        let shown = h.api.get("/api/conversations/desktop").await;
        barrier.release();
        barrier.wait_for_matching(3).await;
        barrier.release();
        shown
    };
    let (results, running) = tokio::join!(turn, watch);
    assert!(
        results.iter().any(|result| result["content"]
            .as_str()
            .is_some_and(|text| text.contains("37 blue widgets, 12 red widgets"))),
        "{results:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&effect).unwrap(),
        "chat-controlled-49"
    );
    assert!(running["activeRun"].is_object(), "{running}");
    let bubbles = |detail: &serde_json::Value| -> Vec<serde_json::Value> {
        detail["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|message| message["role"] == "assistant" && message["tool_calls"].is_null())
            .cloned()
            .collect()
    };
    let before = bubbles(&running);
    assert_eq!(before.len(), 2, "{running}");
    assert_eq!(before[0]["content"], "**Reading** the local notes.");
    assert_eq!(before[1]["content"], "**Reading** the local notes.");
    assert_ne!(
        before[0]["id"], before[1]["id"],
        "equal text is not one message"
    );
    let settled = h.api.get("/api/conversations/desktop").await;
    let after = bubbles(&settled);
    assert_eq!(
        before.iter().map(|m| &m["id"]).collect::<Vec<_>>(),
        after[..2].iter().map(|m| &m["id"]).collect::<Vec<_>>(),
        "completion must not replace the sent bubbles: {settled}"
    );
    // Work followed the last sent message, so it was progress and the closing text is the answer.
    assert_eq!(after.len(), 3, "{settled}");
    assert_eq!(after[2]["content"], "done");
    assert!(
        before.iter().all(|m| m["traceId"].is_string()),
        "{before:?}"
    );
    assert_eq!(after[0]["created_at"], before[0]["created_at"]);
    assert_eq!(after[1]["created_at"], before[1]["created_at"]);
    assert!(settled["activeRun"].is_null(), "{settled}");
    h.stop().await;
}

#[tokio::test]
async fn last_budgeted_send_can_complete_but_cannot_authorize_more_tools() {
    for excess_work in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let effect = home.path().join("over-budget.txt");
        let h = ToolHarness::start(home.path(), |config| {
            config.agent.max_iterations = Some(1);
            config.agent.auto_recovery = false;
        })
        .await;
        // Without more work the bot marks its answer final; otherwise it would write closing text.
        let mut steps = vec![
            json!([{"tool":"send_user","args":{"text":"Delivered result.","final":!excess_work}}]),
        ];
        if excess_work {
            steps.push(
                json!([{"tool":"bash","args":{"command":format!("printf forbidden > {}", effect.display())}}]),
            );
        }
        let run = h
            .api
            .post(
                "/api/runs",
                json!({"message":json!({"steps":steps}).to_string()}),
            )
            .await;
        let id = run["id"].as_str().unwrap();
        let terminal = h
            .api
            .get(&format!(
                "/api/runs/{id}/wait?timeoutMs=30000&requireTerminal=true"
            ))
            .await;
        assert_eq!(
            terminal["state"],
            if excess_work { "failed" } else { "completed" },
            "{terminal}"
        );
        if excess_work {
            assert!(terminal["error"]
                .as_str()
                .unwrap()
                .contains("tool-call limit"));
        }
        assert!(!effect.exists(), "no tool beyond the budget may execute");
        if !excess_work {
            let model_calls = h
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|request| request["tools"].as_array().is_some_and(|t| !t.is_empty()))
                .count();
            assert_eq!(
                model_calls, 1,
                "a final send ends the run without another model call"
            );
        }
        let detail = h.api.get("/api/conversations/desktop").await;
        let shown: Vec<_> = detail["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "assistant" && m["tool_calls"].is_null())
            .collect();
        assert_eq!(shown.len(), 1, "{detail}");
        assert_eq!(shown[0]["content"], "Delivered result.");
        assert!(detail["activeRun"].is_null(), "{detail}");
        h.stop().await;
    }
}

#[tokio::test]
async fn steering_is_durable_ordered_and_idempotent_in_the_active_run() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| {
        config.agent.max_iterations = Some(1);
    })
    .await;
    let barrier = h.llm.pause_every_request_containing("steering-original");
    *h.llm.responder.lock().unwrap() = Some(std::sync::Arc::new(|body| {
        let users: Vec<_> = body["messages"]
            .as_array()?
            .iter()
            .filter(|message| message["role"] == "user")
            .filter_map(|message| message["content"].as_str())
            .map(strip_sent_header)
            .filter(|text| text.starts_with("steering-"))
            .collect();
        Some(users.join(" / "))
    }));
    let run = h
        .api
        .post("/api/runs", json!({"message":"steering-original"}))
        .await;
    let id = run["id"].as_str().unwrap();
    barrier.wait_for_request().await;
    let path = format!("/api/runs/{id}/steer");
    for (request_id, message) in [
        ("first", "steering-repeat"),
        ("middle", "steering-distinct"),
        ("second", "steering-repeat"),
        ("first", "steering-repeat"),
    ] {
        let steered = h
            .api
            .post(&path, json!({"message":message,"requestId":request_id}))
            .await;
        assert_eq!(steered["id"], id);
    }
    let (status, _) = h
        .api
        .call(
            reqwest::Method::POST,
            &path,
            Some(json!({"message":"different","requestId":"first"})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT);
    let during = h.api.get("/api/conversations/desktop").await;
    let steering: Vec<_> = during["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["content"] == "steering-repeat")
        .collect();
    assert_eq!(steering.len(), 2, "{during}");
    assert_ne!(steering[0]["id"], steering[1]["id"]);
    assert_eq!(steering[0]["traceId"], run["traceId"]);
    barrier.release();
    barrier.wait_for_matching(2).await;
    barrier.release();
    let done = h
        .api
        .get(&format!("/api/runs/{id}/wait?requireTerminal=true"))
        .await;
    assert_eq!(done["state"], "completed", "{done}");
    assert_eq!(
        done["outputText"],
        "steering-original / steering-repeat / steering-distinct / steering-repeat"
    );
    let retried = h
        .api
        .post(
            &path,
            json!({"message":"steering-repeat","requestId":"first"}),
        )
        .await;
    assert_eq!(retried["id"], id);
    assert_eq!(retried["state"], "completed");
    let after = h.api.get("/api/conversations/desktop").await;
    assert!(
        !after["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["role"] == "assistant"
                && message["content"] == "steering-original")
    );
    let (status, _) = h
        .api
        .call(
            reqwest::Method::POST,
            &path,
            Some(json!({"message":"late","requestId":"late"})),
        )
        .await;
    assert_eq!(status, reqwest::StatusCode::CONFLICT);
    h.stop().await;
}

#[tokio::test]
async fn stop_interrupts_a_provider_without_waiting_for_its_reply() {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let barrier = h.llm.pause_request_containing("stop-late-probe");
    *h.llm.responder.lock().unwrap() = Some(std::sync::Arc::new(|_| {
        Some("late fallback must not appear".into())
    }));
    let run = h
        .api
        .post("/api/runs", json!({"message":"stop-late-probe"}))
        .await;
    let id = run["id"].as_str().unwrap();
    barrier.wait_for_request().await;
    h.api
        .post(&format!("/api/runs/{id}/abort"), json!({}))
        .await;
    let stopped = tokio::time::timeout(
        Duration::from_secs(2),
        h.api
            .get(&format!("/api/runs/{id}/wait?requireTerminal=true")),
    )
    .await;
    barrier.release();
    let done = stopped.expect("Stop must not wait for the provider to reply");
    assert_eq!(done["state"], "aborted", "{done}");
    let after = h.api.get("/api/conversations/desktop").await;
    assert!(
        !after["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["role"] == "assistant"
                && message["content"] == "late fallback must not appear"),
        "{after}"
    );
    h.stop().await;
}

#[tokio::test]
async fn stop_during_provider_call_does_not_dispatch_its_late_tools() {
    let home = tempfile::tempdir().unwrap();
    let effect = home.path().join("late-effect");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let barrier = h.llm.pause_request_containing("stop-late-tools");
    let message = json!({"calls":[
        {"tool":"send_user","args":{"text":"stop-late-tools"}},
        {"tool":"bash","args":{"command":format!("echo late > '{}'", effect.display())}}
    ]})
    .to_string();
    let run = h.api.post("/api/runs", json!({"message":message})).await;
    let id = run["id"].as_str().unwrap();
    barrier.wait_for_request().await;
    h.api
        .post(&format!("/api/runs/{id}/abort"), json!({}))
        .await;
    barrier.release();
    let done = h
        .api
        .get(&format!("/api/runs/{id}/wait?requireTerminal=true"))
        .await;
    assert_eq!(done["state"], "aborted", "{done}");
    let after = h.api.get("/api/conversations/desktop").await;
    assert!(
        !after["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| message["role"] == "assistant"),
        "late tools published a message: {after}"
    );
    assert!(
        !effect.exists(),
        "a tool returned by the stopped model executed"
    );
    h.stop().await;
}
