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
    state.agents_loaded = true;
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

    // What is stuck comes first, and counts.
    state.agents[1].mood = crate::models::AgentMood::Blocked;
    let stuck = look(&state, false);
    assert_eq!((stuck.face, stuck.waiting), (Face::Asleep, 3));
    assert_eq!(stuck.says, "1 thing is stuck\n2 things need you");

    state.server_status = ServerStatus::Error("refused".into());
    let away = look(&state, true);
    assert_eq!(
        (away.face, away.waiting, away.unread),
        (Face::Away, 0, false)
    );
}

// Failure cases: a turn another bot started stands as the operator's words, a tool's output or an
// empty message shows as a reply, or a reply from yesterday is still on the panel.
#[test]
fn the_answer_is_the_newest_reply_while_it_is_news() {
    let team_turn = "[Started by agent scout, not the user]\n\nDone with the search.";
    let said = |id: &str, minute: u32| ChatMessage {
        created_at: Some(format!("2026-12-24T16:{minute:02}:00Z")),
        ..message(id, ChatRole::Assistant, "Here they are")
    };
    let messages = [
        said("1", 40),
        message("2", ChatRole::User, "Find me a hotel"),
        said("3", 45),
        message("4", ChatRole::Tool, "{}"),
        message("5", ChatRole::Assistant, "  "),
        message("6", ChatRole::User, team_turn),
    ];
    let id = |messages: &[ChatMessage], unread: bool| {
        answer(messages, unread, now()).map(|reply| reply.id.clone())
    };
    assert_eq!(id(&messages, false).as_deref(), Some("3"));
    assert_eq!(newest_reply(&messages), Some("3"));
    // Just asked: the reply before that answers something else.
    assert_eq!(id(&messages[..2], true), None);
    assert_eq!(id(&[], true), None);

    let old = [said("1", 10)];
    assert_eq!(id(&old, false), None);
    assert_eq!(id(&old, true).as_deref(), Some("1"));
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
