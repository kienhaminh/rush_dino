use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock, RwLock},
};

use chrono::{Local, SecondsFormat, Utc};
use chrono_tz::Tz;
use rushdino_common::models::{Role, ToolImage, UserAttachment};
use rushdino_providers::{types::ChatRequest, Provider};
use sqlx::SqlitePool;

/// The chat of the top-level run a delegated context acts for; its questions are asked there.
#[derive(Debug, Clone)]
pub struct RootChat {
    pub session_id: Option<String>,
    pub conversation_id: String,
}

/// A specific operator-authored message delivered to the current model run.
#[derive(Debug, Clone)]
pub struct OperatorMessage {
    pub id: String,
    pub text: String,
    pub conversation_id: String,
    pub said_at: chrono::DateTime<Utc>,
}

#[derive(Clone, Default)]
pub struct ToolExecutionContext {
    pub background_process_allowed: bool,
    /// Set only at admission of an interactive desktop or session turn, including a peer's
    /// direct operator desktop chat. It does not grant Main authority.
    pub desktop_turn: bool,
    pub actor_id: String,
    /// Server-derived primary role, independent of display name and slug.
    pub actor_is_main: bool,
    /// Trusted messages admitted to this run; never inherited by delegated turns.
    pub operator_messages: Arc<RwLock<Vec<OperatorMessage>>>,
    /// The last operator pin mutation in this turn. Shared with calls via the CLI bridge.
    pub pin_receipt: Arc<RwLock<Option<PinReceipt>>>,
    /// Successful source reads by this run, also shared with the local CLI tool bridge.
    pub source_reads: crate::source_reads::SourceReads,
    /// Current invocation, set by the tool dispatcher. Identifies a replay within a run.
    pub tool_call_id: Option<String>,
    /// One slot per native invocation. The dispatcher never parses attachments
    /// from text, including output controlled by external tools.
    pub tool_image: Option<Arc<OnceLock<ToolImage>>>,
    /// A single bounded `UserAttachment::Audio` for this call's result only.
    pub tool_audio: Option<Arc<OnceLock<UserAttachment>>>,
    /// Current request as presented to this turn, captured before any model output. It is
    /// evidence for reviewing an action, never proof of the sender's identity or authority.
    pub action_request: Option<Arc<str>>,
    /// Screen raw operator text, including later steering, before desktop CLI dispatch.
    pub desktop_cli_redactor: Option<Arc<rushdino_security::SecretRedactor>>,
    /// A dispatch or an unverified steer closes desktop CLI access across all turn clones.
    pub desktop_cli_closed: Arc<OnceLock<()>>,
    /// Output files generated for this channel turn, shared by its tool calls only.
    pub generated_channel_images: Option<Arc<crate::images::GeneratedChannelImages>>,
    /// Exact inbox receipt for this channel turn, never inherited by delegates.
    pub channel_receipt_id: Option<String>,
    /// Inbox delivery of an assigned group card. Tools recheck the assignment on use.
    pub group_task_receipt: Option<String>,
    /// A request from a known teammate in the internal inbox, without outside provenance.
    pub internal_peer_assignment: bool,
    /// Bound paired DM for an untrusted Telegram card selection, never inherited by delegates.
    pub telegram_card_dm_id: Option<String>,
    /// The channel turn serves a Telegram group or topic, where a bot can read the channel's
    /// history, react and pick who speaks next; false in a DM and outside channels.
    pub channel_group: bool,
    pub session_id: Option<String>,
    pub conversation_id: Option<String>,
    pub run_id: Option<String>,
    pub delegation_depth: u8,
    /// Per-agent workspace directory override. When set, file tools resolve
    /// relative paths against this directory instead of the engine's default.
    pub workspace_override: Option<PathBuf>,
    /// First-class binding between this turn and a Space or legacy pinned folder
    /// (`crate::space_binding::SpaceBinding`).
    pub space_binding: crate::space_binding::SpaceBinding,
    /// The top-level run an actor context acts for; limits on that run apply to its
    /// teammate turns too.
    pub root_run_id: Option<String>,
    pub root_chat: Option<RootChat>,
    /// The visible chat of a direct operator exchange. Delegated work has no such binding.
    pub operator_chat_id: Option<String>,
    /// Brief summary of the parent/requesting agent's context, passed down so
    /// child agents understand the broader task chain they belong to.
    pub parent_context: Option<String>,
    /// The kind of turn, which decides whether actor `main` is Main (ADR 0064); a context built
    /// for another agent from this one never copies it.
    pub turn: crate::caller::TurnAuthority,
    /// Linked chain identifier for inter-agent messages started from one turn.
    pub mission_id: Option<String>,
    /// Number of inter-agent message hops taken within the current mission.
    pub hop_count: u8,
    /// Active provider bound to this turn (used by HTML summarization in `web_fetch`).
    pub turn_provider: Option<Arc<Provider>>,
    /// Model actually selected for this turn, including its per-chat override.
    pub turn_model: Option<String>,
    /// Runtime SQLite pool for active-run abort checks & steering injection during the turn.
    pub run_pool: Option<Arc<SqlitePool>>,
    /// Event-driven cancellation signal for the active run and its descendants.
    pub cancellation_token: Option<tokio_util::sync::CancellationToken>,
    /// Shared active runtime pin for the turn (`"cloud"`, a `device_id`, or device name).
    pub active_runtime: Arc<RwLock<Option<String>>>,
    /// Set on a routine run, which nobody watches: at its step limit it pauses and asks the
    /// user through this whether to keep going (`crate::engine::run_pause`). Never inherited by
    /// delegated turns.
    pub pause_operator: Option<crate::system_broker::SharedUserInputBroker>,
    /// The `agent_loops.id` currently executing this routine/goal turn. Never inherited by
    /// delegated turns; locks background goal mutations strictly to the running goal.
    pub loop_id: Option<String>,
    /// Exact `[system, ...completed_history]` prefix captured before tool execution so
    /// `subagent(mode="fork")` can clone the parent's prompt prefix without mutating history.
    pub turn_prefix_snapshot: Arc<RwLock<Option<Arc<Vec<rushdino_common::models::Message>>>>>,
    /// Optional cache shard key override (used by `fork` subagents to share their parent's shard).
    pub prompt_cache_key_override: Option<String>,
    /// When `true` on a `subagent:` context, `ToolRouter` enforces `READ_ONLY_TOOLS` at dispatch
    /// time so `fork` subagents can keep parent tool definitions byte-identical for cache hits.
    pub subagent_read_only: bool,
    /// Exact event key under which this turn's frozen Context Map snapshot was saved.
    pub context_map_event_key: Option<String>,
}

impl ToolExecutionContext {
    pub fn active_runtime(&self) -> Option<String> {
        self.active_runtime
            .read()
            .ok()
            .and_then(|guard| guard.clone())
    }

    pub fn set_active_runtime(&self, runtime: Option<String>) {
        if let Ok(mut guard) = self.active_runtime.write() {
            *guard = runtime;
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinReceipt {
    Attempted,
    Saved,
    Forgotten,
}

impl std::fmt::Debug for ToolExecutionContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolExecutionContext")
            .field("actor_id", &self.actor_id)
            .field("channel_receipt_id", &self.channel_receipt_id)
            .field("telegram_card_dm_id", &self.telegram_card_dm_id)
            .field("channel_group", &self.channel_group)
            .field("session_id", &self.session_id)
            .field("conversation_id", &self.conversation_id)
            .field("run_id", &self.run_id)
            .field("delegation_depth", &self.delegation_depth)
            .field("workspace_override", &self.workspace_override)
            .field("space_binding", &self.space_binding)
            .field("root_run_id", &self.root_run_id)
            .field("root_chat", &self.root_chat)
            .field("parent_context", &self.parent_context)
            .field("turn", &self.turn)
            .field("mission_id", &self.mission_id)
            .field("hop_count", &self.hop_count)
            .field(
                "turn_provider",
                &self.turn_provider.as_ref().map(|p| p.model()),
            )
            .field("run_pool", &self.run_pool.is_some())
            .field("cancellation_token", &self.cancellation_token.is_some())
            .finish()
    }
}

impl ToolExecutionContext {
    pub fn is_workspace_fenced(&self) -> bool {
        self.space_binding.is_pinned_folder()
    }

    pub fn is_desktop_space(&self) -> bool {
        self.space_binding.is_desktop_space()
    }

    pub fn pinned_folder(&self) -> Option<&Path> {
        self.space_binding.pinned_root()
    }

    pub fn is_main(&self) -> bool {
        self.actor_is_main
    }

    /// Returns the non-empty actor id from context, defaulting to `"main"`.
    pub fn actor_or_main(&self) -> &str {
        let trimmed = self.actor_id.trim();
        if trimmed.is_empty() {
            "main"
        } else {
            trimmed
        }
    }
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
fn format_user_turn_time(now: chrono::DateTime<Utc>, message_id: &str) -> String {
    let (name, local) = match system_time_zone() {
        Some((name, zone)) => (name, now.with_timezone(&zone).fixed_offset()),
        None => {
            let local = now.with_timezone(&Local).fixed_offset();
            (format!("UTC{}", local.offset()), local)
        }
    };
    let timestamp = local.to_rfc3339_opts(SecondsFormat::Secs, false);
    let receipt = message_id.strip_prefix("inbox-user:").unwrap_or(message_id);
    if !receipt.is_empty()
        && receipt.len() <= 160
        && receipt
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':'))
    {
        format!("[sent {timestamp} | {name} | request {receipt}]\n")
    } else {
        format!("[sent {timestamp} | {name}]\n")
    }
}

/// Stamps every persisted (non-ephemeral) user message in `request` with `[sent ...]` if not
/// already stamped, leaving stored SQLite history clean while keeping prompt prefixes stable
/// across turns. Synthetic compacted-history summaries are skipped so they never acquire a
/// per-turn wall-clock timestamp.
pub(crate) fn stamp_user_message_times(request: &mut ChatRequest) {
    for msg in &mut request.messages {
        if msg.role == Role::User
            && msg.is_ephemeral != Some(true)
            && crate::compaction::summary_of(msg).is_none()
        {
            let prefix = format_user_turn_time(msg.created_at, &msg.id);
            if !msg.content.starts_with(&prefix) {
                msg.content = format!("{prefix}{}", msg.content);
            }
        }
    }
}
