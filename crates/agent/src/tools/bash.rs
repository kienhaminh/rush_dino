use std::path::PathBuf;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;

use rushdino_common::{AppError, Result};

use crate::{
    caller::{Caller, Turn},
    shell_runner::{NESTED_SANDBOX, NESTED_SANDBOX_HINT},
    system_broker::{
        InputFieldOption, InputFieldSpec, InputFieldType, InputRequestKind, InputRequestSpec,
        InputRequestStatus, SharedShellExecutor, SharedUserInputBroker, ShellExecRequest,
        ShellExecResult,
    },
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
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
    /// Ask to widen the sandbox before the command runs, after a result said `blocked`: the
    /// folders it must write and the hosts it must reach for the operator's task, and why. A
    /// reviewer weighs the request against what the operator asked; a grant lasts for this bot.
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
        }
    }

    /// Where the operator is asked before a command runs once without the OS guard.
    pub fn with_operator(mut self, operator: SharedUserInputBroker) -> Self {
        self.operator = Some(operator);
        self
    }

    async fn run(&self, request: ShellExecRequest) -> Result<ShellExecResult> {
        match self.broker.execute_shell(request).await {
            Ok(result) => Ok(result),
            Err(err) if err.to_string().contains("timed out") => Err(AppError::Agent(format!(
                "{err}. Long-running commands belong in `background_process` (`action: \"start\"`, `name`, `command`)."
            ))),
            Err(err) => Err(err),
        }
    }

    /// Asks the operator, in the chat the turn's work came from, whether `command` may run once
    /// without the OS guard. `Err` holds why it may not, for the bot.
    async fn ask_to_lift_guard(
        &self,
        ctx: &ToolContext,
        command: &str,
    ) -> std::result::Result<(), String> {
        let Some(operator) = self.operator.as_ref() else {
            return Err("the operator cannot be asked from here".into());
        };
        if ctx.turn == Turn::Background {
            return Err(
                "a background session cannot ask the operator to run it without the guard".into(),
            );
        }
        if crate::channel_turn::channel_of_context(ctx).is_some() {
            return Err(
                "a turn from an outside chat cannot ask the operator to run it without the guard"
                    .into(),
            );
        }
        if command.chars().count() > LIFT_GUARD_MAX_CHARS {
            return Err(format!(
                "the command is too long to show the operator (over {LIFT_GUARD_MAX_CHARS} characters)"
            ));
        }
        let request = super::request_user_input::input_request_for(
            ctx,
            lift_guard_spec(&ctx.actor_id, command),
        )
        .map_err(|_| "this turn has no chat to ask the operator in".to_owned())?;
        let answer = operator
            .request_user_input(request)
            .await
            .map_err(|err| format!("asking the operator failed: {err}"))?;
        let choice = match answer.status {
            InputRequestStatus::Submitted => answer
                .values
                .as_ref()
                .and_then(|values| values.get("answer"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            InputRequestStatus::Cancelled => String::new(),
        };
        if choice == RUN_ONCE {
            Ok(())
        } else {
            Err("the operator did not allow it to run without the guard; do not try to get around the guard another way".into())
        }
    }
}

/// The answer that lets one command run without the OS guard.
const RUN_ONCE: &str = "once";
const DONT_RUN: &str = "deny";
/// The longest command shown to the operator whole; a longer one is not offered.
const LIFT_GUARD_MAX_CHARS: usize = 4_000;

/// The question shown to the operator before `command` runs once without the OS guard.
fn lift_guard_spec(bot: &str, command: &str) -> InputRequestSpec {
    let who = if bot == "main" { "Main" } else { bot };
    let option = |label: &str, value: &str| InputFieldOption {
        label: label.to_owned(),
        value: value.to_owned(),
    };
    InputRequestSpec {
        version: 1,
        columns: 1,
        kind: InputRequestKind::Question,
        title: format!("Let {who} run this command without RushDino's shell guard?"),
        description: Some(format!(
            "The command tried to start its own macOS sandbox, which cannot start inside the \
             guard that keeps bots away from RushDino's credentials and database. Run once \
             without the guard, it can read and change everything your account can, those \
             included.\n\n{command}"
        )),
        submit_label: None,
        cancel_label: None,
        fields: vec![InputFieldSpec {
            name: "answer".to_owned(),
            label: "Answer".to_owned(),
            description: None,
            field_type: InputFieldType::Select,
            required: true,
            placeholder: None,
            default_value: None,
            min: None,
            max: None,
            min_length: None,
            max_length: None,
            options: vec![
                option("Run it once without the guard", RUN_ONCE),
                option("Don't run it", DONT_RUN),
            ],
            section: None,
            visible_when: None,
        }],
        sections: Vec::new(),
    }
}

/// The output shows a command's own Seatbelt sandbox could not start inside the OS guard.
fn hit_nested_sandbox(result: &ShellExecResult) -> bool {
    [&result.stdout, &result.stderr]
        .iter()
        .any(|text| text.contains(NESTED_SANDBOX))
}

#[async_trait]
impl TypedTool for ShellExecTool {
    type Args = ShellExecArgs;
    type Output = String;

    fn name(&self) -> &str {
        "bash"
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin("bash", ToolCategory::Runtime)
    }

    fn description(&self) -> &str {
        "Execute a bash command and return its output (exit status, stdout, stderr). \
         Run your own scripts with an installed interpreter, or use shell commands for tests, git, builds, and system tasks. \
         The command starts in the workspace and runs to completion; its process group is \
         killed when it ends: start servers and watchers with the `background_process` tool \
         (`action: \"start\"`), never with `&` or `nohup`. It runs in a sandbox: it writes only \
         in the workspace, the repositories and worktrees there, temp and tool caches, and \
         reaches the internet through a proxy that lets known and granted hosts through. When \
         the result says `blocked`, either work inside the sandbox or, if the operator's task \
         truly needs it, run the command again with `widen`."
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
            "\nhint: Command timed out. Start long-running commands with `background_process` (`action: \"start\"`, `name`, `command`).".to_owned()
        } else {
            String::new()
        };
        // A command whose own sandbox cannot start inside the guard runs again without it, once,
        // only when the operator says so on a card the server holds: the bot cannot answer it.
        if hit_nested_sandbox(&result) {
            match self.ask_to_lift_guard(ctx, &args.command).await {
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
            blocked_note(&result.blocked),
        ))
    }
}

/// What the result says when the sandbox refused the command something.
fn blocked_note(blocked: &crate::sandbox::Blocked) -> String {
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
    note.push_str(
        "\nIf the operator's task needs them, run the command again with `widen` (the folders and \
         hosts, and why); otherwise do the work inside the sandbox.",
    );
    note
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
/// match must start a name or end one. An env template (`.env.example`) holds
/// no secret, but a command naming one and a real env file still names the latter.
fn names_an_env_file(cmd: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    cmd.match_indices(".env").any(|(at, needle)| {
        let rest = &cmd[at + needle.len()..];
        let starts_name = !cmd[..at].chars().next_back().is_some_and(word);
        let ends_name = !rest.chars().next().is_some_and(word);
        (starts_name || ends_name) && !names_an_env_template(rest)
    })
}

/// Whether the text after a `.env` match ends a template name such as `.env.example`
/// (not `.env.example.local`, which the file tools also treat as a real env file).
fn names_an_env_template(rest: &str) -> bool {
    let Some(suffix) = rest.strip_prefix('.') else {
        return false;
    };
    let end = suffix
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '-'))
        .unwrap_or(suffix.len());
    crate::file_edit_ops::is_env_template_suffix(&suffix[..end])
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
