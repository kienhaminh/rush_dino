use std::{future::Future, path::PathBuf, sync::Arc};

use async_trait::async_trait;
use serde_json::{json, Value};

use rushdino_common::{AppError, Result};

use crate::{
    system_broker::{SharedSystemBroker, ShellExecRequest},
    tool_registry::Tool,
};

/// The chat of the top-level run a delegated context acts for; its questions are asked there.
#[derive(Debug, Clone)]
pub struct RootChat {
    pub session_id: Option<String>,
    pub conversation_id: String,
}

#[derive(Debug, Clone, Default)]
pub struct ToolExecutionContext {
    pub actor_id: String,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub run_id: Option<String>,
    pub delegation_depth: u8,
    /// Per-agent workspace directory override. When set, file tools resolve
    /// relative paths against this directory instead of the engine's default.
    pub workspace_override: Option<PathBuf>,
    /// `workspace_override` is a Build project folder the turn's mission is pinned to: shell and
    /// file tools write only there, temp and package caches, even under Full Access
    /// (`crate::mission_folders`).
    pub workspace_fenced: bool,
    /// The top-level run an actor context acts for; limits on that run apply to its
    /// teammate turns too.
    pub root_run_id: Option<String>,
    pub root_chat: Option<RootChat>,
    /// Brief summary of the parent/requesting agent's context, passed down so
    /// child agents understand the broader task chain they belong to.
    pub parent_context: Option<String>,
    /// The kind of turn, which decides whether actor `main` is Main (ADR 0064); a context built
    /// for another agent from this one never copies it.
    pub turn: crate::caller::Turn,
    pub permission_policy: crate::caller::PermissionPolicy,
    pub permission_task: Option<String>,
    /// Linked chain identifier for inter-agent messages started from one turn.
    pub mission_id: Option<String>,
    /// Number of inter-agent message hops taken within the current mission.
    pub hop_count: u8,
    /// True only when `permission_task` came from an authenticated operator turn
    /// or was propagated through a verified message chain.
    pub permission_verified: bool,
    /// Effective behavioral oversight level for this bot turn (`hand_over`, `review`, `approve`).
    pub oversight: Option<crate::agent_manager::OversightLevel>,
}

tokio::task_local! {
    static TOOL_EXECUTION_CONTEXT: ToolExecutionContext;
}

pub fn with_tool_execution_context<F, T>(
    context: ToolExecutionContext,
    future: F,
) -> impl Future<Output = T>
where
    F: Future<Output = T>,
{
    TOOL_EXECUTION_CONTEXT.scope(context, future)
}

pub fn current_tool_execution_context() -> Option<ToolExecutionContext> {
    TOOL_EXECUTION_CONTEXT.try_with(Clone::clone).ok()
}

tokio::task_local! {
    static WORKSPACE_ONLY: ();
}

/// Runs `future` with shell writes confined to the workspace.
pub async fn workspace_only<F: Future>(future: F) -> F::Output {
    WORKSPACE_ONLY.scope((), future).await
}

/// Whether the running turn's shell is confined to its workspace (see `workspace_only`).
pub fn writes_workspace_only() -> bool {
    WORKSPACE_ONLY.try_with(|()| ()).is_ok()
}

pub struct ShellExecTool {
    timeout_secs: u64,
    broker: SharedSystemBroker,
    home: PathBuf,
    guard: Arc<crate::danger::Guard>,
}

impl ShellExecTool {
    /// `home` is the runtime home, the workspace of an agent that has none of its own.
    pub fn new(
        timeout_secs: u64,
        broker: SharedSystemBroker,
        home: PathBuf,
        guard: Arc<crate::danger::Guard>,
    ) -> Self {
        Self {
            timeout_secs,
            broker,
            home,
            guard,
        }
    }
}

#[async_trait]
impl Tool for ShellExecTool {
    fn name(&self) -> &str {
        "bash"
    }

    fn description(&self) -> &str {
        "Execute a bash command and return its output (exit status, stdout, stderr). \
         Use for shell operations, running tests, git commands, build tools, and system tasks. \
         The command starts in the workspace; its filesystem access follows the current run's \
         security level and operating-system permissions. It runs to completion and its \
         process group is killed when it ends: start servers and watchers with \
         `rushdino process start`, never with `&` or `nohup`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "The bash command to execute"
                },
                "cwd": {
                    "type": "string",
                    "description": "Optional working directory for the command, relative to the workspace"
                },
                "timeoutSeconds": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": 3600,
                    "description": "Optional deadline for long builds or tests, up to one hour. Omit to use the default tool timeout."
                }
            },
            "required": ["command"]
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        // Accept "command" (canonical) or "cmd" (common LLM alias).
        let command = args
            .get("command")
            .or_else(|| args.get("cmd"))
            .and_then(Value::as_str)
            .ok_or_else(|| AppError::Validation("command is required".to_owned()))?;

        if let Some(hint) = crate::background_processes::backgrounding_hint(command) {
            return Err(AppError::Validation(hint));
        }

        let context = current_tool_execution_context();
        let permission_policy = if crate::approval_checkpoint::current()
            .is_some_and(|state| state.get("resume_request").is_some())
        {
            crate::caller::PermissionPolicy::Standard
        } else {
            self.guard.policy()
        };
        let timeout_secs = match args.get("timeoutSeconds") {
            None => self.timeout_secs,
            Some(value) => value
                .as_u64()
                .filter(|seconds| (1..=3600).contains(seconds))
                .ok_or_else(|| {
                    AppError::Validation("timeoutSeconds must be an integer from 1 to 3600".into())
                })?,
        };
        let cwd = args.get("cwd").and_then(Value::as_str).map(PathBuf::from);
        let caller = crate::caller::Caller::current();
        let workspace = context
            .as_ref()
            .and_then(|ctx| ctx.workspace_override.clone())
            .unwrap_or_else(|| self.home.clone());

        let request = ShellExecRequest {
            command: command.to_owned(),
            workspace,
            runtime_home: self.home.clone(),
            workspace_only: writes_workspace_only(),
            workspace_fenced: context.as_ref().is_some_and(|ctx| ctx.workspace_fenced),
            permission_policy,
            host_cwd: cwd,
            timeout_secs,
            session_id: context.as_ref().and_then(|ctx| ctx.session_id.clone()),
            conversation_id: context.as_ref().and_then(|ctx| ctx.conversation_id.clone()),
            run_id: context.as_ref().and_then(|ctx| ctx.run_id.clone()),
            caller,
        };
        let guard = &self.guard;
        let result = if let Some(id) = crate::approval_checkpoint::current()
            .and_then(|frame| frame["active_shell"]["id"].as_str().map(str::to_owned))
        {
            guard_sensitive_file(command, permission_policy)?;
            let result = self.broker.resume_shell(&id).await?;
            if let Some(mut frame) = crate::approval_checkpoint::current() {
                frame
                    .as_object_mut()
                    .expect("shell frame")
                    .remove("resume_request");
                frame
                    .as_object_mut()
                    .expect("shell frame")
                    .remove("active_shell");
                crate::approval_checkpoint::update(frame);
            }
            result
        } else {
            async {
                let managed_mutation = request.host_cwd.is_none()
                    && request
                        .caller
                        .as_ref()
                        .is_some_and(|caller| caller.run == request.run_id)
                    && rushdino_common::commands::split_cli_words(command).is_some_and(|words| {
                        words.first().is_some_and(|program| program == "rushdino")
                            && rushdino_common::commands::Catalog::compiled()
                                .command(
                                    &words
                                        .iter()
                                        .skip(1)
                                        .take_while(|word| !word.starts_with('-'))
                                        .cloned()
                                        .collect::<Vec<_>>()
                                        .join("."),
                                )
                                .is_some_and(|contract| {
                                    contract.domain_owned()
                                        && contract.effects
                                            != [rushdino_common::commands::Effect::Observation]
                                })
                    });
                if managed_mutation {
                    let policy = crate::danger::GuardPolicy::from_snapshot(
                        permission_policy,
                        context
                            .as_ref()
                            .and_then(|ctx| ctx.permission_task.as_deref()),
                    );
                    let chat = context.as_ref().and_then(crate::danger::Chat::of);
                    let agent = context.as_ref().map_or("main", |ctx| ctx.actor_id.as_str());
                    let strict_approve = context.as_ref().is_some_and(|ctx| {
                        ctx.oversight == Some(crate::agent_manager::OversightLevel::Approve)
                    });
                    guard
                        .authorize_launch_with_oversight(
                            policy,
                            agent,
                            chat.as_ref(),
                            command,
                            Some(&request.workspace),
                            Some(&request.workspace),
                            None,
                            strict_approve,
                        )
                        .await?;
                }
                if let Some(result) = self.broker.execute_cli(&request).await? {
                    return Ok(result);
                }
                guard_sensitive_file(command, permission_policy)?;
                let launch = self.broker.prepare_shell(&request).await?;
                let policy = crate::danger::GuardPolicy::from_snapshot(
                    permission_policy,
                    context
                        .as_ref()
                        .and_then(|ctx| ctx.permission_task.as_deref()),
                );
                let chat = context.as_ref().and_then(crate::danger::Chat::of);
                let agent = context.as_ref().map_or("main", |ctx| ctx.actor_id.as_str());
                let strict_approve = context.as_ref().is_some_and(|ctx| {
                    ctx.oversight == Some(crate::agent_manager::OversightLevel::Approve)
                });
                guard
                    .authorize_launch_with_oversight(
                        policy,
                        agent,
                        chat.as_ref(),
                        &request.command,
                        Some(&launch.workspace),
                        Some(&launch.cwd),
                        launch.fence.as_ref(),
                        strict_approve,
                    )
                    .await?;
                let shell_id = crate::shell_inflight::new_id();
                let pool = crate::approval_checkpoint::bound_pool();
                if let Some(pool) = &pool {
                    crate::shell_inflight::note_running(
                        pool,
                        &shell_id,
                        request.run_id.as_deref(),
                        request.conversation_id.as_deref(),
                        &request.command,
                        launch.cwd.to_str().unwrap_or(""),
                    )
                    .await?;
                }
                let result = self.broker.execute_prepared_shell(request, launch).await;
                if let Some(pool) = &pool {
                    let _ = crate::shell_inflight::note_done(pool, &shell_id).await;
                }
                result
            }
            .await?
        };

        if let Some(mut frame) = crate::approval_checkpoint::current() {
            frame
                .as_object_mut()
                .expect("shell frame")
                .remove("active_shell");
            frame
                .as_object_mut()
                .expect("shell frame")
                .remove("resume_request");
            crate::approval_checkpoint::update(frame);
        }
        Ok(format!(
            "status: {}\ncwd: {}\nstdout:\n{}\nstderr:\n{}",
            result.exit_status,
            result.cwd.display(),
            clip_output(&result.stdout, OUTPUT_MAX_CHARS),
            clip_output(&result.stderr, OUTPUT_MAX_CHARS)
        ))
    }
}

fn guard_sensitive_file(
    command: &str,
    permission_policy: crate::caller::PermissionPolicy,
) -> Result<()> {
    if references_sensitive_file(command)
        && permission_policy != crate::caller::PermissionPolicy::FullAccess
    {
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
