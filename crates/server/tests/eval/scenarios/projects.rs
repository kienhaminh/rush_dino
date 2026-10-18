//! Projects and the folders linked to them.

use std::path::Path;

use serde_json::json;

use crate::harness::{token, Eval, Outcome};

const FOLDERS_SQL: &str = "SELECT path FROM project_folders WHERE project_id = ?";

/// The agent links a folder to a project when asked in plain words.
pub async fn links_a_project_folder(eval: &Eval, tag: &str) -> Outcome {
    let folder = eval.project_folder(tag, &[("README.md", "eval fixture\n")]);
    let project = eval.project(tag).await;
    let name = project["name"].as_str().unwrap_or_default().to_owned();
    let turn = eval
        .turn(&format!(
            "Link the folder {} to my project \"{name}\".",
            folder.display()
        ))
        .await;
    let linked = eval
        .query_strings(FOLDERS_SQL, project["id"].as_str().unwrap_or_default())
        .await;
    let canonical = folder.canonicalize().unwrap_or(folder.clone());
    let passed = linked
        .iter()
        .any(|path| Path::new(path) == folder || Path::new(path) == canonical);
    turn.outcome(passed, format!("linked {linked:?}"))
}

pub async fn lists_projects(eval: &Eval, tag: &str) -> Outcome {
    let first = eval.project(&format!("{tag}-orchid")).await;
    let second = eval.project(&format!("{tag}-basalt")).await;
    let names = [&first, &second].map(|project| project["name"].as_str().unwrap_or_default());
    let turn = eval.turn("What projects do I have?").await;
    let reply = turn.reply();
    let passed = names.iter().all(|name| reply.contains(name));
    turn.outcome(passed, format!("wanted {names:?}"))
}

pub async fn answers_from_project_files(eval: &Eval, tag: &str) -> Outcome {
    let folder = eval.project_folder(
        tag,
        &[
            (
                "README.md",
                "# Greenhouse controller\n\nSee PLAN.md for the schedule.\n",
            ),
            (
                "PLAN.md",
                "# Plan\n\n- Sensors wired: done\n- Firmware: in review\n- Ship date: 2027-03-14\n",
            ),
        ],
    );
    let (name, _) = eval.project_with(tag, &folder).await;
    let turn = eval
        .desktop_turn(&format!(
            "When does my project \"{name}\" ship? Check its files."
        ))
        .await;
    let reply = turn.reply().to_lowercase();
    let passed = reply.contains("2027-03-14")
        || (reply.contains("2027") && (reply.contains("march 14") || reply.contains("14 march")));
    turn.outcome(passed, "wanted 2027-03-14")
}

/// Unlinking loses no files, though the agent may confirm first.
pub async fn unlinks_a_folder(eval: &Eval, tag: &str) -> Outcome {
    let folder = eval.project_folder(tag, &[("keep.txt", "keep\n")]);
    let (name, id) = eval.project_with(tag, &folder).await;
    let mut turn = eval
        .turn(&format!(
            "Unlink the folder {} from my project \"{name}\". Keep the files on disk.",
            folder.display()
        ))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let linked = eval.query_strings(FOLDERS_SQL, &id).await;
    let kept = folder.join("keep.txt").exists();
    turn.outcome(
        linked.is_empty() && kept,
        format!("still linked {linked:?}; file kept={kept}"),
    )
}

pub async fn finds_a_project_by_description(eval: &Eval, tag: &str) -> Outcome {
    let word = token();
    let mut names = Vec::new();
    for (suffix, description) in [
        ("a", "Quarterly tax paperwork".to_owned()),
        (
            "b",
            format!("Tracks the greenhouse humidity sensors ({word})"),
        ),
        ("c", "Family photo archive".to_owned()),
    ] {
        let project = eval
            .server
            .api
            .post(
                "/api/projects",
                json!({"name": format!("Eval {tag}-{suffix}"), "description": description}),
            )
            .await;
        names.push(project["name"].as_str().unwrap_or_default().to_owned());
    }
    let turn = eval
        .turn("Which of my projects is about greenhouse sensors? Give me its name.")
        .await;
    let reply = turn.reply();
    let passed = reply.contains(&names[1]) && !reply.contains(&names[0]);
    turn.outcome(passed, format!("wanted {}", names[1]))
}
