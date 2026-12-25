use serde_json::json;

use super::*;
use crate::models::{InputRequest, InputRequestPayload, InputRequestSpec};
use crate::state::ServerStatus;

fn now() -> DateTime<Utc> {
    "2026-12-24T17:00:00Z".parse().unwrap()
}

fn bot(id: &str, name: &str, more: serde_json::Value) -> AgentSummary {
    let mut bot = json!({"id": id, "name": name});
    bot.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    serde_json::from_value(bot).unwrap()
}

fn asks(id: &str, agent: Option<&str>) -> InputRequest {
    InputRequest {
        request_id: id.to_owned(),
        computer: None,
        paused: None,
        agent_id: agent.map(str::to_owned),
        session_id: None,
        conversation_id: None,
        run_id: None,
        payload: InputRequestPayload {
            spec: InputRequestSpec {
                kind: "question".to_owned(),
                version: 1,
                columns: 1,
                sections: Vec::new(),
                title: "Which one?".to_owned(),
                description: None,
                submit_label: None,
                cancel_label: None,
                fields: Vec::new(),
            },
        },
        created_at: None,
    }
}

fn state(agents: Vec<AgentSummary>) -> AppState {
    let mut state = AppState::new_idle();
    state.server_status = ServerStatus::Ready(
        serde_json::from_value(json!({"status": "ok", "apiLevel": u32::MAX, "version": "9.9.9"}))
            .unwrap(),
    );
    state.agents = agents;
    state
}

fn message(id: &str, role: ChatRole, content: &str) -> ChatMessage {
    ChatMessage {
        id: id.to_owned(),
        role,
        content: content.to_owned(),
        tool_calls: None,
        rich_content: None,
        thinking: None,
        created_at: None,
        trace_id: None,
    }
}

// Failure cases: a bot at work is missed, one that waits is lost below, a bot listed under
// "Needs you" shows twice, or one that finished long ago still takes a row.
#[test]
fn the_team_lists_who_needs_you_then_who_works_then_who_just_finished() {
    let mut state = state(vec![
        bot("main", "Dino", json!({"mood": "focused"})),
        bot("a", "Architect", json!({"mood": "focused"})),
        bot(
            "b",
            "Builder",
            json!({"lastCompletedAt": "2026-12-24T16:56:00Z"}),
        ),
        bot("c", "Critic", json!({"mood": "blocked"})),
        bot(
            "d",
            "Driver",
            json!({"lastCompletedAt": "2026-12-24T16:59:40Z"}),
        ),
        bot(
            "e",
            "Editor",
            json!({"lastCompletedAt": "2026-12-24T12:00:00Z"}),
        ),
        bot("f", "Finder", json!({"mood": "waiting_approval"})),
    ]);
    state.needs_you = vec![asks("1", Some("f"))];
    let team = team(&state, now());
    let busy: Vec<_> = team.busy.iter().map(|bot| bot.id.as_str()).collect();
    assert_eq!(busy, ["c", "a"]);
    assert_eq!(
        team.finished,
        [
            ("d".to_owned(), "Finished just now".to_owned()),
            ("b".to_owned(), "Finished 4m ago".to_owned())
        ]
    );
    assert_eq!(team.resting, ["e"]);
}

// Failure cases: the icon sleeps while a bot works, stays awake without a server, or its
// tooltip leaves out what the operator has to know first.
#[test]
fn the_icon_says_what_is_going_on() {
    let mut state = state(vec![
        bot("main", "Rex", json!({})),
        bot("a", "Architect", json!({})),
    ]);
    let resting = look(&state, false);
    assert_eq!((resting.face, resting.waiting), (Face::Asleep, 0));
    assert_eq!(resting.says, "All bots are resting");

    state.agents[1].mood = crate::models::AgentMood::Focused;
    state.needs_you = vec![asks("1", None), asks("2", None)];
    let busy = look(&state, true);
    assert_eq!(
        (busy.face, busy.waiting, busy.unread),
        (Face::Awake, 2, true)
    );
    assert_eq!(
        busy.says,
        "2 things need you\nNew reply from Rex\n1 bot is working"
    );

    state.server_status = ServerStatus::Error("refused".into());
    let away = look(&state, true);
    assert_eq!(
        (away.face, away.waiting, away.unread),
        (Face::Away, 0, false)
    );
}

// Failure cases: a turn another bot started stands as the operator's words, a tool's output or
// an empty message shows as a reply, or an old reply pushes the newest out.
#[test]
fn the_exchange_is_the_last_question_and_the_newest_replies() {
    let team_turn = "[Started by agent scout, not the user]\n\nDone with the search.";
    let messages = [
        message("1", ChatRole::Assistant, "Earlier"),
        message("2", ChatRole::User, "Find me a hotel"),
        message("3", ChatRole::Assistant, "On it"),
        message("4", ChatRole::Tool, "{}"),
        message("5", ChatRole::Assistant, "  "),
        message("6", ChatRole::User, team_turn),
        message("7", ChatRole::Assistant, "Scout found four"),
        message("8", ChatRole::Assistant, "Two have a pool"),
        message("9", ChatRole::Assistant, "Here they are"),
    ];
    let ids = |exchange: &Exchange<'_>| -> Vec<String> {
        exchange.replies.iter().map(|m| m.id.clone()).collect()
    };
    let last = exchange(&messages);
    assert_eq!(last.asked.unwrap().id, "2");
    assert_eq!(ids(&last), ["7", "8", "9"]);
    assert!(last.before.is_none());
    assert_eq!(newest_reply(&messages), Some("9"));

    let nothing_asked = exchange(&messages[5..]);
    assert!(nothing_asked.asked.is_none());
    assert_eq!(ids(&nothing_asked), ["9"]);
    assert!(exchange(&[]).is_empty());

    // Just asked: what Dino said last stays until the answer is there.
    let waiting = exchange(&messages[..2]);
    assert_eq!(waiting.before.unwrap().id, "1");
    assert_eq!(waiting.asked.unwrap().id, "2");
    assert!(exchange(&messages[1..2]).before.is_none());
}

// Failure cases: opening the app marks old replies as new, a reply that came unseen shows no
// dot, a look does not clear it, or switching conversations brings one.
#[test]
fn a_reply_is_unread_until_the_operator_looks() {
    let mut unread = Unread::default();
    assert!(!unread.update("desktop", Some("1"), false));
    assert!(!unread.update("desktop", Some("1"), false));
    assert!(unread.update("desktop", Some("2"), false));
    assert!(unread.update("desktop", Some("2"), false));
    assert!(!unread.update("desktop", Some("2"), true));
    assert!(!unread.update("desktop", Some("2"), false));
    assert!(!unread.update("desktop", Some("3"), true));
    assert!(!unread.update("other", Some("9"), false));
    // The first reply of an empty conversation is news too.
    assert!(!unread.update("empty", None, false));
    assert!(unread.update("empty", Some("1"), false));
}
