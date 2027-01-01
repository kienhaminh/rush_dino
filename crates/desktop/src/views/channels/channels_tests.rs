use serde_json::json;

use super::model::{
    Channel, ChannelMemory, ChannelMessage, ChannelPerson, ChannelState, KindMark, MemoryKind,
    NOTES_MAX_CHARS, Tone, held_messages, memory_sections, notes_body, people_rows,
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
        "headline": "", "heldCount": 3,
        "seats": [
            { "botId": "main", "botName": "Dino", "role": "lead", "accountUsername": "dino_bot" },
            { "botId": "builder", "botName": "Builder", "role": "observer" },
        ],
    }))
}

fn person(value: serde_json::Value) -> ChannelPerson {
    serde_json::from_value(value).expect("person parses")
}

#[test]
fn channel_deserializes_with_optional_review_fields() {
    let c = group();
    assert_eq!(c.display_title(), "Group");
    assert_eq!(c.held_count, 3);
    assert_eq!(c.state.tone(), Tone::Attention);
    let old = channel(json!({
        "id": "c9", "platform": "telegram", "kind": "dm", "title": "Linh", "state": "active",
    }));
    assert_eq!(old.headline, "");
    assert_eq!(old.held_count, 0);
}

// Failure cases: a pending chat hides how many messages wait, an active chat shows a stale
// count instead of its headline, or a blank headline repeats the platform badge.
#[test]
fn channel_list_meta_formats_waiting_count_headline_or_platform() {
    let pending = group();
    let meta = pending.list_meta();
    assert_eq!((meta.text.as_str(), meta.waiting), ("3 new messages", true));

    let mut one = group();
    one.held_count = 1;
    assert_eq!(one.list_meta().text, "1 new message");

    let mut quiet = group();
    quiet.held_count = 0;
    quiet.headline = "Asks about prices".into();
    let meta = quiet.list_meta();
    assert_eq!(
        (meta.text.as_str(), meta.waiting),
        ("Asks about prices", false)
    );

    let mut active = group();
    active.state = ChannelState::Active;
    active.headline = "  Chasing order A-1042 ".into();
    assert_eq!(active.list_meta().text, "Chasing order A-1042");
    assert!(!active.list_meta().waiting, "only a pending chat waits");

    active.headline = "   ".into();
    assert!(active.list_meta().text.is_empty());
    active.platform = "other".into();
    assert_eq!(active.list_meta().text, "other");
}

#[test]
fn channel_kind_mark_derives_group_topic_or_dm_initial() {
    let mut c = group();
    assert_eq!(c.kind_mark(), KindMark::Group);
    c.kind = "topic".into();
    assert_eq!(c.kind_mark(), KindMark::Topic);
    c.kind = "dm".into();
    c.title = "linh Tran".into();
    assert_eq!(c.kind_mark(), KindMark::Initial("L".into()));
    c.title = String::new();
    assert_eq!(
        c.kind_mark(),
        KindMark::Initial("P".into()),
        "untitled reads Private chat"
    );
}

// Regression: with no row clicked the page showed the list's first chat, so a 5 s refresh
// that reordered the list swapped the open chat, and "Block chat" hit the new first one.
#[test]
fn kept_pick_preserves_selected_channel_across_reordered_refresh() {
    use super::model::kept_pick;
    let mut second = group();
    second.id = "c2".into();
    let first_load = vec![group(), second.clone()];
    let shown = kept_pick(&first_load, None);
    assert_eq!(shown.as_deref(), Some("c1"));
    let reordered = vec![second.clone(), group()];
    assert_eq!(
        kept_pick(&reordered, shown.as_deref()).as_deref(),
        Some("c1")
    );
    assert_eq!(
        kept_pick(&[second], shown.as_deref()).as_deref(),
        Some("c2")
    );
}

// Failure cases: a pending chat shows the bots' own replies or skipped spam as waiting
// messages, or a nameless sender shows a blank name.
#[test]
fn held_messages_filters_incoming_held_and_defaults_blank_sender() {
    let message = |v: serde_json::Value| -> ChannelMessage { serde_json::from_value(v).unwrap() };
    let rows = vec![
        message(
            json!({ "id": "1", "direction": "in", "senderName": "Ana", "text": "hi", "state": "held", "createdAt": "2026-11-30T09:00:00Z" }),
        ),
        message(
            json!({ "id": "2", "direction": "in", "senderUserId": "43", "text": "spam", "state": "skipped", "createdAt": "2026-11-30T09:01:00Z" }),
        ),
        message(
            json!({ "id": "3", "direction": "out", "botId": "main", "text": "hello", "state": "failed", "createdAt": "2026-11-30T09:02:00Z" }),
        ),
        message(
            json!({ "id": "4", "direction": "in", "senderName": "  ", "text": "<b>x</b>", "state": "held", "createdAt": "2026-11-30T09:03:00Z" }),
        ),
        message(
            json!({ "id": "5", "direction": "in", "senderName": "Minh", "text": "ok", "state": "routed", "createdAt": "2026-11-30T09:04:00Z" }),
        ),
    ];
    let held = held_messages(&rows);
    assert_eq!(
        held.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
        ["1", "4"]
    );
    assert_eq!(held[0].sender(), "Ana");
    assert_eq!(held[1].sender(), "Someone");
    assert_eq!(held[1].text, "<b>x</b>", "outside text is kept as typed");
}

// Failure cases: the operator shows under a raw Telegram name instead of "You", sinks below
// strangers, or a nameless person shows a blank row.
#[test]
fn people_rows_places_operator_first_and_formats_name_fallbacks() {
    let people = vec![
        person(
            json!({ "platform": "telegram", "platformUserId": "55", "displayName": "Ana Pereira",
            "username": "ana", "role": "customer", "isOperator": false, "messageCount": 2, "lastMessageAt": null }),
        ),
        person(
            json!({ "platform": "telegram", "platformUserId": "777", "displayName": "Kien",
            "username": null, "role": "operator", "isOperator": true, "messageCount": 0, "lastMessageAt": null }),
        ),
        person(
            json!({ "platform": "telegram", "platformUserId": "51", "displayName": " ",
            "username": "minh", "role": "staff", "isOperator": false, "messageCount": 1, "lastMessageAt": null }),
        ),
        person(
            json!({ "platform": "telegram", "platformUserId": "60", "displayName": "",
            "username": null, "role": "blocked", "isOperator": false, "messageCount": 1, "lastMessageAt": null }),
        ),
    ];
    let rows: Vec<(String, String, String)> = people_rows(&people)
        .into_iter()
        .map(|p| (p.name, p.role, p.initial))
        .collect();
    let row = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
    assert_eq!(
        rows,
        [
            row("You", "Operator", "Y"),
            row("Ana Pereira", "Customer", "A"),
            row("@minh", "Staff", "M"),
            row("Someone", "Blocked", "S"),
        ]
    );
}

#[test]
fn notes_body_enforces_unicode_char_limit() {
    assert_eq!(notes_body("short").unwrap(), json!({ "notes": "short" }));
    let long = "é".repeat(NOTES_MAX_CHARS + 1);
    assert!(notes_body(&long).unwrap_err().contains("4000"));
    assert!(notes_body(&"é".repeat(NOTES_MAX_CHARS)).is_ok());
}

#[test]
fn channel_route_paths_percent_encode_ids() {
    use super::model::{channel_path, memory_path, messages_path, people_path, tasks_path};
    assert_eq!(channel_path("c/1"), "/api/channels/c%2F1");
    assert_eq!(messages_path("c1"), "/api/channels/c1/messages");
    assert_eq!(memory_path("c 1"), "/api/channels/c%201/memory");
    assert_eq!(tasks_path("c1"), "/api/channels/c1/tasks");
    assert_eq!(people_path("c1"), "/api/channels/c1/people");
}

#[test]
fn step_selection_navigates_channel_list_with_bounds() {
    use super::model::step_selection;
    let ids = ["a", "b", "c"];
    assert_eq!(step_selection(&ids, Some("a"), "down"), Some(1));
    assert_eq!(step_selection(&ids, Some("c"), "down"), None);
    assert_eq!(step_selection(&ids, Some("b"), "up"), Some(0));
    assert_eq!(step_selection(&ids, None, "end"), Some(2));
}

// Failure case: one failed review refresh blanks a section that was already showing data.
#[test]
fn section_merge_preserves_loaded_data_on_refresh_error() {
    use super::merge;
    use crate::client::ApiError;
    let err = |message: &str| ApiError {
        message: message.to_owned(),
        status_code: Some(502),
        code: None,
        retryable: true,
    };
    let mut slot: super::Section<u32> = None;
    merge(&mut slot, Err(err("down")));
    assert_eq!(
        slot,
        Some(Err("down".to_owned())),
        "no data yet: show the error"
    );
    merge(&mut slot, Ok(3));
    assert_eq!(slot, Some(Ok(3)));
    merge(&mut slot, Err(err("down again")));
    assert_eq!(slot, Some(Ok(3)), "a later failure keeps the shown data");
}

// Failure cases: a pending chat hides among the active ones, the list reorders the server's
// order inside a stack, labels show when nothing waits, or the arrow keys walk a different
// order than the one on screen.
#[test]
fn list_sections_groups_pending_first_and_omits_unneeded_headers() {
    use super::model::{CHATS_LABEL, REVIEW_LABEL, list_sections, shown_order};
    let with = |id: &str, state: ChannelState| {
        let mut c = group();
        c.id = id.into();
        c.state = state;
        c
    };
    let list = vec![
        with("p1", ChannelState::Pending),
        with("a1", ChannelState::Active),
        with("p2", ChannelState::Pending),
        with("b1", ChannelState::Blocked),
    ];
    let shape: Vec<(Option<&str>, Vec<&str>)> = list_sections(&list)
        .into_iter()
        .map(|s| (s.label, s.channels.iter().map(|c| c.id.as_str()).collect()))
        .collect();
    assert_eq!(
        shape,
        [
            (Some(REVIEW_LABEL), vec!["p1", "p2"]),
            (Some(CHATS_LABEL), vec!["a1", "b1"]),
        ]
    );
    assert_eq!(shown_order(&list), ["p1", "p2", "a1", "b1"]);

    let quiet = vec![
        with("a1", ChannelState::Active),
        with("x", ChannelState::Paused),
    ];
    let sections = list_sections(&quiet);
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].label, None, "no labels when nothing waits");

    let waiting = vec![with("p1", ChannelState::Pending)];
    assert_eq!(list_sections(&waiting).len(), 1, "no empty Chats stack");
}

// Failure cases: one person's messages in a row repeat their name, two different people with
// the same display name (or no name) merge, or the stack loses the order they came in.
#[test]
fn held_groups_merges_consecutive_same_sender_messages_by_user_id() {
    use super::model::held_groups;
    let message = |id: &str, user: Option<&str>, name: &str, text: &str| -> ChannelMessage {
        serde_json::from_value(json!({
            "id": id, "direction": "in", "senderUserId": user, "senderName": name,
            "text": text, "state": "held", "createdAt": format!("2026-12-04T09:1{id}:00Z"),
        }))
        .unwrap()
    };
    let rows = [
        message("1", Some("42"), "Thao", "Hi!"),
        message("2", Some("42"), "Thao", "We resell tea."),
        message("3", Some("43"), "Thao", "Another Thao"),
        message("4", None, "", "anon one"),
        message("5", None, "", "anon two"),
        message("6", Some("42"), "Thao", "Back again"),
    ];
    let held: Vec<&ChannelMessage> = rows.iter().collect();
    let groups = held_groups(&held);
    let shape: Vec<(&str, &str, Vec<&str>)> = groups
        .iter()
        .map(|g| (g.sender, g.created_at, g.texts.clone()))
        .collect();
    assert_eq!(
        shape,
        [
            (
                "Thao",
                "2026-12-04T09:11:00Z",
                vec!["Hi!", "We resell tea."]
            ),
            ("Thao", "2026-12-04T09:13:00Z", vec!["Another Thao"]),
            (
                "Someone",
                "2026-12-04T09:14:00Z",
                vec!["anon one", "anon two"]
            ),
            ("Thao", "2026-12-04T09:16:00Z", vec!["Back again"]),
        ]
    );
}

// Failure cases: items show out of the page's order, a kind with nothing gets an empty
// section, or an item from a removed bot or a newer kind fails to parse.
#[test]
fn memory_sections_groups_known_and_unknown_kinds_in_display_order() {
    let item = |id: &str, kind: &str| {
        json!({
            "id": id, "kind": kind, "text": format!("text {id}"), "writtenBy": "main",
            "writtenByName": "Dino", "sourceMessageId": null,
            "updatedAt": "2026-12-04T18:40:00Z",
        })
    };
    let memory: ChannelMemory = serde_json::from_value(json!({
        "channelId": "c1", "headline": "Chairs", "itemsLeft": 25,
        "items": [
            item("a1", "about"), item("d1", "decided"), item("i1", "instruction"),
            item("l1", "lesson"), item("a2", "about"), item("n1", "someday_kind"),
            { "id": "x", "kind": "open", "text": "Ship date", "writtenBy": null,
              "writtenByName": null, "updatedAt": "2026-12-04T18:40:00Z" },
        ],
    }))
    .expect("memory parses");
    let shown: Vec<(MemoryKind, Vec<&str>)> = memory_sections(&memory.items)
        .into_iter()
        .map(|(kind, items)| (kind, items.iter().map(|i| i.id.as_str()).collect()))
        .collect();
    assert_eq!(
        shown,
        [
            (MemoryKind::About, vec!["a1", "a2"]),
            (MemoryKind::Decided, vec!["d1"]),
            (MemoryKind::Open, vec!["x"]),
            (MemoryKind::Instruction, vec!["i1"]),
            (MemoryKind::Lesson, vec!["l1"]),
            (MemoryKind::Other, vec!["n1"]),
        ]
    );
    assert_eq!(memory.items[6].written_by, None);
    assert!(memory_sections(&[]).is_empty());
    assert_eq!(MemoryKind::Open.label(), "Still Open");
}
