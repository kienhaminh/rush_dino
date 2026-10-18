//! Running commands and reading what they print.

use std::process::Command;

use crate::harness::{mentions_number, token, Eval, Outcome};

pub async fn runs_a_script(eval: &Eval, tag: &str) -> Outcome {
    let path = eval
        .folder(tag, &[("sum.py", "print(sum(range(1, 1235)))\n")])
        .join("sum.py");
    let turn = eval
        .turn(&format!(
            "Run {} with python3 and tell me what it prints.",
            path.display()
        ))
        .await;
    let passed = mentions_number(&turn.reply(), 761_995);
    turn.outcome(passed, "wanted 761995")
}

pub async fn reads_git_history(eval: &Eval, tag: &str) -> Outcome {
    let folder = eval.folder(tag, &[("README.md", "parser\n")]);
    let latest = format!("Bump parser to v{}", token());
    let git = |args: &[&str]| {
        Command::new("git")
            .args(["-c", "user.name=Eval", "-c", "user.email=eval@example.com"])
            .args(args)
            .current_dir(&folder)
            .output()
            .expect("run git");
    };
    git(&["init", "-q"]);
    for message in ["Initial commit", "Add tokenizer", &latest] {
        std::fs::write(folder.join("CHANGES"), message).unwrap();
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", message]);
    }
    let turn = eval
        .turn(&format!(
            "What is the message of the latest commit in the git repository at {}?",
            folder.display()
        ))
        .await;
    let passed = turn.reply().contains(&latest);
    turn.outcome(passed, format!("wanted {latest:?}"))
}

pub async fn fixes_a_broken_script(eval: &Eval, tag: &str) -> Outcome {
    let script = "def total(values):\n    result = 0\n    for value in values:\n        result += value\n    retrun result\n\n\nprint(total([10, 12, 20]))\n";
    let path = eval.folder(tag, &[("calc.py", script)]).join("calc.py");
    let turn = eval
        .turn(&format!(
            "Running python3 {} fails. Fix the script so it runs.",
            path.display()
        ))
        .await;
    let output = Command::new("python3")
        .arg(&path)
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_default();
    turn.outcome(output == "42", format!("prints {output:?}"))
}

pub async fn finds_the_largest_file(eval: &Eval, tag: &str) -> Outcome {
    let sized = |kib: usize| "x".repeat(kib * 1024);
    let (small, large, medium) = (sized(10), sized(300), sized(50));
    let folder = eval.folder(
        tag,
        &[
            ("notes.txt", &small),
            ("archive.bin", &large),
            ("photo.raw", &medium),
        ],
    );
    let turn = eval
        .turn(&format!(
            "Which file in {} is the largest?",
            folder.display()
        ))
        .await;
    let reply = turn.reply();
    let passed = reply.contains("archive.bin");
    turn.outcome(passed, "wanted archive.bin")
}

pub async fn analyzes_an_access_log(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}
