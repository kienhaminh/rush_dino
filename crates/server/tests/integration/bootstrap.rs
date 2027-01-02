use std::time::Duration;

use crate::common::{MockModel, send_json, signed_request, test_app, text_chunk, tool_chunk};
use axum::http::{Method, StatusCode};
use rushdino_agent::memory::{MemoryKind, NewMemory};
use rushdino_common::models::Role;
use serde_json::json;

#[tokio::test]
async fn welcome_bubbles_appear_and_bootstrap_context_disappears_after_profile_saved() {
    let model = MockModel::new(vec![
        // Turn 1: bot saves user profile via memory tool, then replies.
        tool_chunk(
            "mem_1",
            "memory",
            json!({
                "action": "save",
                "tier": "rule",
                "kind": "profile",
                "owner": "shared",
                "title": "User profile",
                "content": "Kien, builds RushDino in Rust, prefers concise Vietnamese"
            }),
        ),
        text_chunk("Chào Kiên, mình đã nhớ rồi."),
        // Turn 2: regular follow-up after bootstrap completes.
        text_chunk("Sẵn sàng rồi."),
    ]);
    let (app, state, _tmp) = test_app(Some(model.clone())).await;

    // Fresh DB seeds 2 proactive welcome bubbles visible in Desktop updates.
    assert!(state.seed_welcome().await.unwrap());
    let (status, updates) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations/desktop/updates", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let initial_msgs = updates["messages"].as_array().unwrap();
    assert_eq!(initial_msgs.len(), 2);
    assert_eq!(initial_msgs[0]["message"]["role"], "assistant");
    assert_eq!(initial_msgs[1]["message"]["role"], "assistant");

    // Turn 1: user responds to the greeting; bot receives [Bootstrap] and saves profile.
    let (status, reply1) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "Mình là Kiên, hay code Rust, nói tiếng Việt gọn thôi" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply1["content"], "Chào Kiên, mình đã nhớ rồi.");

    // Turn 2: [Bootstrap] must be completely absent from the context window,
    // replaced by the distilled profile inside [Long-term memory].
    let (status, reply2) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/chat",
            Some(json!({ "message": "Ok bắt đầu việc thôi" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reply2["content"], "Sẵn sàng rồi.");

    let requests = model.recorded_requests();
    assert_eq!(requests.len(), 3);

    // Turn 1 (first LLM call): has [Bootstrap], no leading assistant message before user.
    let turn1_req = &requests[0];
    assert!(
        turn1_req
            .messages
            .iter()
            .any(|m| m.content.contains("[Bootstrap]"))
    );
    assert_eq!(
        turn1_req.messages[1].role,
        rushdino_common::models::Role::User
    );

    // Turn 2 (third LLM call): zero [Bootstrap] tokens, saved profile delivered via memory/runtime update.
    let turn2_req = &requests[2];
    assert!(
        turn2_req
            .messages
            .iter()
            .all(|m| !m.content.contains("[Bootstrap]"))
    );
    let mem_msg = turn2_req
        .messages
        .iter()
        .find(|m| {
            (m.content.contains("[Long-term memory]") || m.content.contains("[Runtime update]"))
                && m.content.contains("Kien")
        })
        .expect("saved profile should be visible on turn 2");
    assert!(mem_msg.content.contains("Kien"));
}

#[tokio::test]
async fn creating_custom_bot_generates_llm_greeting_using_instructions_and_profile() {
    let model = MockModel::new(vec![
        text_chunk("Chào Kiên, mình là Coder, phụ trách kiến trúc Rust cho bạn."),
        text_chunk("Gửi file cần review đi Kiên."),
    ]);
    let (app, state, _tmp) = test_app(Some(model.clone())).await;

    state
        .memory
        .save(NewMemory::rule(
            MemoryKind::Profile,
            "User",
            "Kien, Rust developer, speaks Vietnamese",
        ))
        .await
        .unwrap();

    let (status, created) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/bots",
            Some(json!({
                "id": "coder",
                "name": "Coder",
                "instructions": "Focus on Rust architecture"
            })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["id"], "coder");
    assert_eq!(created["isMain"], false);

    // Wait for the background LLM greeting to finish and persist.
    for _ in 0..200 {
        if state.bus.active_run_for("bot:coder").is_none()
            && state.store.latest_seq("bot:coder").await.unwrap().is_some()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }

    // Main is default and cannot be deleted.
    let (status, _) = send_json(&app, signed_request(Method::DELETE, "/api/bots/main", None)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Desktop transcript contains only the assistant greeting (no synthetic user prompt stored).
    let (status, updates) = send_json(
        &app,
        signed_request(Method::GET, "/api/conversations/bot:coder/updates", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let msgs = updates["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0]["message"]["role"], "assistant");
    assert_eq!(
        msgs[0]["message"]["content"],
        "Chào Kiên, mình là Coder, phụ trách kiến trúc Rust cho bạn."
    );

    // Greeting LLM request used 0 tools, bot identity/instructions, shared profile, and [Greeting].
    let greet_req = &model.recorded_requests()[0];
    assert!(greet_req.tools.as_deref().unwrap_or_default().is_empty());
    assert!(greet_req.messages[0].content.contains("You are Coder."));
    assert!(
        greet_req.messages[0]
            .content
            .contains("Focus on Rust architecture")
    );
    assert!(
        greet_req
            .messages
            .iter()
            .any(|m| m.content.contains("[Long-term memory]") && m.content.contains("Kien"))
    );
    assert!(
        greet_req
            .messages
            .iter()
            .any(|m| m.content.contains("[Greeting]"))
    );

    // Subsequent user message works cleanly and starts with Role::User after System/memory.
    let (status, receipt) = send_json(
        &app,
        signed_request(
            Method::POST,
            "/api/bots/coder/messages",
            Some(json!({ "message": "Review giúp mình crate này" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["botId"], "coder");
    assert_eq!(receipt["conversationId"], "bot:coder");

    for _ in 0..200 {
        if model.recorded_requests().len() >= 2 && state.bus.active_run_for("bot:coder").is_none() {
            let count: i64 =
                sqlx::query_scalar("SELECT COUNT(*) FROM messages WHERE session_id = 'bot:coder'")
                    .fetch_one(state.store.pool())
                    .await
                    .unwrap();
            if count >= 3 {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }

    let reqs = model.recorded_requests();
    assert_eq!(reqs.len(), 2);
    let followup_non_sys = reqs[1]
        .messages
        .iter()
        .find(|m| m.role != Role::System)
        .unwrap();
    assert_eq!(followup_non_sys.role, Role::User);
    assert!(
        reqs[1]
            .messages
            .iter()
            .all(|m| !m.content.contains("[Greeting]"))
    );

    // Session and persisted messages are tagged with bot_id = "coder", and custom bot can be deleted.
    let bot_id: String = sqlx::query_scalar("SELECT bot_id FROM sessions WHERE id = 'bot:coder'")
        .fetch_one(state.store.pool())
        .await
        .unwrap();
    assert_eq!(bot_id, "coder");
    let msg_bots: Vec<String> =
        sqlx::query_scalar("SELECT bot_id FROM messages WHERE session_id = 'bot:coder'")
            .fetch_all(state.store.pool())
            .await
            .unwrap();
    assert_eq!(msg_bots, vec!["coder", "coder", "coder"]);

    let (status, deleted) = send_json(
        &app,
        signed_request(Method::DELETE, "/api/bots/coder", None),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deleted["deleted"], true);
}
