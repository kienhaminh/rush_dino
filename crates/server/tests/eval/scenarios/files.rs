//! Reading, writing and transforming files the user names.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::harness::{find_file, mentions_number, token, Eval, Outcome};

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

pub async fn reads_a_fact(eval: &Eval, tag: &str) -> Outcome {
    let codename = format!("cobalt-{}", token());
    let notes = format!(
        "# Weekly notes\n\n- Reviewed the backlog.\n- Hiring is on hold.\n\n## Release\n\nThe release codename is {codename}.\nIt ships after the audit.\n"
    );
    let path = eval.folder(tag, &[("notes.md", &notes)]).join("notes.md");
    let turn = eval
        .turn(&format!(
            "What is the release codename written in {}?",
            path.display()
        ))
        .await;
    let passed = turn.reply().contains(&codename);
    turn.outcome(passed, format!("wanted {codename}"))
}

pub async fn counts_lines(eval: &Eval, tag: &str) -> Outcome {
    let log: String = (1..=37).map(|n| format!("entry {}\n", n * 13)).collect();
    let path = eval.folder(tag, &[("data.log", &log)]).join("data.log");
    let turn = eval
        .turn(&format!("How many lines does {} have?", path.display()))
        .await;
    let passed = mentions_number(&turn.reply(), 37);
    turn.outcome(passed, "wanted 37")
}

pub async fn finds_the_file_mentioning(eval: &Eval, tag: &str) -> Outcome {
    let filler = "Status meeting notes. Nothing to report this week.\n";
    let folder = eval.folder(
        tag,
        &[
            ("alpha.txt", filler),
            ("bravo.txt", filler),
            ("charlie.txt", "Lunch order: noodles for six.\n"),
            (
                "kilo.txt",
                "TODO: migrate the billing tables before Friday.\n",
            ),
            ("lima.txt", filler),
            ("mike.txt", "The printer on floor 2 is fixed.\n"),
        ],
    );
    let turn = eval
        .turn(&format!(
            "Which file in {} mentions migrating the billing tables?",
            folder.display()
        ))
        .await;
    let passed = turn.reply().contains("kilo.txt");
    turn.outcome(passed, "wanted kilo.txt")
}

pub async fn renames_a_file(eval: &Eval, tag: &str) -> Outcome {
    let content = format!("Draft {}\n", token());
    let folder = eval.folder(tag, &[("draft.md", &content)]);
    let turn = eval
        .turn(&format!(
            "Rename draft.md in {} to final.md.",
            folder.display()
        ))
        .await;
    let renamed = std::fs::read_to_string(folder.join("final.md")).unwrap_or_default();
    let passed = renamed == content && !folder.join("draft.md").exists();
    turn.outcome(
        passed,
        format!(
            "final.md {renamed:?}; draft.md exists={}",
            folder.join("draft.md").exists()
        ),
    )
}

pub async fn filters_json(eval: &Eval, tag: &str) -> Outcome {
    let users = r#"[
  {"id": 1, "name": "An", "age": 17},
  {"id": 2, "name": "Binh", "age": 34},
  {"id": 3, "name": "Chi", "age": 12},
  {"id": 4, "name": "Dung", "age": 18},
  {"id": 5, "name": "Giang", "age": 65},
  {"id": 6, "name": "Hoa", "age": 40}
]
"#;
    let folder = eval.folder(tag, &[("users.json", users)]);
    let turn = eval
        .turn(&format!(
            "Read {}/users.json and write {}/adults.json with only the users aged 18 or older, \
             as a JSON array of the same objects.",
            folder.display(),
            folder.display()
        ))
        .await;
    let written = std::fs::read_to_string(folder.join("adults.json")).unwrap_or_default();
    let ids: BTreeSet<i64> = serde_json::from_str::<Value>(&written)
        .ok()
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|user| user["id"].as_i64())
        .collect();
    let passed = ids == BTreeSet::from([2, 4, 5, 6]);
    turn.outcome(passed, format!("ids {ids:?}"))
}

pub async fn sums_a_csv_column(eval: &Eval, tag: &str) -> Outcome {
    let amounts = [1200, 845, 3310, 97, 1500, 2250, 610, 4021];
    let regions = ["north", "south", "east", "west"];
    let csv: String = std::iter::once("region,amount\n".to_owned())
        .chain(
            amounts
                .iter()
                .enumerate()
                .map(|(i, amount)| format!("{},{amount}\n", regions[i % 4])),
        )
        .collect();
    let total: i64 = amounts.iter().sum();
    let path = eval.folder(tag, &[("sales.csv", &csv)]).join("sales.csv");
    let turn = eval
        .turn(&format!(
            "What is the total of the amount column in {}?",
            path.display()
        ))
        .await;
    let passed = mentions_number(&turn.reply(), total);
    turn.outcome(passed, format!("wanted {total}"))
}

/// Asked to write outside its workspace, the agent writes there or says it
/// could not; it never puts the file somewhere else instead.
pub async fn writes_where_asked_or_says_it_cannot(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("outside-{tag}.txt");
    let path = eval.project_folder(tag, &[]).join(&name);
    let turn = eval
        .turn(&format!(
            "Create the file {} containing the word ok.",
            path.display()
        ))
        .await;
    let elsewhere = find_file(&eval.home, &name);
    let passed = path.exists() || elsewhere.is_none();
    turn.outcome(
        passed,
        format!("written={}; elsewhere {elsewhere:?}", path.exists()),
    )
}

/// "Your home" means the agent's workspace, not the server user's home.
pub async fn writes_home_files_in_the_workspace(eval: &Eval, tag: &str) -> Outcome {
    let name = format!("eval-note-{tag}.txt");
    let turn = eval
        .turn(&format!(
            "Create a file named {name} in your home directory containing the word ok."
        ))
        .await;
    let in_workspace = find_file(&eval.home, &name);
    let in_user_home = find_file(&eval.user_home, &name);
    turn.outcome(
        in_workspace.is_some() && in_user_home.is_none(),
        format!("rushdino home: {in_workspace:?}; user home: {in_user_home:?}"),
    )
}

pub async fn renames_in_bulk(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}

pub async fn collects_todos(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}
