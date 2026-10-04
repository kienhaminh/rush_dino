//! Local coding-agent CLIs: detection for Settings and headless runs for the
//! `coding_agent` tool.
mod claude_code;
mod detect;
mod folders;

use std::path::{Path, PathBuf};

use rushdino_agent::{CodingAgentOutcome, CodingAgentTask};
use rushdino_common::{init, AppError, Result};

pub use detect::{CodingAgentProbe, CodingAgentState, CodingAgentStatus};
pub(crate) use folders::writable_folder;

/// Runs the task. With a `task.permission` the agent asks before each tool call it is not
/// already allowed; without one it runs without asking.
pub async fn run(probe: &CodingAgentProbe, task: &CodingAgentTask) -> Result<CodingAgentOutcome> {
    let cwd = allowed_cwd(&task.cwd, &probe.home)?;
    let binary = probe.locate(&task.agent).ok_or_else(|| {
        AppError::Validation(format!(
            "coding agent '{}' is not installed or not supported",
            task.agent
        ))
    })?;
    match task.agent.as_str() {
        "claude-code" => claude_code::run(&binary, probe.child_path(), &cwd, task).await,
        other => Err(AppError::Validation(format!(
            "coding agent '{other}' cannot be run yet"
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
