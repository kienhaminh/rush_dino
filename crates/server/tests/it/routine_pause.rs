//! A routine run nobody is watching pauses at its step limit and asks, in the chat its results
//! go to, whether to keep going; Keep going gives it a fresh allowance, Stop here ends it with
//! the tools-off last step.

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use serde_json::{json, Value};

use crate::support::{server::wait_until, tool_llm::ToolHarness};

const MARKER: &str = "Pause probe: read the notes.";

fn last_user_text(body: &Value) -> String {
    body["messages"]
        .as_array()
        .and_then(|messages| messages.iter().rev().find(|m| m["role"] == "user"))
        .map(|message| message["content"].to_string())
        .unwrap_or_default()
}

async fn pending_pause(h: &ToolHarness, steps: u64) -> Value {
    wait_until("the paused routine's question", || async {
        let pending = h.api.get("/api/input-requests").await;
        pending["items"]
            .as_array()?
            .iter()
            .find(|item| item["paused"]["steps"] == steps)
            .cloned()
    })
    .await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mains_routine_run_at_its_step_limit_pauses_and_asks_before_it_goes_on() {
    pauses_and_asks("main").await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_teammates_routine_run_at_its_step_limit_pauses_and_asks_before_it_goes_on() {
    pauses_and_asks("scout").await;
}

async fn pauses_and_asks(agent: &str) {
    let home = tempfile::tempdir().unwrap();
    let h = ToolHarness::start(home.path(), |config| {
        config.agent.max_iterations = Some(2);
    })
    .await;
    let chat = h
        .api
        .post("/api/conversations", json!({"source":"session"}))
        .await;
    let chat_id = chat["id"].as_str().unwrap().to_owned();
    let args = json!({"action":"create", "name":"Notes sweep", "prompt":MARKER,
                      "interval_secs":3600, "quiet_if_empty":false});
    let routine: Value = if agent == "main" {
        let created = h.tool(&chat_id, "routines", args).await;
        serde_json::from_str(&created).unwrap_or_else(|err| panic!("{err}: {created}"))
    } else {
        // Session turns in ToolHarness run as Main. Scout must create its own routine.
        let bot = h
            .api
            .post(
                "/api/bots",
                json!({"name":agent, "description":"Scout", "systemPrompt":"Report findings",
                       "inboxEnabled":true, "greet":false, "create":true}),
            )
            .await;
        let turn = rushdino_agent::ToolExecutionContext {
            actor_id: bot["id"].as_str().expect("created bot UUID").to_owned(),
            conversation_id: Some(chat_id.clone()),
            turn: rushdino_agent::caller::TurnAuthority::Operator,
            desktop_turn: true,
            ..Default::default()
        };
        let created = h
            .state
            .engine()
            .unwrap()
            .tool_registry()
            .get("routines")
            .unwrap()
            .execute_with_context(&turn, args)
            .await
            .unwrap();
        let item: Value = serde_json::from_str(&created).unwrap();
        assert_eq!(item["agent_id"], turn.actor_id);
        item
    };
    assert_eq!(routine["origin_chat_id"], chat_id);
    let routine_id = routine["id"].as_str().unwrap().to_owned();

    let reads = Arc::new(AtomicUsize::new(0));
    let counter = reads.clone();
    *h.llm.tool_responder.lock().unwrap() = Some(Arc::new(move |body: &Value| {
        let routine_turn = body.to_string().contains("Pause probe");
        let tools_off = body["tool_choice"] == "none";
        (routine_turn && !tools_off).then(|| {
            let n = counter.fetch_add(1, Ordering::SeqCst);
            json!({"tool": "read", "args": {"path": format!("note-{n}.txt")}})
        })
    }));
    *h.llm.responder.lock().unwrap() = Some(Arc::new(|body: &Value| {
        let last = last_user_text(body);
        if last.contains("paused while the operator decides") {
            Some(r#"{"verdict":"progressing","summary":"Looked for two notes so far."}"#.into())
        } else if last.contains("used every tool step it is allowed") {
            Some("Wrapped up the notes sweep.".into())
        } else {
            None
        }
    }));

    h.api
        .post(&format!("/api/routines/{routine_id}/run"), json!({}))
        .await;

    // At the limit, the question waits in the chat the routine reports to.
    let first = pending_pause(&h, 2).await;
    assert_eq!(first["conversationId"], chat_id);
    assert_eq!(first["paused"]["verdict"], "progressing");
    assert_eq!(first["paused"]["summary"], "Looked for two notes so far.");
    assert_eq!(first["paused"]["routine"], "Notes sweep");
    assert_eq!(first["payload"]["spec"]["title"], "Keep going?");
    assert_eq!(reads.load(Ordering::SeqCst), 2);
    let run_id = first["runId"].as_str().unwrap().to_owned();
    let pool = h.state.pool();
    let state: String = sqlx::query_scalar("SELECT state FROM runtime_runs WHERE id=?")
        .bind(&run_id)
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(state, "awaiting_input");

    // Keep going: a fresh allowance, then it asks again.
    h.api
        .post(
            &format!(
                "/api/input-requests/{}",
                first["requestId"].as_str().unwrap()
            ),
            json!({"status":"submitted", "values":{"choice":"keep_going"}}),
        )
        .await;
    let second = pending_pause(&h, 4).await;
    assert_eq!(second["runId"], run_id.as_str());
    assert_eq!(reads.load(Ordering::SeqCst), 4);

    // Stop here: one last step with tools off, and the routine reports its answer.
    h.api
        .post(
            &format!(
                "/api/input-requests/{}",
                second["requestId"].as_str().unwrap()
            ),
            json!({"status":"submitted", "values":{"choice":"stop"}}),
        )
        .await;
    wait_until("the stopped routine's answer", || async {
        let status: Option<String> = sqlx::query_scalar(
            "SELECT status FROM routine_runs WHERE loop_id=? ORDER BY started_at DESC LIMIT 1",
        )
        .bind(&routine_id)
        .fetch_optional(pool.as_ref())
        .await
        .unwrap();
        (status.as_deref() == Some("completed")).then_some(())
    })
    .await;
    assert_eq!(reads.load(Ordering::SeqCst), 4);
    let delivered: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messages WHERE conversation_id=? AND content='Wrapped up the notes sweep.'",
    )
    .bind(&chat_id)
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(delivered, 1);
    let pending = h.api.get("/api/input-requests").await;
    assert_eq!(pending["items"], json!([]));
    h.stop().await;
}
