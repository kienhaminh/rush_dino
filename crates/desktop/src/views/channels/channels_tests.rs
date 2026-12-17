use serde_json::json;

use super::model::{
    Channel, ChannelMemory, ChannelMessage, ChannelPerson, ChannelState, ChannelWork, ChipTone,
    KindMark, MemoryKind, NOTES_MAX_CHARS, Tone, WorkIcon, WorkLink, held_messages,
    memory_sections, notes_body, people_rows, selected_channel, state_needs_confirmation,
    work_rows,
};
use crate::models::board::BoardDotTone;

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

fn work(value: serde_json::Value) -> ChannelWork {
    serde_json::from_value(value).expect("work item parses")
}

fn person(value: serde_json::Value) -> ChannelPerson {
    serde_json::from_value(value).expect("person parses")
}

#[test]
fn a_channel_reads_the_server_shape_with_or_without_the_review_fields() {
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
fn the_list_line_shows_waiting_messages_or_headline_without_repeating_the_badge() {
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
fn each_kind_has_its_own_avatar_mark() {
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

#[test]
fn the_picked_channel_falls_back_to_the_first() {
    let mut second = group();
    second.id = "c2".into();
    let list = vec![group(), second];
    assert_eq!(
        selected_channel(&list, Some("c2")).map(|c| c.id.as_str()),
        Some("c2")
    );
    assert_eq!(
        selected_channel(&list, Some("gone")).map(|c| c.id.as_str()),
        Some("c1")
    );
    assert!(selected_channel(&[], None).is_none());
}

// Regression: with no row clicked the page showed the list's first chat, so a 5 s refresh
// that reordered the list swapped the open chat, and "Block chat" hit the new first one.
#[test]
fn a_refresh_that_reorders_the_list_keeps_the_shown_chat() {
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
fn a_pending_chat_shows_only_its_held_incoming_messages() {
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

// Failure cases: what needs the operator sinks under the tasks, a task status reads with a
// stale label ("Backlog"), or a row without a target pretends to be a link.
#[test]
fn started_work_puts_needs_you_first_with_board_labels_and_links() {
    let items = vec![
        work(
            json!({ "id": "task:t1", "kind": "task", "title": "Confirm the ship date", "botId": "ankylo",
            "botName": "Ankylo", "status": "in_progress", "needsYou": false, "taskId": "t1", "requestId": null,
            "createdAt": "2026-12-04T18:00:00Z", "updatedAt": "2026-12-04T18:00:00Z" }),
        ),
        work(
            json!({ "id": "task:t2", "kind": "task", "title": "Queue the invoice", "botId": null,
            "botName": null, "status": "backlog", "needsYou": false, "taskId": null,
            "createdAt": "2026-12-04T18:00:00Z", "updatedAt": "2026-12-04T18:00:00Z" }),
        ),
        work(
            json!({ "id": "input:r1", "kind": "question", "title": "Ana asks for 10% off", "botId": "main",
            "botName": "Dino", "status": "needs_you", "needsYou": true, "taskId": null, "requestId": "r1",
            "createdAt": "2026-12-04T18:00:00Z", "updatedAt": "2026-12-04T18:00:00Z" }),
        ),
        work(
            json!({ "id": "msg:m1", "kind": "blocker", "title": "Stock system is down", "botId": "ankylo",
            "botName": "Ankylo", "status": "needs_you", "needsYou": true,
            "createdAt": "2026-12-04T18:00:00Z", "updatedAt": "2026-12-04T18:00:00Z" }),
        ),
    ];
    let rows = work_rows(&items);
    assert_eq!(
        rows.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(),
        ["input:r1", "msg:m1", "task:t1", "task:t2"]
    );
    assert_eq!(rows[0].chip(), ("Needs you", ChipTone::NeedsYou));
    assert_eq!(rows[0].link(), Some(WorkLink::Attention));
    assert_eq!(rows[0].icon(), WorkIcon::Question);
    assert_eq!(rows[1].icon(), WorkIcon::Blocker);
    assert_eq!(
        rows[2].chip(),
        ("In progress", ChipTone::Board(BoardDotTone::Running))
    );
    assert_eq!(rows[2].link(), Some(WorkLink::Task("t1".into())));
    assert_eq!(rows[2].icon(), WorkIcon::Task);
    let mut decision = (*rows[2]).clone();
    decision.needs_you = true;
    assert_eq!(decision.link(), Some(WorkLink::Task("t1".into())));
    assert_eq!(rows[2].byline(), "Ankylo");
    assert_eq!(
        rows[3].chip(),
        ("To do", ChipTone::Board(BoardDotTone::Queued))
    );
    assert_eq!(rows[3].link(), None, "a task without an id is not a link");
    assert_eq!(rows[3].byline(), "Unassigned");
}

// Failure cases: the operator shows under a raw Telegram name instead of "You", sinks below
// strangers, or a nameless person shows a blank row.
#[test]
fn people_list_the_operator_first_as_you_with_read_only_roles() {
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
fn blocking_asks_first_and_other_changes_do_not() {
    assert!(state_needs_confirmation(
        ChannelState::Pending,
        ChannelState::Blocked
    ));
    assert!(!state_needs_confirmation(
        ChannelState::Pending,
        ChannelState::Active
    ));
    assert!(!state_needs_confirmation(
        ChannelState::Blocked,
        ChannelState::Blocked
    ));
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
    use super::model::{channel_path, memory_path, messages_path, people_path, tasks_path};
    assert_eq!(channel_path("c/1"), "/api/channels/c%2F1");
    assert_eq!(messages_path("c1"), "/api/channels/c1/messages");
    assert_eq!(memory_path("c 1"), "/api/channels/c%201/memory");
    assert_eq!(tasks_path("c1"), "/api/channels/c1/tasks");
    assert_eq!(people_path("c1"), "/api/channels/c1/people");
}

#[test]
fn a_late_or_foreign_detail_read_is_dropped() {
    use super::model::read_applies;
    assert!(read_applies(4, 4, "c1", Some("c1")));
    assert!(
        !read_applies(3, 4, "c1", Some("c1")),
        "a newer read started"
    );
    assert!(
        !read_applies(4, 4, "c1", Some("c2")),
        "the operator picked another channel"
    );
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

// Failure case: one failed review refresh blanks a section that was already showing data.
#[test]
fn a_failed_refresh_keeps_the_section_it_already_shows() {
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
fn pending_chats_stack_under_to_review_above_the_other_chats() {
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

// Failure case: every row repeats "Active", or a paused or blocked chat looks active.
#[test]
fn a_row_names_only_an_unusual_state() {
    assert!(!ChannelState::Pending.named_on_row());
    assert!(!ChannelState::Active.named_on_row());
    assert!(ChannelState::Paused.named_on_row());
    assert!(ChannelState::Blocked.named_on_row());
}

// Failure cases: one person's messages in a row repeat their name, two different people with
// the same display name (or no name) merge, or the stack loses the order they came in.
#[test]
fn held_messages_from_one_person_in_a_row_share_a_header() {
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

#[test]
fn the_notes_count_shows_only_near_the_limit() {
    use super::model::notes_count_shown;
    assert!(!notes_count_shown(0));
    assert!(!notes_count_shown(NOTES_MAX_CHARS * 9 / 10 - 1));
    assert!(notes_count_shown(NOTES_MAX_CHARS * 9 / 10));
    assert!(notes_count_shown(NOTES_MAX_CHARS + 1));
}

// Failure cases: items show out of the page's order, a kind with nothing gets an empty
// section, or an item from a removed bot or a newer kind fails to parse.
#[test]
fn memory_reads_the_server_shape_and_shows_each_kind_in_the_pages_order() {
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
    assert_eq!(MemoryKind::Open.label(), "Still open");
}
