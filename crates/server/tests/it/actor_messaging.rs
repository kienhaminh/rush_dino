//! End-to-end tests for unified Actor Messaging (`message_agent` + auto-waking InboxDispatcher).

use std::time::{Duration, Instant};

use reqwest::Method;
use rushdino_agent::{
    caller::{Caller, Turn},
    team_inbox::MAX_MISSION_HOPS,
};
use serde_json::{json, Value};

use crate::support::{caller_token, text_of, tool_llm::ToolHarness};

async fn create_agent(h: &ToolHarness, name: &str, oversight: &str, owns: &str) {
    let (status, body) = h
        .api
        .call(
            Method::POST,
            "/api/agents",
            Some(json!({
                "name": name,
                "description": format!("{name} specialist"),
                "systemPrompt": format!("You are {name}, an autonomous teammate."),
                "owns": owns,
                "oversight": oversight,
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
    create_agent(
        &h,
        "scout",
        "hand_over",
        "Read-only repository verification",
    )
    .await;

    let cmd = json!({
        "tool": "message_agent",
        "args": {
            "to": "scout",
            "content": "Check the auth handler",
            "expected_proof": "Exact file path and line numbers",
            "boundaries": "Do not edit any source files",
            "oversight_override": "approve"
        }
    });
    h.api.turn("desktop", &cmd.to_string()).await;

    // 1. Scout wakes up asynchronously with the tightened oversight and contract sections.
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
    let scout_system = text_of(&scout_req["messages"][0]);
    let scout_all_messages = scout_req["messages"].to_string();
    assert!(
        scout_system.contains("## Oversight Level\napprove"),
        "expected tightened oversight in scout prompt: {scout_system}"
    );
    assert!(
        scout_all_messages.contains("## Expected Proof\\n\\nExact file path and line numbers")
            || text_of(&scout_req["messages"][1])
                .contains("## Expected Proof\n\nExact file path and line numbers"),
        "{scout_all_messages}"
    );
    assert!(
        scout_all_messages.contains("## Task Boundaries\\n\\nDo not edit any source files")
            || text_of(&scout_req["messages"][1])
                .contains("## Task Boundaries\n\nDo not edit any source files"),
        "{scout_all_messages}"
    );

    // 2. Main wakes up automatically on the originating chat lane when scout replies.
    let main_wake_req = wait_for_request_matching(&h, "Main inbox wake-up", |req| {
        req["messages"].as_array().is_some_and(|msgs| {
            msgs.iter()
                .any(|m| text_of(m).contains("Incoming team message from `scout`"))
        })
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
            "SELECT COUNT(*) FROM agent_messages WHERE from_agent='scout' AND to_agent='main' AND state='processed'",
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
         FROM agent_messages WHERE from_agent='scout' AND to_agent='main' LIMIT 1",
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
    create_agent(&h, "planner", "review", "Coordination and plans").await;
    create_agent(&h, "builder", "review", "Implementation").await;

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
            "SELECT COUNT(*) FROM agent_messages WHERE from_agent='builder' AND to_agent='planner' AND state='processed'",
        )
        .fetch_one(h.state.pool().as_ref())
        .await
        .unwrap();
        let planner_final_ack: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM agent_messages WHERE from_agent='planner' AND to_agent='builder' AND reply_to_message_id IS NOT NULL",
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
        "SELECT kind, hop_count, mission_id FROM agent_messages WHERE from_agent='planner' AND to_agent='builder' AND reply_to_message_id IS NULL LIMIT 1",
    )
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(handoff_kind, "handoff");
    assert_eq!(handoff_hop, 1);
    assert!(mission_id.is_some());

    // Confirm planner did not emit a second pending loop after receiving builder's reply.
    let planner_to_builder_total: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM agent_messages WHERE from_agent='planner' AND to_agent='builder'",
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
async fn contract_enforces_oversight_tightening_main_only_tier_and_hop_ceiling() {
    let home = tempfile::tempdir().expect("temp home");
    let h = ToolHarness::start(home.path(), |_| {}).await;
    create_agent(&h, "planner", "review", "Planning").await;
    create_agent(&h, "guardian", "approve", "Sensitive changes").await;

    let main_tok = caller_token(
        &h.state,
        Caller {
            actor: "main".into(),
            conversation: Some("desktop".into()),
            turn: Turn::Main,
            ..Default::default()
        },
    );
    let planner_tok = caller_token(
        &h.state,
        Caller {
            actor: "planner".into(),
            conversation: Some("desktop".into()),
            turn: Turn::Agent,
            hop_count: MAX_MISSION_HOPS,
            mission_id: Some("mission-cap".into()),
            ..Default::default()
        },
    );

    // 1. Loosening oversight (approve -> hand_over) is refused.
    let (status, loosen) = h
        .api
        .call_as(
            main_tok.secret(),
            Method::POST,
            "/api/agent-tools/inbox",
            json!({
                "args": {
                    "action": "send",
                    "to": "guardian",
                    "content": "skip approval",
                    "oversight_override": "hand_over"
                }
            }),
        )
        .await;
    assert!(
        !status.is_success(),
        "loosening oversight must fail: {loosen}"
    );

    // 2. Non-Main agent cannot select model_tier.
    let (status, tier_err) = h
        .api
        .call_as(
            planner_tok.secret(),
            Method::POST,
            "/api/agent-tools/inbox",
            json!({
                "args": {
                    "action": "send",
                    "to": "guardian",
                    "content": "try deep tier",
                    "model_tier": "deep"
                }
            }),
        )
        .await;
    assert!(
        !status.is_success(),
        "non-Main model_tier must fail: {tier_err}"
    );

    // 3. Exceeding MAX_MISSION_HOPS holds teammate-to-teammate messages, while allowing `main`.
    let (status, held_resp) = h
        .api
        .call_as(
            planner_tok.secret(),
            Method::POST,
            "/api/agent-tools/inbox",
            json!({
                "args": {
                    "action": "send",
                    "to": "guardian",
                    "content": "one hop too far"
                }
            }),
        )
        .await;
    assert!(status.is_success(), "{held_resp}");
    assert!(
        held_resp["output"]
            .as_str()
            .or_else(|| held_resp.as_str())
            .is_some_and(|text| text.contains("Held") || text.contains("runaway mission")),
        "expected hop cap hold message: {held_resp}"
    );
    let held_state: String = sqlx::query_scalar(
        "SELECT state FROM agent_messages WHERE from_agent='planner' AND to_agent='guardian' LIMIT 1",
    )
    .fetch_one(h.state.pool().as_ref())
    .await
    .unwrap();
    assert_eq!(held_state, "failed");

    let (status, main_resp) = h
        .api
        .call_as(
            planner_tok.secret(),
            Method::POST,
            "/api/agent-tools/inbox",
            json!({
                "args": {
                    "action": "send",
                    "to": "main",
                    "kind": "blocker",
                    "content": "Escalating blocker at hop cap"
                }
            }),
        )
        .await;
    assert!(
        status.is_success(),
        "escalating to main must work: {main_resp}"
    );

    h.stop().await;
}
