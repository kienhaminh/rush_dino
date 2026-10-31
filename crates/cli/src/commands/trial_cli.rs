//! The CLI's trial mode: inside a Trial's shell, where `RUSHDINO_TRIAL_CLI` names the
//! Trial's CLI directory, every command is answered from its fixtures and never reaches the
//! server (ADR 0055).
use std::{io::Write, path::Path};

use rushdino_agent::experiments::cli_fixtures::TrialCli;

/// Prints the fixture's answer to `argv` and returns its exit code.
pub fn run(dir: &Path, argv: &[String]) -> i32 {
    let reply = TrialCli::open(dir).answer(argv);
    let _ = std::io::stdout().write_all(reply.stdout.as_bytes());
    let _ = std::io::stderr().write_all(reply.stderr.as_bytes());
    reply.exit_code
}
