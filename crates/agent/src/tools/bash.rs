use std::{path::PathBuf, sync::Arc, time::Duration};

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;

use rushdino_common::{AppError, Result};

use crate::{
    caller::Caller,
    shell_runner::NESTED_SANDBOX_HINT,
    system_broker::{
        SharedShellExecutor, SharedUserInputBroker, ShellExecRequest, ShellExecResult,
    },
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
pub struct ShellExecArgs {
    /// Command to execute. Omit when inspecting or stopping a process.
    #[serde(default)]
    #[serde(alias = "cmd")]
    pub command: String,
    /// Optional working directory for the command, relative to the workspace
    pub cwd: Option<String>,
    /// Optional deadline for long builds or tests, up to one hour. Omit to use the default tool timeout.
    #[serde(
        default,
        alias = "timeoutSeconds",
        deserialize_with = "super::deserialize_present_u64"
    )]
    #[schemars(range(min = 1, max = 3600))]
    pub timeout_seconds: Option<u64>,
    /// Defaults to server. Omit cwd, process, async_after_ms and widen for client requests.
    #[serde(default)]
    pub target: super::computer::ComputerTarget,
    /// Supervised server process operation. For start, the top-level command and cwd are used.
    pub process: Option<super::background_process::ProcessOptions>,
    /// Start once under supervision and wait this many milliseconds before returning its handle.
    #[schemars(range(min = 1, max = 3600000))]
    pub async_after_ms: Option<u64>,
    /// After a blocked server command, request only the access the task needs. Grants persist for this bot.
    pub widen: Option<WidenArgs>,
}

#[derive(Deserialize, JsonSchema)]
pub struct WidenArgs {
    /// Absolute folders (or files) outside the sandbox the command must write.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Hosts the command must reach (`api.example.com`, or `*.example.com` for subdomains).
    #[serde(default)]
    pub hosts: Vec<String>,
    /// Why the operator's task needs them.
    pub reason: String,
}

pub struct ShellExecTool {
    timeout_secs: u64,
    broker: SharedShellExecutor,
    operator: Option<SharedUserInputBroker>,
    home: PathBuf,
    process_launcher: Option<Arc<crate::engine::background_processes::ProcessLauncher>>,
}

impl ShellExecTool {
    /// `home` is the runtime home; an agent with no workspace of its own starts in its `work`
    /// folder.
    pub fn new(timeout_secs: u64, broker: SharedShellExecutor, home: PathBuf) -> Self {
        Self {
            timeout_secs,
            broker,
            operator: None,
            home,
            process_launcher: None,
        }
    }

    /// Where the operator is asked before a command runs once without the OS guard.
    pub fn with_operator(mut self, operator: SharedUserInputBroker) -> Self {
        self.operator = Some(operator);
        self
    }

    pub(crate) fn with_process_launcher(
        mut self,
        launcher: Arc<crate::engine::background_processes::ProcessLauncher>,
    ) -> Self {
        self.process_launcher = Some(launcher);
        self
    }

    async fn run(&self, request: ShellExecRequest) -> Result<ShellExecResult> {
        match self.broker.execute_shell(request).await {
            Ok(result) => Ok(result),
            Err(err) if err.to_string().contains("timed out") => Err(AppError::Agent(format!(
                "{err}. Long-running commands can use bash `process: {{ action: \"start\" }}`."
            ))),
            Err(err) => Err(err),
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

    fn prompt_guide(&self) -> Option<&str> {
        Some("In a git repository, the first tool result there shows its status and its own instructions for coding agents; follow those instructions. Leave changes you did not make as they are: never run `git reset --hard`, `git clean`, `git checkout -- <path>` or `git stash` over them, never force-push a shared or default branch or rewrite pushed history, and commit or push only when the request calls for it.")
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("bash", ToolCategory::Runtime)
    }

    fn description(&self) -> &str {
        "Work on server files directly. Never run coding CLIs on the server, even through scripts. \
         Inspect files before editing and verify changes. Use git_remote for network Git operations and github for gh. For long jobs use async_after_ms or process: {action: 'start'}, then list, status, logs, wait or stop. \
         In direct desktop chat only, use target=client for command=capabilities, then codex exec <plain text task> if available. \
         Each request needs approval. Codex can only read the pinned Space's verified local folder. Never retry on another host."
    }

    fn returns_outside_content(&self, args: &serde_json::Value) -> bool {
        super::computer::is_client(args)
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        let control = args.process.as_ref().is_some_and(|p| {
            !matches!(
                p.action,
                super::background_process::BackgroundProcessAction::Start
            )
        });
        if !control && args.command.trim().is_empty() {
            return Err(AppError::Validation("command is required".into()));
        }
        if args.widen.is_some()
            && (args.process.is_some()
                || args.async_after_ms.is_some()
                || matches!(args.target, super::computer::ComputerTarget::Client))
        {
            return Err(AppError::Validation(
                "widen requires a foreground server command".into(),
            ));
        }
        if control && (!args.command.is_empty() || args.cwd.is_some()) {
            return Err(AppError::Validation(
                "command and cwd apply only to process start".into(),
            ));
        }
        let timeout_secs = match args.timeout_seconds {
            None => self.timeout_secs,
            Some(seconds) if (1..=3600).contains(&seconds) => seconds,
            Some(_) => {
                return Err(AppError::Validation(
                    "timeout_seconds must be an integer from 1 to 3600".into(),
                ));
            }
        };
        if matches!(args.target, super::computer::ComputerTarget::Client) {
            if args.process.is_some() || args.async_after_ms.is_some() {
                return Err(AppError::Validation(
                    "process options are only available on the server".into(),
                ));
            }
            return super::computer::client_command(
                self.operator.as_ref(),
                ctx,
                &args.command,
                args.cwd.as_deref(),
                timeout_secs,
            )
            .await;
        }
        // Explicit process starts share the guard in BackgroundProcessTool.
        if args.process.is_none() {
            crate::shell_runner::check_server_coding_cli(&args.command)?;
        }
        if args.process.is_some() || args.async_after_ms.is_some() {
            if !ctx.background_process_allowed {
                return Err(AppError::Validation(
                    "background processes are not available in this context".into(),
                ));
            }
            let launcher = self.process_launcher.as_ref().ok_or_else(|| {
                AppError::Validation("background processes are unavailable".into())
            })?;
            if let Some(ms) = args.async_after_ms {
                if !(1..=3_600_000).contains(&ms) || args.process.is_some() {
                    return Err(AppError::Validation(
                        "async_after_ms must be 1 to 3600000 and cannot be combined with process"
                            .into(),
                    ));
                }
                let caller = Caller::from_context(ctx);
                let view = launcher
                    .start(
                        caller.as_ref(),
                        crate::engine::background_processes::StartProcess {
                            operation_id: None,
                            command: args.command,
                            cwd: args.cwd,
                            name: None,
                            max_lifetime_secs: args.timeout_seconds,
                            idle_timeout_secs: None,
                        },
                    )
                    .await?;
                let wait = launcher.processes.wait(
                    caller.as_ref(),
                    &view.id,
                    crate::background_processes::WaitQuery {
                        for_output: None,
                        since: None,
                        timeout_secs: Some(crate::background_processes::MAX_WAIT.as_secs()),
                    },
                );
                let value = match tokio::time::timeout(Duration::from_millis(ms), wait).await {
                    Ok(result) => serde_json::json!(result?),
                    Err(_) => serde_json::json!(
                        launcher
                            .processes
                            .get_observed(caller.as_ref(), &view.id)
                            .await?
                    ),
                };
                return Ok(super::background_process::format_result(value));
            }
            if args.timeout_seconds.is_some() {
                return Err(AppError::Validation(
                    "Use process.max_lifetime_secs for start or process.timeout_secs for wait"
                        .into(),
                ));
            }
            let process = super::background_process::BackgroundProcessArgs {
                command: Some(args.command),
                cwd: args.cwd,
                process: args
                    .process
                    .expect("process or async_after_ms was provided"),
            };
            return super::background_process::BackgroundProcessTool::new(launcher.clone())
                .run(ctx, process)
                .await
                .map(super::background_process::format_result);
        }
        if let Some(hint) = crate::background_processes::backgrounding_hint(&args.command) {
            return Err(AppError::Validation(hint));
        }
        let cwd = args.cwd.map(PathBuf::from);
        let caller = Caller::from_context(ctx);
        let workspace = ctx
            .workspace_override
            .clone()
            .unwrap_or_else(|| rushdino_common::init::work_dir(&self.home));

        guard_sensitive_file(&args.command)?;
        let widened = match args.widen {
            Some(widen) => match self.widen(ctx, &args.command, widen).await {
                Ok(note) => note,
                Err(refused) => return refused.into_result(ctx).await,
            },
            None => String::new(),
        };
        let request = ShellExecRequest {
            command: args.command.clone(),
            workspace,
            runtime_home: self.home.clone(),
            workspace_fenced: ctx.workspace_fenced,
            host_cwd: cwd,
            timeout_secs,
            session_id: ctx.session_id.clone(),
            conversation_id: ctx.conversation_id.clone(),
            run_id: ctx.run_id.clone(),
            caller,
            os_guard: true,
        };
        let mut result = self.run(request.clone()).await?;
        let mut hint = if result.exit_status == "timed out" {
            "\nhint: Command timed out. Start long-running commands with bash `process: { action: \"start\" }`.".to_owned()
        } else {
            String::new()
        };
        // A command whose own sandbox cannot start inside the guard runs again without it, once,
        // only when the operator says so on a card the server holds: the bot cannot answer it.
        if crate::shell_guard_lift::hit_nested_sandbox(&result) {
            match crate::shell_guard_lift::ask_operator(self.operator.as_ref(), ctx, &args.command)
                .await
            {
                Ok(()) => {
                    result = self
                        .run(ShellExecRequest {
                            os_guard: false,
                            ..request
                        })
                        .await?;
                    hint = "\nnote: the operator allowed this one command to run without RushDino's shell guard; the next command runs under it again.".to_owned();
                }
                Err(why) => {
                    hint =
                        format!("\n{NESTED_SANDBOX_HINT}\nIt was not run without the guard: {why}.")
                }
            }
        }
        let timeout_hint = hint;
        Ok(format!(
            "{widened}status: {}\ncwd: {}\nstdout:\n{}\nstderr:\n{}{}{}",
            result.exit_status,
            result.cwd.display(),
            clip_output(&result.stdout, OUTPUT_MAX_CHARS),
            clip_output(&result.stderr, OUTPUT_MAX_CHARS),
            timeout_hint,
            blocked_note(&result.blocked, ctx.workspace_fenced),
        ))
    }
}

/// What the result says when the sandbox refused the command something.
fn blocked_note(blocked: &crate::sandbox::Blocked, pinned: bool) -> String {
    if blocked.is_empty() {
        return String::new();
    }
    let mut note = String::from("\nblocked: the sandbox refused this command");
    if !blocked.paths.is_empty() {
        let paths: Vec<String> = blocked
            .paths
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        note.push_str(&format!("\n  write: {}", paths.join(", ")));
    }
    if !blocked.hosts.is_empty() {
        note.push_str(&format!("\n  reach: {}", blocked.hosts.join(", ")));
    }
    if pinned && !blocked.paths.is_empty() {
        note.push_str("\nKeep writes inside the pinned Space or temporary folders.");
    }
    if !pinned || !blocked.hosts.is_empty() {
        let scope = if pinned { "hosts" } else { "paths or hosts" };
        note.push_str(&format!("\nIf required for the task, retry with `widen` for the needed {scope} and explain why."));
    }
    note
}

fn guard_sensitive_file(command: &str) -> Result<()> {
    if crate::shell_runner::references_sensitive_file(command) {
        return Err(AppError::forbidden(
            "credential_file_forbidden",
            "bash commands may not reference credential files. \
             Enter keys in Settings → API Keys instead.",
        ));
    }
    Ok(())
}

/// Characters of each output stream the model receives.
const OUTPUT_MAX_CHARS: usize = 20_000;

/// Keeps the head and tail of long output and, from the cut middle, the lines that explain
/// a failure (ADR 0058).
fn clip_output(text: &str, max: usize) -> String {
    crate::command_output::clip(text, max)
}

#[path = "bash_widen.rs"]
mod widen;

#[cfg(test)]
#[path = "bash_tests.rs"]
mod tests;
