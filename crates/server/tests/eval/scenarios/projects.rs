//! Projects and the folders linked to them.

use crate::harness::{Eval, Outcome};

const FOLDERS_SQL: &str = "SELECT path FROM project_folders WHERE project_id = ?";

pub async fn lists_projects(eval: &Eval, tag: &str) -> Outcome {
    let first = eval.project(&format!("{tag}-orchid")).await;
    let second = eval.project(&format!("{tag}-basalt")).await;
    let names = [&first, &second].map(|project| project["name"].as_str().unwrap_or_default());
    let turn = eval.turn("What projects do I have?").await;
    let reply = turn.reply();
    let passed = names.iter().all(|name| reply.contains(name));
    turn.outcome(passed, format!("wanted {names:?}"))
}
