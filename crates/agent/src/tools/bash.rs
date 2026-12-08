use std::path::PathBuf;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;

use rushdino_common::{AppError, Result};

use crate::{
    caller::Caller,
    system_broker::{SharedShellExecutor, ShellExecRequest},
    tool_contract::{ToolAvailability, ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ShellExecArgs {
    /// The bash command to execute
    #[serde(alias = "cmd")]
    pub command: String,
    /// Optional working directory for the command, relative to the workspace
    pub cwd: Option<String>,
    /// Optional deadline for long builds or tests, up to one hour. Omit to use the default tool timeout.
    #[serde(default, deserialize_with = "super::deserialize_present_u64")]
    #[schemars(range(min = 1, max = 3600))]
    pub timeout_seconds: Option<u64>,
}

pub struct ShellExecTool {
    timeout_secs: u64,
    broker: SharedShellExecutor,
    home: PathBuf,
}

impl ShellExecTool {
    /// `home` is the runtime home, the workspace of an agent that has none of its own.
    pub fn new(timeout_secs: u64, broker: SharedShellExecutor, home: PathBuf) -> Self {
        Self {
            timeout_secs,
            broker,
            home,
        }
    }
}

#[async_trait]
impl TypedTool for ShellExecTool {
    type Args = ShellExecArgs;
    type Output = String;

    fn name(&self) -> &str {
        "bash"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("bash", ToolCategory::Runtime, ToolAvailability::BaseBot)
    }

    fn description(&self) -> &str {
        "Execute a bash command and return its output (exit status, stdout, stderr). \
         Use for shell operations, running tests, git commands, build tools, and system tasks. \
         The command starts in the workspace and runs under runtime guardrails. It runs to \
         completion and its process group is killed when it ends: start servers and watchers \
         with the `background_process` tool (`action: \"start\"`), never with `&` or `nohup`."
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if let Some(hint) = crate::background_processes::backgrounding_hint(&args.command) {
            return Err(AppError::Validation(hint));
        }

        let timeout_secs = match args.timeout_seconds {
            None => self.timeout_secs,
            Some(seconds) if (1..=3600).contains(&seconds) => seconds,
            Some(_) => {
                return Err(AppError::Validation(
                    "timeoutSeconds must be an integer from 1 to 3600".into(),
                ));
            }
        };
        let cwd = args.cwd.map(PathBuf::from);
        let caller = Caller::from_context(ctx);
        let workspace = ctx
            .workspace_override
            .clone()
            .unwrap_or_else(|| self.home.clone());

        guard_sensitive_file(&args.command)?;
        let request = ShellExecRequest {
            command: args.command,
            workspace,
            runtime_home: self.home.clone(),
            workspace_fenced: ctx.workspace_fenced,
            host_cwd: cwd,
            timeout_secs,
            session_id: ctx.session_id.clone(),
            conversation_id: ctx.conversation_id.clone(),
            run_id: ctx.run_id.clone(),
            caller,
        };
        let result = match self.broker.execute_shell(request).await {
            Ok(result) => result,
            Err(err) if err.to_string().contains("timed out") => {
                return Err(AppError::Agent(format!(
                    "{err}. Long-running commands belong in `background_process` (`action: \"start\"`, `name`, `command`)."
                )));
            }
            Err(err) => return Err(err),
        };
        let timeout_hint = if result.exit_status == "timed out" {
            "\nhint: Command timed out. Start long-running commands with `background_process` (`action: \"start\"`, `name`, `command`).".to_owned()
        } else if [&result.stdout, &result.stderr]
            .iter()
            .any(|text| text.contains(crate::shell_runner::NESTED_SANDBOX))
        {
            format!("\n{}", crate::shell_runner::NESTED_SANDBOX_HINT)
        } else {
            String::new()
        };
        Ok(format!(
            "status: {}\ncwd: {}\nstdout:\n{}\nstderr:\n{}{}",
            result.exit_status,
            result.cwd.display(),
            clip_output(&result.stdout, OUTPUT_MAX_CHARS),
            clip_output(&result.stderr, OUTPUT_MAX_CHARS),
            timeout_hint,
        ))
    }
}

fn guard_sensitive_file(command: &str) -> Result<()> {
    if references_sensitive_file(command) {
        return Err(AppError::Validation(
            "Access denied: bash commands may not reference credential files. \
             Enter keys in Settings → API Keys instead."
                .to_owned(),
        ));
    }
    Ok(())
}

/// Returns `true` if the command appears to reference a credential file.
/// This is best-effort — it blocks naive attempts but is not exhaustive.
pub fn references_sensitive_file(command: &str) -> bool {
    let cmd = command.to_lowercase();
    cmd.contains("credentials.toml") || names_an_env_file(&cmd)
}

/// `.env`, `.env.local`, `.envrc` or `prod.env`, but not `os.environ`: the
/// match must start a name or end one.
fn names_an_env_file(cmd: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    cmd.match_indices(".env").any(|(at, needle)| {
        let starts_name = !cmd[..at].chars().next_back().is_some_and(word);
        let ends_name = !cmd[at + needle.len()..].chars().next().is_some_and(word);
        starts_name || ends_name
    })
}

/// Characters of each output stream the model receives.
const OUTPUT_MAX_CHARS: usize = 20_000;

/// Keeps the head and tail of long output and, from the cut middle, the lines that explain
/// a failure (ADR 0058).
fn clip_output(text: &str, max: usize) -> String {
    crate::command_output::clip(text, max)
}

#[cfg(test)]
#[path = "bash_tests.rs"]
mod tests;
