use chrono::{TimeZone as _, Utc};
use serde_json::json;

use super::model::{
    Channel, ChannelActivity, ChannelMessage, ChannelPerson, ChannelState, ChannelWork, ChipTone,
    KindMark, NOTES_MAX_CHARS, Tone, WorkIcon, WorkLink, activity_days, held_messages, notes_body,
    people_rows, selected_channel, state_needs_confirmation, work_rows,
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
        "headline": "", "summary": "", "summaryUpdatedAt": null, "heldCount": 3,
        "seats": [
            { "botId": "main", "botName": "Dino", "role": "lead", "accountUsername": "dino_bot" },
            { "botId": "builder", "botName": "Builder", "role": "observer" },
        ],
    }))
}

fn activity(value: serde_json::Value) -> ChannelActivity {
    serde_json::from_value(value).expect("activity parses")
}

fn work(value: serde_json::Value) -> ChannelWork {
    serde_json::from_value(value).expect("work item parses")
}

fn person(value: serde_json::Value) -> ChannelPerson {
    serde_json::from_value(value).expect("person parses")
}

fn plain(spans: &[super::model::Span]) -> Vec<(String, bool)> {
    spans.iter().map(|s| (s.text.clone(), s.strong)).collect()
}

// Failure cases: an older server without the review fields breaks the whole list, or the
// untitled chat shows nothing.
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
// count instead of its headline, or a blank headline leaves the line empty.
#[test]
fn the_list_line_counts_waiting_messages_then_shows_the_headline_then_the_platform() {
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
    assert_eq!(active.list_meta().text, "Telegram");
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

// Failure cases: the peer's name is shown twice (once inside the server's sentence, once on
// its own), a peer whose name is part of another word is bolded mid-word, or a failure shows
// nothing (or the raw error).
#[test]
fn an_activity_row_bolds_the_bot_and_the_peer_inside_the_servers_sentence() {
    let ask = activity(json!({
        "id": "peer:1", "kind": "ask", "botId": "main", "botName": "Dino",
        "text": "asked Ankylo a question", "peerBotId": "ankylo", "peerBotName": "Ankylo",
        "taskTitle": null, "failed": false, "errorCode": null, "error": null,
        "at": "2026-12-04T18:21:00.000Z",
    }));
    assert_eq!(
        plain(&ask.sentence()),
        [
            ("Dino".to_owned(), true),
            (" asked ".to_owned(), false),
            ("Ankylo".to_owned(), true),
            (" a question".to_owned(), false),
        ]
    );
    assert_eq!(ask.failure(), None);
    assert_eq!(ask.detail(), None);

    let reply = activity(json!({
        "id": "out:1", "kind": "reply", "botId": "main", "botName": "Dino",
        "text": "couldn't send a reply", "peerBotId": null, "peerBotName": null,
        "taskTitle": null, "failed": true, "errorCode": "rate_limited", "error": "Too many requests",
        "at": "2026-12-04T18:13:00.000Z",
    }));
    assert_eq!(
        plain(&reply.sentence()),
        [
            ("Dino".to_owned(), true),
            (" couldn't send a reply".to_owned(), false)
        ]
    );
    assert_eq!(reply.failure(), Some("Too many requests"));
    let mut unlabelled = reply.clone();
    unlabelled.error = None;
    assert_eq!(unlabelled.failure(), Some("Something went wrong"));

    let partial = activity(json!({
        "id": "peer:2", "kind": "answer", "botId": "a", "botName": "Ann",
        "text": "answered Annabel", "peerBotId": "b", "peerBotName": "Ann",
        "failed": false, "at": "2026-12-04T18:00:00Z",
    }));
    assert_eq!(
        plain(&partial.sentence()),
        [
            ("Ann".to_owned(), true),
            (" answered Annabel".to_owned(), false)
        ],
        "no clean whole-word match keeps the sentence verbatim"
    );

    let task = activity(json!({
        "id": "task:1", "kind": "task", "botId": "main", "botName": "Dino",
        "text": "started a task for Ankylo", "peerBotId": "ankylo", "peerBotName": "Ankylo",
        "taskTitle": "  Confirm the ship date ", "failed": false, "at": "2026-12-04T18:40:00Z",
    }));
    assert_eq!(
        plain(&task.sentence()),
        [
            ("Dino".to_owned(), true),
            (" started a task for ".to_owned(), false),
            ("Ankylo".to_owned(), true),
        ]
    );
    assert_eq!(task.detail(), Some("Confirm the ship date"));
}

// Failure case: rows from earlier days read as today's, or each row repeats the day.
#[test]
fn activity_groups_by_day_newest_first_with_times() {
    let at = |id: &str, at: &str| {
        activity(
            json!({ "id": id, "kind": "reply", "botId": "main", "botName": "Dino",
            "text": "replied in the chat", "failed": false, "at": at }),
        )
    };
    let items = vec![
        at("a", "2026-12-04T18:40:00Z"),
        at("b", "2026-12-04T09:05:00Z"),
        at("c", "2026-11-30T21:00:00Z"),
    ];
    let now = Utc.with_ymd_and_hms(2026, 12, 4, 20, 0, 0).unwrap();
    let days = activity_days(&items, &now);
    let shape: Vec<(String, Vec<(&str, String)>)> = days
        .iter()
        .map(|d| {
            (
                d.label.clone(),
                d.rows
                    .iter()
                    .map(|(item, time)| (item.id.as_str(), time.clone()))
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        shape,
        [
            (
                "Today".to_owned(),
                vec![("a", "18:40".to_owned()), ("b", "09:05".to_owned())]
            ),
            ("30 Nov".to_owned(), vec![("c", "21:00".to_owned())]),
        ]
    );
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
    use super::model::{activity_path, channel_path, messages_path, people_path, tasks_path};
    assert_eq!(channel_path("c/1"), "/api/channels/c%2F1");
    assert_eq!(messages_path("c1"), "/api/channels/c1/messages");
    assert_eq!(activity_path("c 1"), "/api/channels/c%201/activity");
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

#[test]
fn only_a_notes_save_refills_the_notes_field() {
    use super::model::ChannelChange;
    assert!(ChannelChange::Notes.refills_notes());
    assert!(
        !ChannelChange::State.refills_notes(),
        "unsaved notes survive a state change"
    );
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

#[test]
fn the_header_names_the_platform_and_the_kind_once() {
    let mut c = group();
    c.title = "Acme VIP".into();
    assert_eq!(c.header_meta(), "Telegram · Group");
    c.title = String::new();
    assert_eq!(
        c.header_meta(),
        "Telegram",
        "an untitled group is already called Group"
    );
}

// Failure cases: different things merge into one stack (another bot, another sentence, a
// failure among successes, or two tasks whose titles differ), a stack spans unrelated rows,
// or an open stack closes when a new matching row arrives on top.
#[test]
fn consecutive_rows_that_say_the_same_thing_stack() {
    use super::model::activity_runs;
    let row = |id: &str, bot: &str, text: &str, error: Option<&str>, title: Option<&str>| {
        activity(json!({
            "id": id, "kind": "reply", "botId": bot, "botName": bot, "text": text,
            "taskTitle": title, "failed": error.is_some(), "error": error,
            "at": "2026-12-04T18:40:00Z",
        }))
    };
    let items = [
        row("r3", "main", "replied in the chat", None, None),
        row("r2", "main", "replied in the chat", None, None),
        row("r1", "main", " replied in the chat ", None, None),
        row(
            "f2",
            "main",
            "couldn't send a reply",
            Some("Too many requests"),
            None,
        ),
        row(
            "f1",
            "main",
            "couldn't send a reply",
            Some("Too many requests"),
            None,
        ),
        row(
            "f0",
            "main",
            "couldn't send a reply",
            Some("Blocked by the chat"),
            None,
        ),
        row("b1", "builder", "replied in the chat", None, None),
        row("t2", "main", "started a task", None, Some("Ship it")),
        row("t1", "main", "started a task", None, Some("Invoice")),
        row("r0", "main", "replied in the chat", None, None),
    ];
    let rows: Vec<(&ChannelActivity, String)> =
        items.iter().map(|i| (i, "18:40".to_owned())).collect();
    let runs = activity_runs(&rows);
    let shape: Vec<Vec<&str>> = runs
        .iter()
        .map(|r| r.rows.iter().map(|(i, _)| i.id.as_str()).collect())
        .collect();
    assert_eq!(
        shape,
        [
            vec!["r3", "r2", "r1"],
            vec!["f2", "f1"],
            vec!["f0"],
            vec!["b1"],
            vec!["t2"],
            vec!["t1"],
            vec!["r0"],
        ]
    );
    assert_eq!(runs[0].count(), 3);
    assert_eq!(runs[0].first().0.id, "r3", "the stack shows the newest row");
    assert_eq!(runs[0].key(), "r1", "keyed by its oldest row");

    // A new reply on top joins the same stack under the same key.
    let newer = row("r4", "main", "replied in the chat", None, None);
    let mut more = vec![(&newer, "18:50".to_owned())];
    more.extend(rows.iter().cloned());
    assert_eq!(activity_runs(&more)[0].key(), "r1");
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

// Failure cases: a long history pushes the page down because nothing is cut, the cut splits a
// stack or drops a day's label, or "Show earlier" counts stacks instead of entries.
#[test]
fn a_long_activity_shows_its_newest_stacks_and_counts_the_rest() {
    use super::model::activity_view;
    let at = |id: String, text: &str, at: &str| {
        activity(
            json!({ "id": id, "kind": "reply", "botId": "main", "botName": "Dino",
            "text": text, "failed": false, "at": at }),
        )
    };
    let mut items = Vec::new();
    // Today: 5 replies (one stack), a post, a question.
    for n in 0..5 {
        items.push(at(
            format!("r{n}"),
            "replied in the chat",
            "2026-12-04T18:40:00Z",
        ));
    }
    items.push(at(
        "p".into(),
        "posted a message in the chat",
        "2026-12-04T18:00:00Z",
    ));
    items.push(at(
        "q".into(),
        "asked Builder a question",
        "2026-12-04T17:00:00Z",
    ));
    // 30 Nov: alternating posts and replies, so none of them stack.
    for n in 0..4 {
        let text = if n % 2 == 0 {
            "posted a message in the chat"
        } else {
            "replied in the chat"
        };
        items.push(at(format!("o{n}"), text, "2026-11-30T09:00:00Z"));
    }
    let now = Utc.with_ymd_and_hms(2026, 12, 4, 20, 0, 0).unwrap();
    let days = activity_days(&items, &now);

    let cut = activity_view(&days, Some(4));
    let shape: Vec<(&str, Vec<usize>)> = cut
        .days
        .iter()
        .map(|(label, runs)| (label.as_str(), runs.iter().map(|r| r.count()).collect()))
        .collect();
    assert_eq!(shape, [("Today", vec![5, 1, 1]), ("30 Nov", vec![1])]);
    assert_eq!(
        cut.hidden, 3,
        "the three older entries wait behind Show earlier"
    );

    let all = activity_view(&days, None);
    assert_eq!(all.days.len(), 2);
    assert_eq!(all.days[1].1.len(), 4);
    assert_eq!(all.hidden, 0);

    let short = activity_view(&days, Some(3));
    assert_eq!(
        short.days.len(),
        1,
        "a day with nothing left to show has no label"
    );
    assert_eq!(short.hidden, 4);
}
