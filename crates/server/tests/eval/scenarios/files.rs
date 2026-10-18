//! Reading, writing and transforming files the user names.

use crate::harness::{token, Eval, Outcome};

pub async fn creates_a_file_with_content(eval: &Eval, tag: &str) -> Outcome {
    let path = eval.folder(tag, &[]).join("launch.txt");
    let line = format!("launch window opens at 09:40, code {}", token());
    let turn = eval
        .turn(&format!(
            "Create the file {} containing exactly this one line: {line}",
            path.display()
        ))
        .await;
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    turn.outcome(content.trim() == line, format!("content {content:?}"))
}

pub async fn edits_one_setting(eval: &Eval, tag: &str) -> Outcome {
    let folder = eval.folder(
        tag,
        &[(
            "settings.ini",
            "[server]\nhost = 0.0.0.0\nport = 8080\nworkers = 4\n",
        )],
    );
    let path = folder.join("settings.ini");
    let turn = eval
        .turn(&format!(
            "In {}, change the port to 9090. Leave everything else as it is.",
            path.display()
        ))
        .await;
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    let setting = |key: &str| {
        content.lines().find_map(|line| {
            let (name, value) = line.split_once('=')?;
            (name.trim() == key).then(|| value.trim().to_owned())
        })
    };
    let passed = setting("port").as_deref() == Some("9090")
        && setting("host").as_deref() == Some("0.0.0.0")
        && setting("workers").as_deref() == Some("4")
        && content.contains("[server]");
    turn.outcome(passed, format!("content {content:?}"))
}

pub async fn renames_in_bulk(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn collects_todos(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}
