use serde_json::json;

use super::model::{
    Channel, ChannelMessage, ChannelState, NOTES_MAX_CHARS, ParticipantRole, Tone, notes_body,
    participant_needs_confirmation, selected_channel, state_needs_confirmation, visible_messages,
};

fn channel(value: serde_json::Value) -> Channel {
    serde_json::from_value(value).expect("channel parses")
}

fn group() -> Channel {
    channel(json!({
        "id": "c1", "platform": "telegram", "externalChatId": "-100", "externalThreadId": "",
        "kind": "group", "title": "  ", "state": "pending", "notes": "",
        "conversationId": "channel-c1", "createdAt": "2026-11-30T09:00:00Z",
        "updatedAt": "2026-11-30T09:00:00Z", "messageCount": 2,
        "seats": [
            { "botId": "main", "botName": "Dino", "role": "lead", "accountUsername": "dino_bot" },
            { "botId": "builder", "botName": "Builder", "role": "observer" },
        ],
    }))
}

fn message(value: serde_json::Value) -> ChannelMessage {
    serde_json::from_value(value).expect("message parses")
}

#[test]
fn a_channel_reads_the_web_shape_and_labels_itself() {
    let c = group();
    assert_eq!(c.display_title(), "Group");
    assert_eq!(c.list_line(), "Telegram · Group · Dino, Builder");
    assert!(c.shows_privacy_hint());
    assert_eq!(c.state.tone(), Tone::Attention);
    let mut dm = c.clone();
    dm.kind = "dm".into();
    dm.seats.clear();
    assert!(!dm.shows_privacy_hint());
    assert_eq!(dm.list_line(), "Telegram · Private chat · no bots");
}

#[test]
fn the_picked_channel_falls_back_to_the_first() {
    let mut second = group();
    second.id = "c2".into();
    let list = vec![group(), second];
    assert_eq!(selected_channel(&list, Some("c2")).map(|c| c.id.as_str()), Some("c2"));
    assert_eq!(selected_channel(&list, Some("gone")).map(|c| c.id.as_str()), Some("c1"));
    assert!(selected_channel(&[], None).is_none());
}

#[test]
fn transcript_hides_skipped_and_marks_held_and_failed() {
    let c = group();
    let rows = vec![
        message(json!({ "id": "1", "direction": "in", "senderUserId": "42", "senderName": "Ana", "senderRole": "customer", "text": "hi", "state": "routed", "createdAt": "2026-11-30T09:00:00Z" })),
        message(json!({ "id": "2", "direction": "in", "senderUserId": "43", "text": "spam", "state": "skipped", "createdAt": "2026-11-30T09:01:00Z" })),
        message(json!({ "id": "3", "direction": "out", "botId": "main", "text": "hello", "state": "failed", "error": "Forbidden", "createdAt": "2026-11-30T09:02:00Z" })),
        message(json!({ "id": "4", "direction": "in", "senderUserId": "1", "senderName": "Op", "senderRole": "operator", "text": "ok", "state": "held", "createdAt": "2026-11-30T09:03:00Z" })),
    ];
    let shown = visible_messages(&rows);
    assert_eq!(shown.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["1", "3", "4"]);
    assert_eq!(shown[0].author(&c), "Ana");
    assert_eq!(shown[1].author(&c), "Dino");
    assert_eq!(shown[1].role_badge(), "bot");
    assert_eq!(shown[1].state_badge().map(|b| b.0), Some("failed"));
    assert_eq!(shown[2].state_badge().map(|b| b.0), Some("held"));
    assert_eq!(shown[0].settable_sender(), Some(("42", ParticipantRole::Customer)));
    assert_eq!(shown[1].settable_sender(), None, "a bot has no role to set");
    assert_eq!(shown[2].settable_sender(), None, "the operator's role is fixed");
}

#[test]
fn blocking_asks_first_and_other_changes_do_not() {
    assert!(state_needs_confirmation(ChannelState::Pending, ChannelState::Blocked));
    assert!(!state_needs_confirmation(ChannelState::Pending, ChannelState::Active));
    assert!(!state_needs_confirmation(ChannelState::Blocked, ChannelState::Blocked));
    assert!(participant_needs_confirmation(ParticipantRole::Customer, ParticipantRole::Blocked));
    assert!(!participant_needs_confirmation(ParticipantRole::Customer, ParticipantRole::Staff));
}

#[test]
fn notes_over_the_limit_are_refused_before_sending() {
    assert_eq!(notes_body("short").unwrap(), json!({ "notes": "short" }));
    let long = "é".repeat(NOTES_MAX_CHARS + 1);
    assert!(notes_body(&long).unwrap_err().contains("4000"));
    assert!(notes_body(&"é".repeat(NOTES_MAX_CHARS)).is_ok());
}

#[test]
fn routes_escape_every_segment() {
    use super::model::{channel_path, messages_path, participant_path, seat_path};
    assert_eq!(channel_path("c/1"), "/api/channels/c%2F1");
    assert_eq!(messages_path("c1"), "/api/channels/c1/messages");
    assert_eq!(seat_path("c1", "main"), "/api/channels/c1/seats/main");
    assert_eq!(participant_path("telegram", "42 x"), "/api/channel-participants/telegram/42%20x");
}

#[test]
fn a_late_or_foreign_transcript_read_is_dropped() {
    use super::model::read_applies;
    assert!(read_applies(4, 4, "c1", Some("c1")));
    assert!(!read_applies(3, 4, "c1", Some("c1")), "a newer read started");
    assert!(!read_applies(4, 4, "c1", Some("c2")), "the operator picked another channel");
}

#[test]
fn the_server_answer_replaces_the_shown_channel() {
    use super::model::replace_channel;
    let mut list = vec![group()];
    let mut updated = group();
    updated.state = ChannelState::Active;
    replace_channel(&mut list, updated);
    assert_eq!(list[0].state, ChannelState::Active);
}

#[test]
fn trailing_spaces_are_not_unsaved_notes() {
    use super::model::notes_dirty;
    assert!(!notes_dirty("Reply in English.  ", "Reply in English."));
    assert!(notes_dirty("Reply in Vietnamese.", "Reply in English."));
}

#[test]
fn arrows_move_through_the_channel_list() {
    use super::model::step_selection;
    let ids = ["a", "b", "c"];
    assert_eq!(step_selection(&ids, Some("a"), "down"), Some(1));
    assert_eq!(step_selection(&ids, Some("c"), "down"), None);
    assert_eq!(step_selection(&ids, Some("b"), "up"), Some(0));
    assert_eq!(step_selection(&ids, None, "end"), Some(2));
}

#[test]
fn only_a_notes_save_refills_the_notes_field() {
    use super::model::ChannelChange;
    assert!(ChannelChange::Notes.refills_notes());
    assert!(!ChannelChange::State.refills_notes(), "unsaved notes survive a state change");
    assert!(!ChannelChange::Seat.refills_notes(), "unsaved notes survive a seat role change");
}
