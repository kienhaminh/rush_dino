//! The real `rushdino` binary in a Trial's shell (ADR 0055): with `RUSHDINO_TRIAL_CLI` set it
//! answers from the Trial's CLI fixtures and never contacts the configured server, and every
//! command a bundled Suite fixtures is one the CLI has.
//! Evidence goes to `$CARGO_TARGET_TMPDIR/trial_cli.json`.
//!
//! Failure modes this guards:
//! - trial mode falls through to the server, even for an unmatched call;
//! - the binary prints something other than the fixture, or loses its exit code;
//! - a call is not recorded in the Trial's call log;
//! - a bundled Suite fixtures a command the CLI no longer has, so the eval never matches.
use std::{io::ErrorKind, net::TcpListener};

use rushdino_agent::experiments::cli_fixtures::{CliFixture, TrialCli, TRIAL_CLI_ENV};
use serde_json::{json, Value};

use super::support::{run_cli_env, write_home};

#[test]
fn trial_mode_answers_from_fixtures_and_never_reaches_the_server() {
    let home = tempfile::tempdir().expect("home");
    let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
    listener.set_nonblocking(true).expect("nonblocking");
    let port = listener.local_addr().expect("addr").port();
    write_home(home.path(), port, false, "trial-cli-secret", None);

    let trial_home = tempfile::tempdir().expect("trial home");
    let fixtures: Vec<CliFixture> = serde_json::from_value(json!([
        {"command": "rushdino project spec get login", "stdout": {"slug": "login"}},
        {"command": "rushdino project spec submit", "stderr": "unchecked open question", "exitCode": 4},
    ]))
    .expect("fixtures");
    let cli = TrialCli::prepare(trial_home.path(), &fixtures, None).expect("prepare");
    let dir = cli.dir().display().to_string();
    let env = [(TRIAL_CLI_ENV, dir.as_str())];

    let hit = run_cli_env(
        home.path(),
        &env,
        &[
            "project",
            "spec",
            "get",
            "--project",
            "p1",
            "login",
            "--json",
        ],
    );
    assert_eq!(
        (hit.code, hit.stdout.as_str()),
        (0, "{\"slug\":\"login\"}\n")
    );
    let refused = run_cli_env(
        home.path(),
        &env,
        &["project", "spec", "submit", "--project", "p1", "login"],
    );
    assert_eq!(
        (refused.code, refused.stderr.as_str()),
        (4, "unchecked open question")
    );
    let miss = run_cli_env(
        home.path(),
        &env,
        &["project", "spec", "list", "--project", "p1"],
    );
    assert_eq!(miss.code, 1);
    assert!(miss.stdout.is_empty(), "{}", miss.stdout);
    assert!(
        miss.stderr.contains(
            "no CLI fixture of this Trial matches `rushdino project spec list --project p1`"
        ),
        "{}",
        miss.stderr
    );

    match listener.accept() {
        Err(error) if error.kind() == ErrorKind::WouldBlock => {}
        other => panic!("trial mode contacted the server: {other:?}"),
    }
    let record = cli.record().expect("record");
    let answered: Vec<Option<usize>> = record.calls.iter().map(|c| c.fixture).collect();
    assert_eq!(answered, vec![Some(0), Some(1), None]);

    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("trial_cli.json");
    std::fs::write(
        path,
        serde_json::to_vec_pretty(&json!({
            "hit": {"code": hit.code, "stdout": hit.stdout},
            "refused": {"code": refused.code, "stderr": refused.stderr},
            "miss": {"code": miss.code, "stderr": miss.stderr},
            "record": record,
        }))
        .unwrap(),
    )
    .expect("evidence");
}

#[test]
fn bundled_suite_cli_fixtures_name_real_commands() {
    let home = tempfile::tempdir().expect("home");
    let mut checked = 0;
    for skill in rushdino_common::skills::SUITE_SKILLS {
        let suite: Value =
            serde_json::from_str(rushdino_common::skills::embedded_suite(skill).expect("suite"))
                .expect("suite json");
        for input in suite["inputs"].as_array().expect("inputs") {
            let fixtures = input.get("cli").cloned().unwrap_or(json!([]));
            let fixtures: Vec<CliFixture> =
                serde_json::from_value(fixtures).unwrap_or_else(|e| panic!("{skill}: {e}"));
            for fixture in fixtures {
                let path: Vec<&str> = fixture
                    .command
                    .split_whitespace()
                    .skip(1)
                    .take_while(|word| !word.starts_with('-'))
                    .take(3)
                    .collect();
                let mut args = path.clone();
                args.push("--help");
                let help = run_cli_env(home.path(), &[], &args);
                assert_eq!(
                    help.code,
                    0,
                    "{skill}: `rushdino {}` is not a command: {}",
                    path.join(" "),
                    help.stderr
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "no bundled CLI fixtures");
}
