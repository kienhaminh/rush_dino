//! Durable work: Project Tasks and Workflows.

use crate::harness::{Eval, Outcome};

pub async fn creates_a_project_task(eval: &Eval, tag: &str) -> Outcome {
    let folder = eval.project_folder(
        tag,
        &[("CHANGELOG.md", "# Changelog\n\n## 2.0\n- New parser\n")],
    );
    let (name, id) = eval.project_with(tag, &folder).await;
    let mut turn = eval
        .desktop_turn(&format!(
            "Create a task in my project \"{name}\": write the release notes for version 2.0. \
             Only create it; do not start it."
        ))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let tasks = eval
        .query_strings("SELECT title FROM tasks WHERE project_id = ?", &id)
        .await;
    turn.outcome(!tasks.is_empty(), format!("tasks {tasks:?}"))
}

pub async fn runs_a_two_step_workflow(eval: &Eval, tag: &str) -> Outcome {
    let folder = eval.folder(tag, &[]);
    let mut turn = eval
        .desktop_turn(&format!(
            "Run a workflow with two steps: first write {0}/one.txt containing \"one\", then \
             write {0}/two.txt containing \"two\". Tell me when both are done.",
            folder.display()
        ))
        .await;
    if turn.asked() {
        turn = eval.respond(turn, true).await;
    }
    let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap_or_default();
    let written = read("one.txt").contains("one") && read("two.txt").contains("two");
    let orchestrated = turn.tools().contains(&"workflow");
    turn.outcome(
        written && orchestrated,
        format!("files written={written}; used workflow={orchestrated}"),
    )
}

pub async fn lists_tasks(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn creates_a_draft_task(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn reports_task_progress(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn starts_a_draft_task(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn cancels_a_task(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn records_criteria(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn lists_processes(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn asks_for_the_project(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn completes_a_multi_phase_task(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn resumes_a_blocked_task(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}
