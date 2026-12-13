//! End-to-end tests for unified Actor Messaging (`message_agent` + auto-waking InboxDispatcher).

use std::time::{Duration, Instant};

use reqwest::Method;
use rushdino_agent::team_inbox::MAX_MISSION_HOPS;
use serde_json::{json, Value};

use crate::support::{text_of, tool_llm::ToolHarness};

async fn create_agent(h: &ToolHarness, name: &str) {
    let (status, body) = h
        .api
        .call(
            Method::POST,
            "/api/agents",
            Some(json!({
                "name": name,
                "greet": false,
                "description": format!("{name} specialist"),
                "systemPrompt": format!("You are {name}, an autonomous teammate."),
                "tools": "read, message_agent",
                "inboxEnabled": true,
                "create": true,
            })),
        )
        .await;
    assert!(status.is_success(), "create {name}: {status} {body}");
}

async fn wait_for_request_matching(
    h: &ToolHarness,
    description: &str,
    predicate: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(found) = h
            .requests
            .lock()
            .unwrap()
            .iter()
            .find(|r| predicate(r))
            .cloned()
        {
            return found;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn main_messages_teammate_with_contract_and_auto_wakes_on_reply() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    create_agent(&h, "scout").await;

    let cmd = json!({
        "tool": "message_agent",
        "args": {
            "to": "scout",
            "content": "Check the auth handler",
            "expected_proof": "Exact file path and line numbers",
            "boundaries": "Do not edit any source files"
        }
    });
    h.api.turn("desktop", &cmd.to_string()).await;

    // 1. Scout wakes up asynchronously with the typed contract sections.
    let scout_req = wait_for_request_matching(&h, "scout inbox turn", |req| {
        req["messages"][0]
            .as_str()
            .is_some_and(|s| s.contains("You are scout, an autonomous teammate."))
            || req["messages"]
                .as_array()
                .and_then(|m| m.first())
                .map(text_of)
                .is_some_and(|s| s.contains("You are scout, an autonomous teammate."))
    })
    .await;
    let scout_all_messages = scout_req["messages"].to_string();
    assert!(
        scout_all_messages.contains("## Expected Proof\\n\\nExact file path and line numbers")
            || scout_req["messages"]
                .as_array()
                .and_then(|msgs| msgs.last())
                .map(text_of)
                .is_some_and(
                    |s| s.contains("## Expected Proof\n\nExact file path and line numbers")
                ),
        "{scout_all_messages}"
    );
    assert!(
        scout_all_messages.contains("## Task Boundaries\\n\\nDo not edit any source files")
            || scout_req["messages"]
                .as_array()
                .and_then(|msgs| msgs.last())
                .map(text_of)
                .is_some_and(|s| s.contains("## Task Boundaries\n\nDo not edit any source files")),
        "{scout_all_messages}"
    );

    // 2. Main wakes up automatically on the originating chat lane when scout replies.
    let scout_id = h.api.get("/api/agents/scout").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let expected_sender = format!("Incoming team message from `{scout_id}`");
    let main_wake_req = wait_for_request_matching(&h, "Main inbox wake-up", |req| {
        req["messages"]
            .as_array()
            .is_some_and(|msgs| msgs.iter().any(|m| text_of(m).contains(&expected_sender)))
    })
    .await;
    let last_wake_text = text_of(
        main_wake_req["messages"]
            .as_array()
            .and_then(|msgs| msgs.last())
            .expect("wake message"),
    );
    assert!(
        last_wake_text.contains("Kind: deliverable"),
        "{last_wake_text}"
    );

    // 3. Database records mission lineage, root chat, and hop increment cleanly.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_messages WHERE from_agent=(SELECT id FROM bots WHERE slug='scout') AND to_agent=(SELECT id FROM bots WHERE slug='main') AND state='processed'",
        )
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
        if count > 0 {
            break;
        }
        assert!(Instant::now() < deadline, "reply to main did not settle");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let reply_row: (String, i64, Option<String>, Option<String>) = sqlx::query_as(
        "SELECT kind, hop_count, mission_id, root_chat_conversation_id \
         FROM agent_messages WHERE from_agent=(SELECT id FROM bots WHERE slug='scout') AND to_agent=(SELECT id FROM bots WHERE slug='main') LIMIT 1",
    )
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(reply_row.0, "deliverable");
    assert_eq!(reply_row.1, 1);
    assert!(reply_row.2.is_some(), "mission_id should propagate");
    assert_eq!(reply_row.3.as_deref(), Some("desktop"));

    h.stop().await;
}

#[tokio::test]
async fn peer_to_peer_handoff_wakes_requester_without_reply_loop() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    create_agent(&h, "planner").await;
    create_agent(&h, "builder").await;

    let handoff_call = json!({
        "tool": "message_agent",
        "args": {
            "to": "builder",
            "kind": "handoff",
            "content": "Build module B"
        }
    });
    let main_call = json!({
        "tool": "message_agent",
        "args": {
            "to": "planner",
            "content": format!("Hand this off next: {handoff_call}")
        }
    });
    h.api.turn("desktop", &main_call.to_string()).await;

    // Wait for builder to run and reply, and planner to wake on builder's reply and settle.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let pending_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_messages WHERE state IN ('pending', 'processing')",
        )
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
        let builder_reply: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_messages WHERE from_agent=(SELECT id FROM bots WHERE slug='builder') AND to_agent=(SELECT id FROM bots WHERE slug='planner') AND state='processed'",
        )
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
        let planner_final_ack: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_messages WHERE from_agent=(SELECT id FROM bots WHERE slug='planner') AND to_agent=(SELECT id FROM bots WHERE slug='builder') AND reply_to_message_id IS NOT NULL",
        )
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
        if pending_count == 0 && builder_reply == 1 && planner_final_ack == 1 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "peer handoff did not settle (pending={pending_count}, builder_reply={builder_reply}, planner_ack={planner_final_ack})"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let (handoff_kind, handoff_hop, mission_id): (String, i64, Option<String>) = sqlx::query_as(
        "SELECT kind, hop_count, mission_id FROM agent_messages WHERE from_agent=(SELECT id FROM bots WHERE slug='planner') AND to_agent=(SELECT id FROM bots WHERE slug='builder') AND reply_to_message_id IS NULL LIMIT 1",
    )
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(handoff_kind, "handoff");
    assert_eq!(handoff_hop, 1);
    assert!(mission_id.is_some());

    // Confirm planner did not emit a second pending loop after receiving builder's reply.
    let planner_to_builder_total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM agent_messages WHERE from_agent=(SELECT id FROM bots WHERE slug='planner') AND to_agent=(SELECT id FROM bots WHERE slug='builder')",
    )
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(
        planner_to_builder_total, 2,
        "one handoff + one closing processed ack"
    );

    h.stop().await;
}

#[tokio::test]
async fn hop_ceiling_holds_peer_loops_while_allowing_escalation_to_main() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    create_agent(&h, "planner").await;
    create_agent(&h, "guardian").await;

    let engine = h.state.engine().expect("engine");
    let message_agent = engine
        .tool_registry()
        .get("message_agent")
        .expect("message_agent");
    let planner_id = h.api.get("/api/agents/planner").await["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let planner_ctx = rushdino_agent::runtime_context::ToolExecutionContext {
        actor_id: planner_id,
        conversation_id: Some("desktop".into()),
        hop_count: MAX_MISSION_HOPS,
        mission_id: Some("mission-cap".into()),
        ..Default::default()
    };

    // Exceeding MAX_MISSION_HOPS holds teammate-to-teammate messages, while allowing `main`.
    let held_resp = message_agent
        .execute_with_context(
            &planner_ctx,
            json!({
                "to": "guardian",
                "content": "one hop too far"
            }),
        )
        .await
        .expect("hop cap hold message");
    assert!(
        held_resp.contains("Held") || held_resp.contains("runaway mission"),
        "expected hop cap hold message: {held_resp}"
    );
    let held_state: String = sqlx::query_scalar(
        "SELECT state FROM agent_messages WHERE from_agent=(SELECT id FROM bots WHERE slug='planner') AND to_agent=(SELECT id FROM bots WHERE slug='guardian') LIMIT 1",
    )
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(held_state, "failed");

    let main_resp = message_agent
        .execute_with_context(
            &planner_ctx,
            json!({
                "to": "main",
                "kind": "blocker",
                "content": "Escalating blocker at hop cap"
            }),
        )
        .await
        .expect("escalating to main must work");
    assert!(!main_resp.is_empty());

    h.stop().await;
}

#[tokio::test]
async fn a_new_bot_greets_the_operator_first_and_an_update_does_not() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    let (status, body) = h
        .api
        .call(
            Method::POST,
            "/api/agents",
            Some(json!({
                "name": "greeter",
                "description": "Greets people",
                "systemPrompt": "You are greeter, a friendly teammate.",
                "create": true,
            })),
        )
        .await;
    assert!(status.is_success(), "create greeter: {status} {body}");

    let greeting_turn = wait_for_request_matching(&h, "greeter's greeting turn", |req| {
        req["messages"].as_array().is_some_and(|m| {
            m.iter()
                .any(|m| text_of(m).contains("You were just added to the team"))
        })
    })
    .await;
    assert!(greeting_turn["messages"]
        .to_string()
        .contains("You are greeter"));

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let to_operator: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_messages WHERE from_agent=(SELECT id FROM bots WHERE slug='greeter') AND to_agent='operator' \
             AND kind='deliverable'",
        )
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
        if to_operator == 1 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the greeting did not reach the operator"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // Saving the bot again, and creating one with `greet: false`, queue no greeting.
    for body in [
        json!({"name": "greeter", "description": "Greets people warmly"}),
        json!({"name": "silent", "description": "Says nothing", "greet": false, "create": true}),
    ] {
        let (status, body) = h.api.call(Method::POST, "/api/agents", Some(body)).await;
        assert!(status.is_success(), "{status} {body}");
    }
    let greetings: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM agent_messages WHERE from_agent='system:greeting'",
    )
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(greetings, 1);
}
