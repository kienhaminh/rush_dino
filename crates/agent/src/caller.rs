//! Who runs a `rushdino` CLI command from an agent's `bash`: the server issues the shell a caller
//! token bound to this Caller (ADR 0061), and runs the command as that agent (ADR 0045). It
//! attributes work and narrows it (no operator decisions).
use rushdino_common::{error::RefusalKind, AppError, Result};
use serde::{Deserialize, Serialize};

use crate::runtime_context::{RootChat, ToolExecutionContext};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Caller {
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_run: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_conversation: Option<String>,
    #[serde(default)]
    pub depth: u8,
    /// The trace and span of the turn that ran the command, so work it starts nests there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<String>,
    /// The agent's own workspace, where its shell starts and may write; none means the runtime
    /// home. A background process it starts is fenced the same way (ADR 0060).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The shell writes only in the workspace, (ADR 0056).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub workspace_only: bool,
    /// `workspace` is a Build project folder the mission is pinned to; writes stay inside it,
    /// temp and package caches under any permission policy (`crate::mission_folders`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub workspace_fenced: bool,
    /// Which turn the command ran in; only `Turn::Main` can make the caller Main.
    #[serde(default, skip_serializing_if = "Turn::is_agent")]
    pub turn: Turn,
    /// Policy inherited by work started from this run.
    #[serde(default, skip_serializing_if = "PermissionPolicy::is_standard")]
    pub permission_policy: PermissionPolicy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mission_id: Option<String>,
    #[serde(default, skip_serializing_if = "is_zero_u8")]
    pub hop_count: u8,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub permission_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oversight: Option<crate::agent_manager::OversightLevel>,
}

fn is_zero_u8(value: &u8) -> bool {
    *value == 0
}

/// Per-run policy inherited by work started within a run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionPolicy {
    #[default]
    Standard,
    AutoReview,
    FullAccess,
}

impl PermissionPolicy {
    fn is_standard(&self) -> bool {
        *self == Self::Standard
    }
}

/// The kind of turn a Caller runs in, set by the code that starts the turn, never by a request
/// (ADR 0064, 0013).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turn {
    /// Any agent's turn: a teammate, a delegate, or an inbox turn.
    #[default]
    Agent,
    /// Main's turn in one of the operator's chats: the desktop chat, a general session.
    Main,
    /// A general background session running a UI action (ADR 0013): it reads untrusted content
    /// with a fixed read-only tool scope, so its calls only read.
    Background,
}

impl Turn {
    fn is_agent(&self) -> bool {
        *self == Self::Agent
    }
}

impl Caller {
    /// The caller of the tool running now, if it runs inside an agent's turn.
    pub fn current() -> Option<Self> {
        let context = crate::runtime_context::current_tool_execution_context()?;
        if context.actor_id.is_empty() {
            return None;
        }
        let (root_session, root_conversation) = context
            .root_chat
            .map(|root| (root.session_id, Some(root.conversation_id)))
            .unwrap_or_default();
        let turn = crate::tracing::scope::current();
        let workspace = context
            .workspace_override
            .as_ref()
            .map(|path| path.display().to_string());
        Some(Self {
            actor: context.actor_id,
            session: context.session_id,
            conversation: context.conversation_id,
            run: context.run_id,
            root_run: context.root_run_id,
            root_session,
            root_conversation,
            depth: context.delegation_depth,
            trace: turn.as_ref().map(|turn| turn.trace_id.clone()),
            span: turn.map(|turn| turn.span_id.clone()),
            workspace,
            workspace_only: crate::runtime_context::writes_workspace_only(),
            workspace_fenced: context.workspace_fenced,
            turn: context.turn,
            permission_policy: context.permission_policy,
            permission_task: context.permission_task,
            mission_id: context.mission_id,
            hop_count: context.hop_count,
            permission_verified: context.permission_verified,
            oversight: context.oversight,
        })
    }

    /// The trace and span the caller's command ran under, when it names both.
    pub fn trace_parent(&self) -> Option<(&str, &str)> {
        Some((self.trace.as_deref()?, self.span.as_deref()?))
    }

    /// An agent working for another agent's run.
    pub fn delegated(&self) -> bool {
        self.depth > 0
    }

    /// Main itself: actor `main` at delegation depth 0 in a turn started as Main's in one of the
    /// operator's chats (`Turn::Main`). Only Main reaches the routes marked `Main` and starts turns
    /// (ADR 0064); a teammate, a delegate, an inbox turn, a
    /// background session, and a Background process another agent started never
    /// are Main.
    pub fn is_main(&self) -> bool {
        self.actor == MAIN && self.depth == 0 && self.turn == Turn::Main
    }

    /// A general background session's call (ADR 0013): it may only read.
    pub fn reads_only(&self) -> bool {
        self.turn == Turn::Background
    }

    pub fn context(&self) -> ToolExecutionContext {
        ToolExecutionContext {
            actor_id: self.actor.clone(),
            session_id: self.session.clone(),
            conversation_id: self.conversation.clone(),
            run_id: self.run.clone(),
            delegation_depth: self.depth,
            workspace_override: self
                .workspace
                .as_ref()
                .filter(|_| self.workspace_fenced)
                .map(std::path::PathBuf::from),
            workspace_fenced: self.workspace_fenced,
            root_run_id: self.root_run.clone(),
            root_chat: self
                .root_conversation
                .clone()
                .map(|conversation_id| RootChat {
                    session_id: self.root_session.clone(),
                    conversation_id,
                }),
            parent_context: None,
            turn: self.turn,
            permission_policy: self.permission_policy,
            permission_task: self.permission_task.clone(),
            mission_id: self.mission_id.clone(),
            hop_count: self.hop_count,
            permission_verified: self.permission_verified
                || (self.turn == Turn::Main && self.permission_task.is_some()),
            oversight: self.oversight,
        }
    }
}

/// Who a change is recorded as made by: the calling agent, or the operator.
pub fn author(caller: Option<&Caller>) -> String {
    caller.map_or_else(
        || OPERATOR.to_owned(),
        |caller| format!("agent:{}", caller.actor),
    )
}

/// The author name of an operator action.
pub const OPERATOR: &str = "operator";

/// Main's actor id.
pub const MAIN: &str = "main";

/// The sessions a caller reads, with their transcripts and runs (ADR 0064): the operator and Main
/// every session; any other agent none of the operator's sessions. History recall is ADR 0047's
/// and 0049's, not this.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionReach {
    /// Every session.
    pub all: bool,
}

impl SessionReach {
    pub fn of(caller: Option<&Caller>) -> Self {
        Self {
            all: caller.is_none_or(Caller::is_main),
        }
    }

    /// Whether a session is in reach.
    pub fn admits(&self) -> bool {
        self.all
    }
}

/// Whether `caller` reads the operator's sessions, as `SessionReach` decides.
pub fn sees_session(caller: Option<&Caller>) -> bool {
    SessionReach::of(caller).admits()
}

/// A session `caller` does not read (`sees_session`) answers as not found.
pub fn ensure_sees_session(caller: Option<&Caller>, what: &str) -> Result<()> {
    if sees_session(caller) {
        Ok(())
    } else {
        Err(AppError::NotFound(format!("{what} not found")))
    }
}

/// Whether `caller` may start a turn in one of the operator's conversations: the operator and
/// Main; no other agent, whose words would arrive as a new turn in someone else's chat (ADR 0064).
pub fn may_start_turn(caller: Option<&Caller>) -> Result<()> {
    let Some(caller) = caller else {
        return Ok(());
    };
    if !caller.is_main() {
        return Err(AppError::Refused {
            kind: RefusalKind::Forbidden,
            code: TURN_FORBIDDEN,
            message: "only Main starts a turn: agents cannot start one in the operator's \
                      conversations; message Main with `message_agent` (to: \"main\")"
                .into(),
        });
    }
    Ok(())
}

/// The refusal code of a turn `may_start_turn` refuses.
pub const TURN_FORBIDDEN: &str = "turn_forbidden";

/// The refusal code of a write a background session (`Caller::reads_only`) attempts.
pub const READ_ONLY: &str = "read_only";

const AGENT_TURN_MARK: &str = "[Started by agent ";
const AGENT_TURN_END: &str = ", not the user]\n\n";

/// The input of a turn `caller` starts: an agent's words are marked as its own, so neither the
/// transcript nor the model takes them for the user's; the operator's stay as typed.
pub fn turn_input(caller: Option<&Caller>, message: &str) -> String {
    match caller {
        Some(caller) => format!("{AGENT_TURN_MARK}{}{AGENT_TURN_END}{message}", caller.actor),
        None => message.to_owned(),
    }
}

/// The agent that started a turn with `input` (see `turn_input`) and its words.
pub fn agent_turn(input: &str) -> Option<(&str, &str)> {
    input
        .strip_prefix(AGENT_TURN_MARK)?
        .split_once(AGENT_TURN_END)
}

#[cfg(test)]
#[path = "caller_tests.rs"]
mod tests;
