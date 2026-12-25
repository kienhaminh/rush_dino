use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::AgentMessageStore,
    bot_self::BotSelf,
    observations::{Evidence, NewObservation, ObservationKind, ObservationStore, Provenance},
    pinned_instructions::{
        NewPin, PinScope, PinnedInstructions, TrustedPinSource, DEFAULT_BUDGET_CHARS,
    },
    recall::{history::HistoryRecall, memory::MemoryRecall},
    team_inbox::TeamInbox,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
};

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryAction {
    SearchMemory,
    SearchExperience,
    SearchHistory,
    ReadHistory,
    GetHistory,
    Inbox,
    ReadSelf,
    UpdateSelfNotes,
    UpdateSelfRules,
    RememberInstruction,
    ListInstructions,
    UpdateInstruction,
    ForgetInstruction,
    NoteObservation,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstructionScope {
    #[serde(rename = "self")]
    Self_,
    Team,
}

/// An instruction may contain a literal label or code span. Its own words must start
/// outside the quotation, and it must not include a quoted block or end inside a quote.
pub(super) fn contains_unquoted(text: &str, excerpt: &str) -> bool {
    let excerpt = excerpt.trim();
    if excerpt.is_empty() || !text.contains(excerpt) {
        return false;
    }
    #[derive(Clone, Copy, PartialEq)]
    enum Part {
        Block,
        Quoted,
        ClosingQuote,
        Prose,
    }

    let mut parts = vec![Part::Block; text.len()];
    let mut offset = 0;
    let mut fence = None;
    let mut inline_end = None;
    for line in text.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let trimmed = line.trim_start();
        if let Some((marker, width)) = fence {
            let closing = trimmed.trim_end();
            if closing.len() >= width && closing.bytes().all(|b| b == marker) {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with('>') || line.starts_with("    ") || line.starts_with('\t') {
            continue;
        }
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let marker = trimmed.as_bytes()[0];
            fence = Some((marker, trimmed.bytes().take_while(|b| *b == marker).count()));
            continue;
        }
        let mut previous = None;
        for (i, c) in line.char_indices() {
            let part = if inline_end == Some(c) {
                inline_end = None;
                Part::ClosingQuote
            } else if inline_end.is_some() {
                Part::Quoted
            } else {
                inline_end = match c {
                    '“' => Some('”'),
                    '‘' => Some('’'),
                    '"' | '`' => Some(c),
                    '\'' if previous.is_none_or(|p: char| !p.is_alphanumeric()) => Some(c),
                    _ => None,
                };
                if inline_end.is_some() {
                    Part::Quoted
                } else {
                    Part::Prose
                }
            };
            parts[start + i..start + i + c.len_utf8()].fill(part);
            previous = Some(c);
        }
    }
    text.match_indices(excerpt).any(|(i, _)| {
        let span = &parts[i..i + excerpt.len()];
        span.first() == Some(&Part::Prose)
            && matches!(span.last(), Some(Part::Prose | Part::ClosingQuote))
            && !span.contains(&Part::Block)
    })
}

#[derive(Deserialize, JsonSchema)]
pub struct MemoryArgs {
    /// Recall, inbox, or self-management action to execute
    pub action: MemoryAction,
    /// Search terms (`search_memory`, `search_experience`, `search_history`)
    pub query: Option<String>,
    /// Maximum results to return
    pub limit: Option<i64>,
    /// Target conversation id (`read_history`, `get_history`)
    pub conversation_id: Option<String>,
    /// Specific message id (`get_history`)
    pub message_id: Option<String>,
    /// Turn offset (`read_history`)
    pub offset: Option<i64>,
    /// Optional source filter (`search_history`)
    pub source: Option<String>,
    /// Cursor `{createdAt, messageId, rank}` for pagination
    pub before: Option<Map<String, Value>>,
    /// For `remember_instruction`, copy the operator's instruction or explicitly requested fact verbatim.
    /// For `note_observation`, durable Dreaming note (1..=2000 chars).
    /// For `update_self_notes` or `update_self_rules`, supply Markdown (max 8000 or 4000 chars respectively).
    pub content: Option<String>,
    /// Request ID of the direct operator message. Required when several messages are eligible.
    pub source_message_id: Option<String>,
    /// Scope for remember_instruction: self (default) or team.
    pub scope: Option<InstructionScope>,
    /// Short topic for the instruction or observation (max 120 chars).
    pub attribute: Option<String>,
    /// ID of the personal pin to update or forget.
    pub pin_id: Option<String>,
}

/// Unified in-process recall, inbox, and self-management tool.
pub struct MemoryTool {
    pool: Arc<SqlitePool>,
    message_store: Arc<AgentMessageStore>,
    agent_manager: Arc<AgentManager>,
    pin_budget_chars: usize,
}

impl MemoryTool {
    pub fn new(
        pool: Arc<SqlitePool>,
        message_store: Arc<AgentMessageStore>,
        agent_manager: Arc<AgentManager>,
    ) -> Self {
        Self {
            pool,
            message_store,
            agent_manager,
            pin_budget_chars: DEFAULT_BUDGET_CHARS,
        }
    }

    fn bot_self(&self) -> BotSelf {
        BotSelf::new(self.pool.clone(), self.agent_manager.clone())
    }

    pub fn with_pin_budget(mut self, budget_chars: usize) -> Self {
        self.pin_budget_chars = budget_chars;
        self
    }

    fn validate_forget_source(
        ctx: &ToolContext,
        args: &MemoryArgs,
    ) -> Result<chrono::DateTime<chrono::Utc>> {
        let excerpt = args
            .content
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                AppError::Validation("content is required for forget_instruction".into())
            })?;
        let messages = ctx
            .operator_messages
            .read()
            .map_err(|_| AppError::Validation("operator source unavailable".into()))?;
        let source = match (args.source_message_id.as_deref(), messages.as_slice()) {
            (Some(id), _) => messages.iter().find(|message| message.id == id),
            (None, [only]) => Some(only),
            (None, _) => {
                return Err(AppError::Validation(
                    "Specify source_message_id from a direct operator message".into(),
                ))
            }
        };
        if !source.is_some_and(|message| contains_unquoted(&message.text, excerpt)) {
            return Err(AppError::Validation(
                "request must be an unquoted verbatim excerpt of a direct operator message".into(),
            ));
        }
        Ok(source.expect("source checked above").said_at)
    }

    async fn remember_instruction(
        &self,
        ctx: &ToolContext,
        args: MemoryArgs,
        update: bool,
    ) -> Result<String> {
        let excerpt = args
            .content
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                AppError::Validation("content is required for remember_instruction".to_owned())
            })?;
        let source = {
            let messages = ctx
                .operator_messages
                .read()
                .map_err(|_| AppError::Validation("operator source unavailable".to_owned()))?;
            match (args.source_message_id.as_deref(), messages.as_slice()) {
                (Some(id), _) => messages.iter().find(|message| message.id == id),
                (None, [only]) => Some(only),
                (None, _) => {
                    return Err(AppError::Validation(
                        "Specify source_message_id from a direct operator message".to_owned(),
                    ))
                }
            }
            .filter(|message| contains_unquoted(&message.text, &excerpt))
            .cloned()
            .ok_or_else(|| {
                AppError::Validation(
                    "instruction must be an unquoted verbatim excerpt of a direct operator message"
                        .to_owned(),
                )
            })?
        };
        let scope = match args.scope.unwrap_or(InstructionScope::Self_) {
            InstructionScope::Self_ => PinScope::Personal(ctx.actor_or_main().to_owned()),
            InstructionScope::Team => PinScope::Team,
        };
        let scope_name = if matches!(scope, PinScope::Team) {
            "team"
        } else {
            "self"
        };
        let pins = PinnedInstructions::new(self.pool.clone(), self.pin_budget_chars);
        let new_pin = NewPin {
            text: excerpt,
            attribute: args.attribute.unwrap_or_default(),
            source_message_id: Some(source.id.clone()),
            conversation_id: Some(source.conversation_id.clone()),
            instructed_at: Some(source.said_at),
        };
        let trusted = TrustedPinSource {
            bot_id: ctx.actor_or_main().to_owned(),
            message_id: source.id,
            conversation_id: source.conversation_id,
        };
        let pin = if update {
            if !matches!(scope, PinScope::Personal(_)) {
                return Err(AppError::Validation(
                    "Only personal pins can be updated here".into(),
                ));
            }
            let target = args
                .pin_id
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| AppError::Validation("pin_id is required".into()))?;
            pins.replace_personal(new_pin, trusted, &target).await?
        } else {
            pins.create_scoped(new_pin, trusted, scope).await?
        };
        let active = pin.superseded_by.is_none() && pin.removed_at.is_none();
        if active {
            *ctx.pin_receipt.write().unwrap_or_else(|e| e.into_inner()) =
                Some(crate::runtime_context::PinReceipt::Saved);
        }
        Ok(json!({"saved": true, "id": pin.id, "scope": scope_name, "text": pin.text, "active": active}).to_string())
    }

    async fn note_observation(&self, ctx: &ToolContext, args: MemoryArgs) -> Result<String> {
        const MAX_NOTE_CHARS: usize = 2_000;
        const MAX_ATTR_CHARS: usize = 120;
        const MAX_NOTES_PER_RUN: i64 = 5;

        if ctx.delegation_depth > 0 || ctx.turn == crate::caller::TurnAuthority::Background {
            return Err(AppError::forbidden(
                "note_observation_forbidden",
                "note_observation is unavailable inside subagent or background turns",
            ));
        }

        let content = args
            .content
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                AppError::Validation("content is required for note_observation".to_owned())
            })?;
        if content.chars().count() > MAX_NOTE_CHARS {
            return Err(AppError::Validation(format!(
                "note_observation content must be at most {MAX_NOTE_CHARS} characters"
            )));
        }
        let signal = match args
            .attribute
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(attr) if attr.chars().count() > MAX_ATTR_CHARS => {
                return Err(AppError::Validation(format!(
                    "attribute must be at most {MAX_ATTR_CHARS} characters"
                )));
            }
            Some(attr) => Some(attr.to_owned()),
            None => None,
        };

        // Untrusted / outside-channel contexts always degrade to `ThirdParty` provenance so
        // Dreaming's ADR 0035 gate can never promote untrusted content into Guidance.
        let untrusted = !ctx.source_reads.outside().is_empty()
            || ctx.channel_group
            || crate::channel_turn::channel_of_context(ctx).is_some()
            || ctx.telegram_card_dm_id.is_some();
        let provenance = if untrusted {
            Provenance::ThirdParty
        } else {
            Provenance::Agent
        };

        let actor = ctx.actor_or_main();
        let fallback_bucket;
        let run_key = match ctx.run_id.as_deref() {
            Some(id) if !id.trim().is_empty() => id,
            _ => {
                fallback_bucket = format!(
                    "no-run-{}-{}",
                    ctx.conversation_id.as_deref().unwrap_or("unknown"),
                    chrono::Utc::now().format("%Y%m%d%H")
                );
                &fallback_bucket
            }
        };
        let hash = rushdino_common::digest::sha256_hex(content.as_bytes());
        let run_prefix = format!("note:{run_key}:");
        let source_id = format!("{run_prefix}{actor}:{}", &hash[..16]);

        let store = ObservationStore::new(self.pool.clone());
        let (obs, created) = store
            .append_agent_note(
                NewObservation {
                    source_id,
                    provenance,
                    kind: ObservationKind::AgentNote,
                    signal,
                    content: content.to_owned(),
                    evidence: Evidence {
                        conversation_id: ctx.conversation_id.clone(),
                        run_id: ctx.run_id.clone(),
                        agent_id: Some(actor.to_owned()),
                        ..Default::default()
                    },
                },
                &run_prefix,
                MAX_NOTES_PER_RUN,
            )
            .await?;

        Ok(json!({
            "saved": true,
            "created": created,
            "id": obs.id,
            "kind": obs.kind.as_str(),
            "provenance": obs.provenance.as_str(),
            "signal": obs.signal,
        })
        .to_string())
    }
}

#[async_trait]
impl TypedTool for MemoryTool {
    type Args = MemoryArgs;
    type Output = String;

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::MEMORY;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Registered)
    }

    fn action_scope(&self, args: &Value) -> crate::ActionScope {
        match args.get("action").and_then(Value::as_str) {
            Some("search_experience") => crate::ActionScope::PublicOrCurrentChat,
            _ => crate::ActionScope::Workspace,
        }
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        matches!(
            args.get("action").and_then(Value::as_str),
            Some(
                "search_memory"
                    | "search_experience"
                    | "search_history"
                    | "read_history"
                    | "get_history"
                    | "inbox"
                    | "read_self"
                    | "list_instructions"
            )
        )
    }

    async fn call(&self, ctx: &ToolContext, args: Self::Args) -> Result<Self::Output> {
        if matches!(
            args.action,
            MemoryAction::RememberInstruction
                | MemoryAction::UpdateInstruction
                | MemoryAction::ForgetInstruction
        ) {
            *ctx.pin_receipt.write().unwrap_or_else(|e| e.into_inner()) =
                Some(crate::runtime_context::PinReceipt::Attempted);
        }
        match args.action {
            MemoryAction::SearchExperience => {
                let query = args
                    .query
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| AppError::Validation("query is required".to_owned()))?;
                let limit = args.limit.unwrap_or(10).clamp(1, 50) as usize;
                let lessons =
                    crate::memory::experience::search(&self.pool, &ctx.actor_id, &query, limit)
                        .await?;
                Ok(json!({ "lessons": lessons }).to_string())
            }
            MemoryAction::SearchMemory => {
                let mut forward = Map::new();
                if let Some(q) = args.query {
                    forward.insert("query".to_owned(), Value::String(q));
                }
                if let Some(limit) = args.limit {
                    forward.insert("maxResults".to_owned(), json!(limit));
                }
                MemoryRecall::new(ObservationStore::new(self.pool.clone()))
                    .run(ctx, Value::Object(forward))
                    .await
            }
            MemoryAction::SearchHistory | MemoryAction::ReadHistory | MemoryAction::GetHistory => {
                let mapped_action = match args.action {
                    MemoryAction::SearchHistory => "search",
                    MemoryAction::ReadHistory => "read",
                    _ => "get",
                };
                let mut forward = Map::new();
                forward.insert("action".to_owned(), Value::String(mapped_action.to_owned()));
                if let Some(q) = args.query {
                    forward.insert("query".to_owned(), Value::String(q));
                }
                if let Some(limit) = args.limit {
                    forward.insert("limit".to_owned(), json!(limit));
                }
                if let Some(cid) = args.conversation_id {
                    forward.insert("conversationId".to_owned(), Value::String(cid));
                }
                let passive_msg_id = if matches!(args.action, MemoryAction::GetHistory) {
                    args.message_id.clone()
                } else {
                    None
                };
                if let Some(mid) = args.message_id {
                    forward.insert("messageId".to_owned(), Value::String(mid));
                }
                if let Some(offset) = args.offset {
                    forward.insert("offset".to_owned(), json!(offset));
                }
                if let Some(source) = args.source {
                    forward.insert("source".to_owned(), Value::String(source));
                }
                if let Some(before) = args.before {
                    forward.insert("before".to_owned(), Value::Object(before));
                }
                let recalled = HistoryRecall::new(self.pool.clone())
                    .run(ctx, Value::Object(forward))
                    .await?;
                if let Some(mid) = passive_msg_id.as_deref() {
                    crate::tools::context_map::record_passive_read(
                        &self.pool,
                        ctx,
                        &rushdino_context::msg_node_id(mid),
                    )
                    .await;
                }
                Ok(recalled)
            }
            MemoryAction::Inbox => {
                TeamInbox::new(self.message_store.clone(), self.agent_manager.clone())
                    .run(ctx, json!({ "action": "check" }))
                    .await
            }
            MemoryAction::ReadSelf => {
                let view = self.bot_self().read(ctx).await?;
                Ok(json!({
                    "bot_id": view.bot_id,
                    "rules": view.rules,
                    "self_rules": view.self_rules,
                    "self_notes": view.self_notes,
                })
                .to_string())
            }
            MemoryAction::UpdateSelfNotes => {
                let (bot_id, version) = self.bot_self().update_notes(ctx, args.content).await?;
                Ok(json!({
                    "bot_id": bot_id,
                    "version": version,
                    "saved": true,
                })
                .to_string())
            }
            MemoryAction::UpdateSelfRules => {
                let bot_id = self.bot_self().update_rules(ctx, args.content).await?;
                Ok(json!({
                    "bot_id": bot_id,
                    "saved": true,
                })
                .to_string())
            }
            MemoryAction::RememberInstruction => self.remember_instruction(ctx, args, false).await,
            MemoryAction::UpdateInstruction => self.remember_instruction(ctx, args, true).await,
            MemoryAction::ListInstructions => {
                let pins = PinnedInstructions::new(self.pool.clone(), self.pin_budget_chars)
                    .personal_active(ctx.actor_or_main())
                    .await?;
                Ok(json!({"instructions": pins}).to_string())
            }
            MemoryAction::ForgetInstruction => {
                let requested_at = Self::validate_forget_source(ctx, &args)?;
                let id = args
                    .pin_id
                    .filter(|s| !s.trim().is_empty())
                    .ok_or_else(|| AppError::Validation("pin_id is required".into()))?;
                PinnedInstructions::new(self.pool.clone(), self.pin_budget_chars)
                    .forget_personal(ctx.actor_or_main(), &id, requested_at)
                    .await?;
                *ctx.pin_receipt.write().unwrap_or_else(|e| e.into_inner()) =
                    Some(crate::runtime_context::PinReceipt::Forgotten);
                Ok(json!({"forgotten": true, "id": id}).to_string())
            }
            MemoryAction::NoteObservation => self.note_observation(ctx, args).await,
        }
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
