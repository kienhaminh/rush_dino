use serde_json::{Value, json};

use super::*;
use crate::state::ServerStatus;

fn now() -> DateTime<Utc> {
    "2026-12-24T17:00:00Z".parse().unwrap()
}

fn read<T: serde::de::DeserializeOwned>(base: Value, more: Value) -> T {
    let mut all = base;
    all.as_object_mut()
        .unwrap()
        .extend(more.as_object().unwrap().clone());
    serde_json::from_value(all).unwrap()
}

fn bot(id: &str, name: &str, more: Value) -> AgentSummary {
    read(json!({"id": id, "name": name}), more)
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

fn team() -> Vec<AgentSummary> {
    vec![
        bot("main", "Dino", json!({})),
        bot("a", "Architect", json!({})),
        bot("b", "Builder", json!({})),
        bot("c", "Critic", json!({})),
    ]
}

fn told(lines: &[Line]) -> Vec<(&str, &str, &str, &str)> {
    lines
        .iter()
        .map(|line| (&*line.title, &*line.who, &*line.says, &*line.when))
        .collect()
}

#[test]
fn each_bot_at_work_has_a_line_with_its_step_and_since_when() {
    let mut team = team();
    team[1] = bot(
        "a",
        "Architect",
        json!({"mood": "focused", "currentStep": "Compare the two",
               "activeTask": "a: [Board task: Task old"}),
    );
    team[2] = bot(
        "b",
        "Builder",
        json!({"mood": "researching", "activity": "searching",
               "activeTask": "b: Find a **hotel** near the office"}),
    );
    team[3] = bot(
        "c",
        "Critic",
        json!({"mood": "focused", "activeTask": "c: [Team room] go"}),
    );
    let mut state = state(team);
    state.runs_since = [("agent:b", "16:20"), ("agent:a", "16:48")]
        .map(|(run, at)| (run.to_owned(), format!("2026-12-24T{at}:00Z")))
        .into();
    let brief = brief(&state, now());
    assert_eq!(
        told(&brief.working),
        [
            (
                "Find a hotel near the office",
                "Builder",
                "Searching",
                "40m"
            ),
            ("Architect", "", "Compare the two", "12m"),
            ("Critic", "", "Working", ""),
        ]
    );
    assert_eq!(brief.working[1].opens, Opens::Chat("a".to_owned()));
    assert_eq!(brief.resting, ["main"]);
}

#[test]
fn blocked_bot_and_waiting_approval_appear_under_stuck_and_reviews() {
    let mut team = team();
    team[1] = bot(
        "a",
        "Architect",
        json!({"mood": "blocked", "activeTask": "auto_paused_failures"}),
    );
    team[2].mood = crate::models::AgentMood::WaitingApproval;
    let request = json!({
        "requestId": "1", "agentId": "c",
        "payload": {"spec": {"kind": "question", "version": 1, "title": "Which one?", "fields": []}},
    });
    let mut state = state(team);
    state.needs_you = vec![serde_json::from_value(request).unwrap()];
    let brief = brief(&state, now());
    assert_eq!(
        told(&brief.stuck),
        [(
            "Architect",
            "",
            "Paused after failing several times in a row",
            ""
        )]
    );
    assert_eq!(
        told(&brief.reviews),
        [("Builder", "", "Waiting for your answer", "")]
    );
    assert_eq!((brief.needs_you(), brief.calls()), (2, 3));

    state.agents_loaded = false;
    assert_eq!(
        super::brief(&state, now()),
        Brief {
            asks: 1,
            ..Brief::default()
        }
    );
}

// Failure cases: what was asked does not show as work until the server says so, a turn a bot
// started stands under the operator's words, or a failed run looks like rest.
#[test]
fn dino_works_on_what_was_asked() {
    let mut state = state(team());
    let ask = |id: &str, words: &str| ChatMessage {
        id: id.to_owned(),
        role: ChatRole::User,
        content: words.to_owned(),
        tool_calls: None,
        rich_content: None,
        thinking: None,
        created_at: Some("2026-12-24T16:58:00Z".to_owned()),
        trace_id: None,
    };
    state.messages = vec![ask("optimistic-1", "Find me a hotel")].into();
    let asked = brief(&state, now());
    let line = [("Find me a hotel", "Dino", "Thinking", "2m")];
    assert_eq!(told(&asked.working), line);
    assert_eq!(asked.resting, ["a", "b", "c"]);

    state.messages = vec![ask("1", "Find me a hotel")].into();
    assert!(brief(&state, now()).working.is_empty());
    let run = |state: &str| {
        serde_json::from_value(json!({"activeRun": {
            "id": "r", "state": state, "error": "The model refused.",
        }}))
        .unwrap()
    };
    state.conversation_state = Some(run("running"));
    assert_eq!(told(&brief(&state, now()).working), line);
    state.conversation_state = Some(run("failed"));
    assert_eq!(
        told(&brief(&state, now()).stuck),
        [("Find me a hotel", "Dino", "The model refused.", "")]
    );

    let turn = "[Started by agent scout, not the user]\n\nDone with the search.";
    state.messages = vec![ask("1", "Find me a hotel"), ask("2", turn)].into();
    state.conversation_state = Some(run("running"));
    assert_eq!(
        told(&brief(&state, now()).working),
        [("Dino", "", "Thinking", "")]
    );
}

// Failure cases: the sentence hides what is stuck behind who works, or says that nothing is stuck
// when something is.
#[test]
fn the_headline_leads_with_what_matters_most() {
    let line = |bot: &str| Line {
        opens: Opens::Chat(bot.to_owned()),
        bot: Some(bot.to_owned()),
        presence: BotPresence::Working,
        title: String::new(),
        who: String::new(),
        says: String::new(),
        when: String::new(),
    };
    let mut brief = Brief {
        resting: vec![DINO.to_owned()],
        ..Brief::default()
    };
    let says = |brief: &Brief| {
        let (first, rest) = brief.headline("Rex");
        format!("{first} / {rest}")
    };
    assert_eq!(says(&brief), "Rex is resting / ");
    brief.resting.push("a".to_owned());
    brief.todo = 4;
    assert_eq!(says(&brief), "All bots are resting / 4 to do");
    brief.waiting = vec![line("a")];
    assert_eq!(says(&brief), "No bot is working / 1 waiting, 4 to do");
    brief.working = vec![line(DINO)];
    assert_eq!(says(&brief), "Rex is working / Nothing is stuck, 4 to do");
    brief.working.push(line("a"));
    brief.asks = 1;
    assert_eq!(
        says(&brief),
        "1 thing needs you / 2 working, nothing is stuck, 4 to do"
    );
    brief.stuck = vec![line("b"), line("c")];
    assert_eq!(
        says(&brief),
        "2 things are stuck / 1 needs you, 2 working, 4 to do"
    );
}
