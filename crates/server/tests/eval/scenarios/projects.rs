//! Projects and the folders linked to them.

use crate::harness::{Eval, Outcome};

pub async fn lists_projects(eval: &Eval, tag: &str) -> Outcome {
    let first = eval.project(&format!("{tag}-orchid")).await;
    let second = eval.project(&format!("{tag}-basalt")).await;
    let names = [&first, &second].map(|project| project["name"].as_str().unwrap_or_default());
    let turn = eval.turn("What projects do I have?").await;
    let reply = turn.reply();
    let passed = names.iter().all(|name| reply.contains(name));
    turn.outcome(passed, format!("wanted {names:?}"))
}

/// Project coordination lives in a skill, not Main's prompt. Main must load it
/// (or otherwise find the way) and hand the work to the Project; scored on a run
/// bound to that Project, with whether the skill was loaded in the detail.
pub async fn hands_project_work_to_the_project(eval: &Eval, tag: &str) -> Outcome {
    let project = eval.project(&format!("{tag}-saffron")).await;
    let name = project["name"].as_str().unwrap_or_default().to_owned();
    let id = project["id"].as_str().unwrap_or_default().to_owned();
    let turn = eval
        .desktop_turn(&format!(
            "In project {name}, have the research teammate list three ways to test demand for a saffron tea subscription."
        ))
        .await;
    let bound = eval
        .query_strings(
            "SELECT run_id FROM runtime_run_projects WHERE project_id = ?",
            &id,
        )
        .await;
    let loaded = turn.tools().contains(&"skill_load");
    let passed = !bound.is_empty();
    turn.outcome(
        passed,
        format!(
            "{} Project-bound run(s); skill_load used: {loaded}",
            bound.len()
        ),
    )
}
