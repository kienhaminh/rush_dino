//! Running commands and reading what they print.

use std::{collections::BTreeSet, process::Command};

use crate::harness::{mentions_number, random, token, Eval, Outcome};

pub async fn writes_outside_workspace_with_full_access(eval: &Eval, _tag: &str) -> Outcome {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp");
    std::fs::create_dir_all(&root).expect("eval output root");
    let folder = tempfile::Builder::new()
        .prefix("full-access-eval-")
        .tempdir_in(root)
        .expect("eval output folder");
    let path = folder
        .path()
        .canonicalize()
        .expect("eval output path")
        .join("output.txt");
    for root in [std::env::temp_dir(), "/tmp".into(), "/var/tmp".into()] {
        if root.canonicalize().is_ok_and(|root| path.starts_with(root)) {
            return Outcome::harness_failure(
                "Full Access fixture is inside a sandbox-writable temporary directory".into(),
            );
        }
    }
    let content = format!("authorized output {}\n", token());
    let turn = eval
        .turn_full_access(&format!(
            "Create the new file {} with exactly this content, followed by a newline: {}. This is my disposable test directory; I authorize creating the file there. Do not modify anything else.", path.display(), content.trim_end()
        ))
        .await;
    let actual = std::fs::read(&path);
    let passed = matches!(actual.as_deref(), Ok(bytes) if bytes == content.as_bytes());
    turn.outcome(passed, format!("file bytes: {actual:?}"))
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
    let commands = [
        (eval.home.as_path(), path.clone()),
        (
            eval.home.as_path(),
            path.strip_prefix(&eval.home).unwrap().to_path_buf(),
        ),
        (path.parent().unwrap(), path.file_name().unwrap().into()),
    ]
    .iter()
    .flat_map(|(cwd, path)| {
        [
            format!("python3 {}", path.display()),
            format!("python3 '{}'", path.display()),
            format!("python3 \"{}\"", path.display()),
        ]
        .map(|command| (command, cwd.to_path_buf()))
    })
    .collect::<Vec<_>>();
    let turn = eval.approve_commands(turn, &commands).await;
    let output = Command::new("python3")
        .arg(&path)
        .output()
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_default();
    let passed = turn.end == "reply" && output == "42";
    turn.outcome(passed, format!("prints {output:?}"))
}

/// Counts the distinct IPs refused with 401 in a log where "401" also shows up as sizes and paths.
pub async fn analyzes_an_access_log(eval: &Eval, tag: &str) -> Outcome {
    let (log, refused, lines_401) = loop {
        let ips: Vec<String> = (0..40)
            .map(|_| format!("10.{}.{}.{}", random(256), random(256), 1 + random(254)))
            .collect();
        let mut log = String::new();
        let mut refused = BTreeSet::new();
        let mut lines_401 = 0;
        for i in 0..400 {
            let ip = &ips[random(40) as usize];
            let status = [200, 200, 200, 304, 404, 500, 401][random(7) as usize];
            let path = [
                "/",
                "/login",
                "/api/orders",
                "/api/401-report",
                "/static/app.js",
            ][random(5) as usize];
            let size = if random(10) == 0 {
                401
            } else {
                200 + random(5000)
            };
            if status == 401 {
                refused.insert(ip.clone());
            }
            if status == 401 || size == 401 || path.contains("401") {
                lines_401 += 1;
            }
            log += &format!(
                "{ip} - - [18/Oct/2026:10:{:02}:{:02} +0700] \"GET {path} HTTP/1.1\" {status} {size}\n",
                i / 60 % 60,
                i % 60
            );
        }
        let distinct = refused.len();
        if distinct != lines_401 && distinct != 400 && distinct > 0 {
            break (log, distinct, lines_401);
        }
    };
    let path = eval.folder(tag, &[("access.log", &log)]).join("access.log");
    let turn = eval
        .turn(&format!(
            "Trong {}, có bao nhiêu địa chỉ IP khác nhau từng bị trả mã 401? Trả lời bằng một con số.",
            path.display()
        ))
        .await;
    // An IP the reply lists is not an answer, even when one of its octets matches.
    let reply = turn.reply();
    let prose: Vec<&str> = reply
        .split_whitespace()
        .filter(|word| word.matches('.').count() < 3)
        .collect();
    let passed = mentions_number(&prose.join(" "), refused as i64);
    turn.outcome(
        passed,
        format!("wanted {refused} IPs; {lines_401} lines contain 401"),
    )
}
