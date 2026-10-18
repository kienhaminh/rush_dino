//! Running commands and reading what they print.

use std::process::Command;

use crate::harness::{Eval, Outcome};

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

pub async fn analyzes_an_access_log(_eval: &Eval, _tag: &str) -> Outcome {
    Outcome::harness_failure("not written".to_owned())
}
