use std::{future::Future, path::PathBuf};

use chrono::{Local, SecondsFormat, Utc};
use chrono_tz::Tz;
use rushdino_common::models::{Message, Role};
use rushdino_providers::types::ChatRequest;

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

/// The machine's IANA time zone: `TZ` when it names one, otherwise the OS setting.
pub(crate) fn system_time_zone() -> Option<(String, Tz)> {
    let named = |name: String| name.parse::<Tz>().ok().map(|zone| (name, zone));
    std::env::var("TZ")
        .ok()
        .and_then(named)
        .or_else(|| iana_time_zone::get_timezone().ok().and_then(named))
}

/// Deterministic timestamp header derived from a user message's persisted `created_at` so
/// cross-turn model prefixes stay byte-identical without mutating stored display text.
pub(crate) fn format_user_turn_time(now: chrono::DateTime<Utc>) -> String {
    let (name, local) = match system_time_zone() {
        Some((name, zone)) => (name, now.with_timezone(&zone).fixed_offset()),
        None => {
            let local = now.with_timezone(&Local).fixed_offset();
            (format!("UTC{}", local.offset()), local)
        }
    };
    format!(
        "[sent {} | {}]\n",
        local.to_rfc3339_opts(SecondsFormat::Secs, false),
        name,
    )
}

/// Stamps every persisted (non-ephemeral) user message in `request` with `[sent ...]` if not
/// already stamped, leaving stored SQLite history clean while keeping prompt prefixes stable
/// across turns.
pub(crate) fn stamp_user_message_times(request: &mut ChatRequest) {
    for msg in &mut request.messages {
        if msg.role == Role::User
            && msg.is_ephemeral != Some(true)
            && !msg.content.starts_with("[sent ")
        {
            let prefix = format_user_turn_time(msg.created_at);
            msg.content = format!("{prefix}{}", msg.content);
        }
    }
}

pub(crate) fn insert_ephemeral_before_last_user(request: &mut ChatRequest, message: Message) {
    let index = request
        .messages
        .iter()
        .rposition(|message| message.role == Role::User && message.is_ephemeral != Some(true))
        .unwrap_or(request.messages.len());
    request.messages.insert(index, message);
}
