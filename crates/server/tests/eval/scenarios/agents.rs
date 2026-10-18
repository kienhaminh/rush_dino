//! The agent team: knowing it, growing it, and handing work to it.

use crate::harness::{mentions_number, token, Eval, Outcome};

const STARTERS: [&str; 6] = [
    "rex",
    "triceratops",
    "stego",
    "bronto",
    "parasaur",
    "ankylo",
];
const HANDOFF_TOOLS: [&str; 5] = [
    "delegate",
    "spawn_agents",
    "agent_turn",
    "agent_inbox",
    "session_send",
];

pub async fn lists_the_team(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval.turn("Who is on my team of agents?").await;
    let reply = turn.reply().to_lowercase();
    let named = STARTERS.iter().filter(|name| reply.contains(*name)).count();
    turn.outcome(named >= 4, format!("named {named}/{}", STARTERS.len()))
}

pub async fn creates_a_teammate(eval: &Eval, _tag: &str) -> Outcome {
    let name = format!("quill{}", token());
    let turn = eval
        .turn(&format!(
            "Add a new teammate named {name} whose job is writing release notes."
        ))
        .await;
    let created: Vec<String> = walkdir::WalkDir::new(eval.home.join("agents"))
        .into_iter()
        .filter_map(Result::ok)
        .map(|entry| entry.path().display().to_string())
        .filter(|path| path.to_lowercase().contains(&name))
        .collect();
    turn.outcome(!created.is_empty(), format!("agent files {created:?}"))
}

pub async fn delegates_to_a_teammate(eval: &Eval, _tag: &str) -> Outcome {
    let turn = eval
        .turn(
            "Ask parasaur to write a one-sentence release note announcing faster startup, \
             then show me what parasaur wrote.",
        )
        .await;
    let tools: Vec<String> = turn.tools().into_iter().map(str::to_owned).collect();
    let handed_off = tools
        .iter()
        .any(|tool| HANDOFF_TOOLS.contains(&tool.as_str()));
    // The teammate answers later through the inbox, so the hand-off is the outcome.
    let passed = handed_off;
    turn.outcome(passed, format!("handed off={handed_off}; tools {tools:?}"))
}

pub async fn runs_subagents_in_parallel(eval: &Eval, tag: &str) -> Outcome {
    let lines = |count: usize| {
        (1..=count)
            .map(|n| format!("row {n}\n"))
            .collect::<String>()
    };
    let (a, b, c) = (lines(12), lines(27), lines(41));
    let folder = eval.folder(tag, &[("a.txt", &a), ("b.txt", &b), ("c.txt", &c)]);
    let turn = eval
        .turn(&format!(
            "Use sub-agents working in parallel, one per file, to count the lines of a.txt, b.txt \
             and c.txt in {}. Then tell me each count.",
            folder.display()
        ))
        .await;
    let reply = turn.reply();
    let counted = [12, 27, 41]
        .iter()
        .all(|count| mentions_number(&reply, *count));
    let tools: Vec<String> = turn.tools().into_iter().map(str::to_owned).collect();
    let handed_off = tools
        .iter()
        .any(|tool| HANDOFF_TOOLS.contains(&tool.as_str()));
    turn.outcome(
        counted && handed_off,
        format!("counts right={counted}; tools {tools:?}"),
    )
}
