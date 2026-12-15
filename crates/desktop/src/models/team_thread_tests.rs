use std::collections::HashMap;

use serde_json::json;

use super::*;
use crate::models::ConversationUpdates;

fn chat(id: &str, role: &str, content: &str, at: &str) -> ChatMessage {
    serde_json::from_value(json!({ "id": id, "role": role, "content": content, "created_at": at }))
        .unwrap()
}

fn post(id: &str, at: &str) -> TeamPost {
    TeamPost {
        id: id.into(),
        from_agent: "main".into(),
        to_agent: "designer".into(),
        content: "Fix it".into(),
        created_at: at.into(),
        kind: "request".into(),
        ..Default::default()
    }
}

#[test]
fn numbers_posts_in_time_order() {
    let user = chat("u", "user", "Do it", "2026-01-01T10:00:00Z");
    let dino = chat("d", "assistant", "Done", "2026-01-01T10:09:00Z");
    let entries = timeline(
        &[&user, &dino],
        &[
            post("p2", "2026-01-01T10:05:00Z"),
            post("p1", "2026-01-01T10:01:00Z"),
        ],
    );
    assert!(matches!(&entries[1], TimelineEntry::Post(p, 1) if p.id == "p1"));
    assert!(matches!(&entries[2], TimelineEntry::Post(p, 2) if p.id == "p2"));
    assert!(matches!(&entries[3], TimelineEntry::Chat(m) if m.id == "d"));
}

#[test]
fn thread_applies_snapshot_then_delta() {
    let mut thread = ThreadMessages::new("c1");
    let snap: ConversationUpdates = serde_json::from_value(json!({
        "kind": "snapshot", "cursor": "1",
        "messages": [
            { "message": { "id": "m1", "role": "user", "content": "hi" }, "order": { "createdAtText": "", "stream": 0, "position": "1" } },
            { "message": { "id": "m2", "role": "tool", "content": "ran" }, "order": { "createdAtText": "", "stream": 0, "position": "2" } }
        ]
    })).unwrap();
    thread.apply(snap);
    assert_eq!(thread.chat().len(), 1);
    let delta: ConversationUpdates = serde_json::from_value(json!({
        "kind": "delta", "cursor": "2",
        "upserts": [ { "message": { "id": "m3", "role": "assistant", "content": "ok" }, "order": { "createdAtText": "", "stream": 0, "position": "3" } } ],
        "removedMessageIds": ["m1"]
    })).unwrap();
    thread.apply(delta);
    assert_eq!(thread.cursor.as_deref(), Some("2"));
    assert_eq!(
        thread
            .chat()
            .iter()
            .map(|m| m.id.as_str())
            .collect::<Vec<_>>(),
        ["m3"]
    );
}

#[test]
fn answers_open_questions_by_shape() {
    let choice: crate::models::InputRequest = serde_json::from_value(json!({
        "requestId": "q1",
        "payload": { "spec": { "kind": "question", "title": "Which?", "fields": [
            { "name": "pick", "label": "Pick", "type": "multiselect", "options": [ { "label": "A", "value": "a" } ] }
        ] } }
    })).unwrap();
    assert!(matches!(
        question_shape(&choice),
        QuestionShape::Choice { multi: true, .. }
    ));
    assert_eq!(question_values(&choice, "a"), json!({ "pick": ["a"] }));
    let text: crate::models::InputRequest = serde_json::from_value(json!({
        "requestId": "q2",
        "payload": { "spec": { "title": "Name?", "fields": [ { "name": "n", "label": "Name", "type": "text" } ] } }
    })).unwrap();
    assert_eq!(question_values(&text, "Rex"), json!({ "n": "Rex" }));
}

#[test]
fn names_bots() {
    let known_uuid = "11111111-1111-4111-8111-111111111111";
    let deleted_uuid = "22222222-2222-4222-8222-222222222222";
    let names: HashMap<String, String> = [
        ("designer".to_owned(), "Designer".to_owned()),
        (known_uuid.to_owned(), "Known".to_owned()),
    ]
    .into();
    assert_eq!(bot_name("main", &names), "Dino");
    let renamed = [("main".to_owned(), "Rex".to_owned())].into();
    assert_eq!(bot_name("main", &renamed), "Rex");
    assert_eq!(bot_name("designer", &names), "Designer");
    assert_eq!(bot_name(known_uuid, &names), "Known");
    assert_eq!(bot_name(deleted_uuid, &names), "Deleted bot");
    assert_eq!(bot_name("x", &names), "x");
}

#[test]
fn strips_the_file_header_only() {
    assert_eq!(
        operator_text("[Space: A | File: x.md]\n\nMake it shorter"),
        "Make it shorter"
    );
    assert_eq!(operator_text("[Space: A\nB]\n\nhi"), "[Space: A\nB]\n\nhi");
    assert_eq!(operator_text("plain"), "plain");
}

#[test]
fn an_aborted_or_unknown_run_has_ended() {
    assert!(turn_active(None, Some("running")));
    assert!(turn_active(None, Some("awaiting_input")));
    assert!(!turn_active(None, Some("aborted")));
    assert!(!turn_active(None, Some("completed")));
    assert!(!turn_active(None, Some("something_new")));
    assert!(!turn_active(None, None));
}
