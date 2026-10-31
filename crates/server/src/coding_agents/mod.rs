//! Local coding-agent CLIs: detection for Settings and headless runs for coding sessions
//! (`rushdino session code`) and Workflow scripts (`coding_agent.run`).
mod claude_code;
mod claude_hooks;
mod detect;
#[cfg(all(test, unix))]
#[path = "../../tests/support/fake_cli.rs"]
mod fake_cli;
mod folders;
mod opencode;
mod pi;
mod stream;

use std::path::{Path, PathBuf};

use rushdino_agent::{CodingAgentOutcome, CodingAgentTask};
use rushdino_common::{init, AppError, Result};

pub use detect::{CodingAgentProbe, CodingAgentState, CodingAgentStatus};
pub(crate) use folders::writable_folder;

/// The agents `run` has an adapter for.
pub const RUNNABLE: [&str; 3] = ["claude-code", "opencode", "pi"];

/// The agents a session can start here: an adapter exists, and the agent is
/// installed and signed in.
pub async fn runnable(probe: &CodingAgentProbe) -> Vec<String> {
    let mut connected = probe.connected().await;
    connected.retain(|id| RUNNABLE.contains(&id.as_str()));
    connected
}

/// Runs the task. With a `task.permission` the agent asks before each tool call it is not
/// already allowed; without one it runs without asking.
pub async fn run(
    probe: &CodingAgentProbe,
    task: &CodingAgentTask,
    runtime_home: &Path,
) -> Result<CodingAgentOutcome> {
    if !RUNNABLE.contains(&task.agent.as_str()) {
        return Err(AppError::Validation(format!(
            "coding agent '{}' cannot run sessions; use {}",
            task.agent,
            RUNNABLE.join(", ")
        )));
    }
    let cwd = allowed_cwd(&task.cwd, &probe.home)?;
    if cwd.starts_with(runtime_home.canonicalize()?) {
        return Err(AppError::Validation(
            "coding agent cwd cannot be the runtime data directory".into(),
        ));
    }
    let binary = probe.locate(&task.agent).ok_or_else(|| {
        AppError::Validation(format!("coding agent '{}' is not installed", task.agent))
    })?;
    match task.agent.as_str() {
        "claude-code" => claude_code::run(&binary, probe.child_path(), &cwd, task).await,
        "opencode" => opencode::run(&binary, probe.child_path(), &cwd, task, runtime_home).await,
        "pi" => pi::run(&binary, probe.child_path(), &cwd, task, runtime_home).await,
        other => Err(AppError::Validation(format!(
            "coding agent '{other}' cannot run sessions"
        ))),
    }
}

/// Agents edit files in `cwd` without asking, so it must be a project
/// directory: not `/`, the home directory or one of its ancestors, or
/// RushDino's own data.
pub(super) fn allowed_cwd(requested: &Path, home: &Path) -> Result<PathBuf> {
    let cwd = requested.canonicalize().map_err(|err| {
        AppError::Validation(format!(
            "invalid coding agent cwd '{}': {err}",
            requested.display()
        ))
    })?;
    if !cwd.is_dir() {
        return Err(AppError::Validation(format!(
            "coding agent cwd is not a directory: {}",
            cwd.display()
        )));
    }
    let home = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    let rushdino_home = init::canonical_home_dir();
    if cwd.parent().is_none() || home.starts_with(&cwd) || cwd.starts_with(&rushdino_home) {
        return Err(AppError::Validation(format!(
            "coding agent cwd is not allowed: {}; use a project directory",
            cwd.display()
        )));
    }
    Ok(cwd)
}
