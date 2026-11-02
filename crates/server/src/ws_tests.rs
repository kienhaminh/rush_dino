use std::collections::HashMap;

use super::{filter_broadcast_event, filter_direct_event, parse_chat_payload};

/// The app treats any `message_id` key as the saved reply's id, so a null one would make it
/// report and rate a message the server does not know.
#[test]
fn a_reply_with_no_saved_message_carries_no_message_id() {
    let frame = super::serialize_ws_event(
        rushdino_agent::engine::WsStreamEvent::AssistantMessage {
            run_id: "run-1".into(),
            conversation_id: "desktop".into(),
            message_id: None,
            content: "Hello.".into(),
            rich_content: None,
        },
        "desktop",
    );
    assert!(frame.get("message_id").is_none(), "{frame}");
    assert_eq!(frame["content"], "Hello.");
}

#[test]
fn parse_chat_payload_accepts_plain_text() {
    let payload = parse_chat_payload("hello").unwrap();

    assert_eq!(payload.message.as_deref(), Some("hello"));
    assert_eq!(payload.profile_id, None);
    assert_eq!(payload.thinking_mode, None);
}

#[test]
fn websocket_sends_full_content_only_for_selected_owned_conversation() {
    let allowed = HashMap::from([
        ("desktop".to_owned(), "desktop".to_owned()),
        ("telegram-1".to_owned(), "telegram".to_owned()),
    ]);
    let current = serde_json::json!({
        "type":"assistant_message",
        "conversation_id":"desktop",
        "content":"desktop response",
    });
    let current = filter_direct_event(current, "desktop", &allowed)
        .expect("selected conversation event is delivered");
    assert_eq!(current["source"], "desktop");
    assert_eq!(current["content"], "desktop response");

    let other = serde_json::json!({
        "type":"assistant_message",
        "conversation_id":"telegram-1",
        "content":"private channel response",
    });
    assert!(filter_direct_event(other.clone(), "desktop", &allowed).is_none());
    let activity = filter_broadcast_event(other, "desktop", &allowed)
        .expect("owned non-selected conversations report activity");
    assert_eq!(activity["type"], "conversation_activity");
    assert_eq!(activity["conversation_id"], "telegram-1");
    assert_eq!(activity["source"], "telegram");
    assert!(activity.get("content").is_none());

    let unowned = serde_json::json!({
        "type":"assistant_message",
        "conversation_id":"foreign",
        "content":"must not leak",
    });
    assert!(filter_broadcast_event(unowned, "desktop", &allowed).is_none());
}
