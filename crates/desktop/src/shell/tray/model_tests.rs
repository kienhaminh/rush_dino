use serde_json::json;

use super::*;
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
fn tray_look_reflects_working_stuck_unread_and_offline_states() {
    let mut state = state(vec![
        bot("main", "Rex", json!({})),
        bot("a", "Architect", json!({})),
    ]);
    let resting = look(&state, false);
    assert_eq!((resting.face, resting.waiting), (Face::Asleep, 0));
    assert_eq!(resting.says, "All bots are resting");

    state.agents[1].mood = crate::models::AgentMood::Focused;
    let busy = look(&state, true);
    assert_eq!(
        (busy.face, busy.waiting, busy.unread),
        (Face::Awake, 0, true)
    );
    assert_eq!(busy.says, "New reply from Rex\n1 bot is working");

    // Failed run surfaces as stuck.
    state.agents[1].mood = crate::models::AgentMood::Idle;
    state.conversation_state = Some(
        serde_json::from_value(json!({"activeRun": {
            "id": "r1", "state": "failed", "error": "The model refused."
        }}))
        .unwrap(),
    );
    let stuck = look(&state, false);
    assert_eq!((stuck.face, stuck.waiting), (Face::Asleep, 1));
    assert_eq!(stuck.says, "1 thing is stuck");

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
fn tray_answer_picks_recent_assistant_reply_and_skips_stale_or_non_replies() {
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
fn unread_tracker_marks_new_replies_until_viewed_or_switched() {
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
