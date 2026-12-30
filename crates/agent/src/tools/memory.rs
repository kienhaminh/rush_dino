use std::sync::Arc;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sqlx::SqlitePool;

use rushdino_common::{AppError, Result};

use crate::{
    agent_manager::AgentManager,
    agent_message_store::AgentMessageStore,
    caller::TurnAuthority,
    memory::unified::{self, Condition, Lesson},
    pinned_instructions::{
        NewPin, PinScope, PinnedInstructions, TrustedPinSource, DEFAULT_BUDGET_CHARS,
    },
    recall::history::HistoryRecall,
    team_inbox::TeamInbox,
    tool_contract::{ToolCategory, ToolContext, ToolMetadata, TypedTool},
    tool_registry::ChannelMemory,
};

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

#[derive(Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryAction {
    Search,
    Save,
    Update,
    Forget,
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryArgs {
    pub action: MemoryAction,
    pub query: Option<String>,
    pub limit: Option<i64>,
    pub content: Option<String>,
    pub kind: Option<String>,
    pub source_message_id: Option<String>,
    pub scope: Option<String>,
    pub attribute: Option<String>,
    pub id: Option<String>,
    pub version: Option<i64>,
    pub always_apply: Option<bool>,
    pub model_specific: Option<bool>,
    pub requires_tool: Option<String>,
    pub expires_at: Option<String>,
}

pub struct MemoryTool {
    pool: Arc<SqlitePool>,
    channel: Option<Arc<dyn ChannelMemory>>,
    pin_budget_chars: usize,
}

impl MemoryTool {
    pub fn new(pool: Arc<SqlitePool>) -> Self {
        Self {
            pool,
            channel: None,
            pin_budget_chars: DEFAULT_BUDGET_CHARS,
        }
    }

    pub fn with_channel(mut self, channel: Option<Arc<dyn ChannelMemory>>) -> Self {
        self.channel = channel;
        self
    }
    pub fn with_pin_budget(mut self, budget_chars: usize) -> Self {
        self.pin_budget_chars = budget_chars;
        self
    }

    fn operator_source(
        ctx: &ToolContext,
        args: &MemoryArgs,
    ) -> Result<crate::runtime_context::OperatorMessage> {
        let excerpt = args
            .content
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| AppError::Validation("content is required for an instruction".into()))?;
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
        source
            .filter(|message| contains_unquoted(&message.text, excerpt))
            .cloned()
            .ok_or_else(|| {
                AppError::Validation(
                    "request must be an unquoted verbatim excerpt of a direct operator message"
                        .into(),
                )
            })
    }

    async fn save_instruction(
        &self,
        ctx: &ToolContext,
        args: MemoryArgs,
        update: bool,
    ) -> Result<String> {
        let source = Self::operator_source(ctx, &args)?;
        let excerpt = args.content.unwrap_or_default();
        let scope = match args.scope.as_deref().unwrap_or("bot") {
            "bot" | "self" => PinScope::Personal(ctx.actor().to_owned()),
            "team" | "workspace" => PinScope::Team,
            _ => {
                return Err(AppError::Validation(
                    "Instructions require bot or workspace scope".into(),
                ))
            }
        };
        let scope_name = if matches!(scope, PinScope::Team) {
            "workspace"
        } else {
            "bot"
        };
        let pins = PinnedInstructions::new(self.pool.clone(), self.pin_budget_chars);
        let new_pin = NewPin {
            always_apply: args.always_apply,
            text: excerpt,
            attribute: args.attribute.unwrap_or_default(),
            source_message_id: Some(source.id.clone()),
            conversation_id: Some(source.conversation_id.clone()),
            instructed_at: Some(source.said_at),
        };
        let trusted = TrustedPinSource {
            bot_id: ctx.actor().to_owned(),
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
                .id
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| AppError::Validation("id is required".into()))?;
            pins.replace_personal(new_pin, trusted, &target).await?
        } else {
            pins.create_scoped(new_pin, trusted, scope).await?
        };
        let active = pin.superseded_by.is_none() && pin.removed_at.is_none();
        if active {
            *ctx.pin_receipt.write().unwrap_or_else(|e| e.into_inner()) =
                Some(crate::runtime_context::PinReceipt::Saved);
        }
        Ok(json!({"saved": active, "version":1, "id": pin.id, "scope": scope_name, "text": pin.text, "active": active}).to_string())
    }

    async fn instruction(&self, ctx: &ToolContext, args: MemoryArgs) -> Result<String> {
        *ctx.pin_receipt.write().unwrap_or_else(|e| e.into_inner()) =
            Some(crate::runtime_context::PinReceipt::Attempted);
        if args.version.is_some_and(|v| v != 1) {
            return Err(AppError::Conflict("Instruction version changed".into()));
        }
        if matches!(args.action, MemoryAction::Forget) {
            if !matches!(args.scope.as_deref(), None | Some("bot" | "self")) {
                return Err(AppError::Validation(
                    "Only personal instructions can be forgotten here".into(),
                ));
            }
            let requested_at = Self::operator_source(ctx, &args)?.said_at;
            let id = args
                .id
                .ok_or_else(|| AppError::Validation("id is required".into()))?;
            PinnedInstructions::new(self.pool.clone(), self.pin_budget_chars)
                .forget_personal(ctx.actor(), &id, requested_at)
                .await?;
            *ctx.pin_receipt.write().unwrap_or_else(|e| e.into_inner()) =
                Some(crate::runtime_context::PinReceipt::Forgotten);
            return Ok(json!({"forgotten": true, "id": id}).to_string());
        }
        let update = args.action == MemoryAction::Update;
        self.save_instruction(ctx, args, update).await
    }
}

fn scope_name(key: &str) -> &str {
    match key.split_once(':') {
        Some((scope, _)) => scope,
        None => "workspace",
    }
}

fn inaccessible() -> AppError {
    AppError::forbidden("memory_scope", "Memory is unavailable for this scope")
}

fn workspace_context(ctx: &ToolContext) -> bool {
    !ctx.is_task()
        && !ctx.channel_group
        && !matches!(
            ctx.trigger,
            crate::runtime_context::RunTrigger::ChannelMessage
        )
        && (ctx
            .conversation_id
            .as_deref()
            .is_some_and(|id| id.starts_with("group:"))
            || (!matches!(
                ctx.trigger,
                crate::runtime_context::RunTrigger::GroupMessage
            ) && !ctx
                .root_chat
                .as_ref()
                .is_some_and(|root| root.conversation_id.starts_with("group:"))))
        && ctx.telegram_card_dm_id.is_none()
        && crate::channel_turn::channel_of_context(ctx).is_none()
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
        match args["action"].as_str() {
            Some("search" | "save" | "update" | "forget") => crate::ActionScope::Conversation,
            _ => crate::ActionScope::Workspace,
        }
    }

    fn concurrency_safe_for_args(&self, args: &Value) -> bool {
        args["action"] == "search"
    }
    fn allows_read_only(&self, args: &Value) -> bool {
        args["action"] == "search"
    }

    async fn call(&self, ctx: &ToolContext, args: MemoryArgs) -> Result<String> {
        if ctx.telegram_card_dm_id.is_some() {
            return Err(inaccessible());
        }
        if crate::channel_turn::channel_of_context(ctx).is_some() {
            if args.always_apply == Some(true)
                || args.model_specific == Some(true)
                || args.requires_tool.is_some()
                || args.expires_at.is_some()
            {
                return Err(AppError::Validation(
                    "Channel notes cannot carry lesson conditions".into(),
                ));
            }
            let channel = self.channel.as_ref().ok_or_else(inaccessible)?;
            return channel
                .execute(
                    ctx,
                    serde_json::to_value(args).map_err(|e| AppError::Validation(e.to_string()))?,
                )
                .await;
        }
        if !workspace_context(ctx)
            || ctx.actor().is_empty()
            || ctx.turn == TurnAuthority::Background
        {
            return Err(inaccessible());
        }
        let conversation = ctx.conversation_id.as_deref().unwrap_or_default();
        let group = crate::groups::wakes::group_of_conversation(conversation).is_some();
        let mut scopes = unified::turn_scopes(
            &self.pool,
            ctx.actor(),
            ctx.mission_id.as_deref(),
            conversation,
            true,
        )
        .await;
        let instruction = matches!(args.kind.as_deref(), Some("instruction" | "pin"));
        if let Some(scope) = args.scope.as_deref() {
            scopes.retain(|key| match scope {
                // A request addressed to the current bot in a group stays in that group.
                "self" | "bot" if group && instruction => key.starts_with("conversation:group:"),
                "self" | "bot" => key.starts_with("bot:"),
                "team" | "workspace" => key == "general",
                "conversation" => key.starts_with("conversation:"),
                "space" => key.starts_with("space:"),
                _ => false,
            });
        }
        if scopes.is_empty() {
            return Err(inaccessible());
        }
        if args.action == MemoryAction::Search {
            let session = ctx.memory_tools.upgrade();
            let empty = crate::tool_registry::SessionToolContext::new(Vec::new());
            let environment = unified::RecallEnvironment::new(
                ctx.turn_model.as_deref().unwrap_or_default(),
                session.as_deref().unwrap_or(&empty),
            );
            let kind = match args.kind.as_deref() {
                Some("lesson") => unified::SearchKind::Lesson,
                Some("instruction" | "pin") => unified::SearchKind::Instruction,
                _ => unified::SearchKind::All,
            };
            let query = args.query.as_deref().unwrap_or_default().trim();
            let limit = args.limit.unwrap_or(10).clamp(1, 50) as usize;
            let mut items = unified::search_items(
                &self.pool,
                &scopes,
                &unified::recall_query(query),
                if query.is_empty() { limit } else { 50 },
                Some(environment),
                kind,
            )
            .await?;
            if !query.is_empty() {
                items.retain(unified::lexical_match(query));
                items.truncate(limit);
            }
            if group
                && unified::turn_scopes(&self.pool, ctx.actor(), None, conversation, true)
                    .await
                    .is_empty()
            {
                return Err(inaccessible());
            }
            // Return scope names that the next update or forget call accepts.
            for item in &mut items {
                item.scope = scope_name(&item.scope).to_owned();
                if item.kind == "pin" || item.provenance.starts_with("operator:group:") {
                    item.kind = "instruction".into();
                }
            }
            return Ok(json!({"items":items}).to_string());
        }
        if ctx.read_only || ctx.delegation_depth > 0 || !ctx.source_reads.outside().is_empty() {
            return Err(inaccessible());
        }
        let content = args.content.as_deref().unwrap_or_default().trim();
        let attribute = args.attribute.as_deref().map(str::trim);
        if content.chars().count() > 2000
            || attribute.is_some_and(|a| a.chars().count() > 120)
            || crate::boundary_review::holds_secret(content)
            || attribute.is_some_and(crate::boundary_review::holds_secret)
        {
            return Err(AppError::Validation("Memory must be free of secrets, with at most 2000 content and 120 attribute characters.".into()));
        }
        if args.action == MemoryAction::Save && (args.id.is_some() || args.version.is_some()) {
            return Err(AppError::Validation("Use update for existing items".into()));
        }
        let updating_lesson = args.action == MemoryAction::Update && !instruction;
        let tool = args.requires_tool.as_deref();
        if (args.always_apply == Some(true) && (!instruction || group))
            || ((instruction || args.action == MemoryAction::Forget)
                && (args.model_specific == Some(true)
                    || tool.is_some()
                    || args.expires_at.is_some()))
        {
            return Err(AppError::Validation(
                "Invalid conditions for this memory kind".into(),
            ));
        }
        let model_id = match args.model_specific {
            Some(true) => Condition::Set(
                ctx.turn_model
                    .as_deref()
                    .filter(|m| !m.is_empty())
                    .ok_or_else(inaccessible)?,
            ),
            Some(false) if updating_lesson => Condition::Clear,
            _ => Condition::Keep,
        };
        let tool_name = match tool {
            None => Condition::Keep,
            Some("") if updating_lesson => Condition::Clear,
            Some(name)
                if !name.is_empty()
                    && name.len() <= 128
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
                    && !crate::boundary_review::holds_secret(name) =>
            {
                Condition::Set(name)
            }
            _ => return Err(AppError::Validation("Invalid tool name".into())),
        };
        let deadline;
        let expires_at = match args.expires_at.as_deref() {
            None => Condition::Keep,
            Some("") if updating_lesson => Condition::Clear,
            Some(value) => {
                deadline = chrono::DateTime::parse_from_rfc3339(value)
                    .ok()
                    .filter(|time| *time > chrono::Utc::now())
                    .map(|time| time.to_utc().to_rfc3339())
                    .ok_or_else(|| {
                        AppError::Validation("Use an explicit future RFC3339 deadline".into())
                    })?;
                Condition::Set(&deadline)
            }
        };
        let provenance = match args.kind.as_deref().unwrap_or("lesson") {
            "instruction" | "pin" if !group => return self.instruction(ctx, args).await,
            "instruction" | "pin" => {
                let source = Self::operator_source(ctx, &args)?;
                if source.conversation_id != conversation {
                    return Err(inaccessible());
                }
                format!("operator:group:{}", source.id)
            }
            "lesson" if args.source_message_id.is_some() => {
                let source = Self::operator_source(ctx, &args)?;
                if source.conversation_id != conversation {
                    return Err(inaccessible());
                }
                format!("feedback:{}", source.id)
            }
            "lesson" => {
                format!("bot:{}", ctx.run_id.as_deref().unwrap_or(ctx.actor()))
            }
            _ => {
                return Err(AppError::Validation(
                    "Invalid memory kind or source for this scope".into(),
                ))
            }
        };
        let forget = args.action == MemoryAction::Forget;
        let conditions_only = updating_lesson
            && args.content.is_none()
            && (args.model_specific.is_some() || tool.is_some() || args.expires_at.is_some());
        if !forget && content.is_empty() && !conditions_only {
            return Err(AppError::Validation("content is required".into()));
        }
        let target = if args.action == MemoryAction::Save {
            None
        } else {
            Some(
                args.id
                    .as_deref()
                    .zip(args.version)
                    .ok_or_else(|| AppError::Validation("id and version are required".into()))?,
            )
        };
        let scope = if args.scope.is_none() && !group {
            crate::memory_scope::bot_scope(ctx.actor())
        } else {
            scopes.remove(0)
        };
        let item = Lesson {
            owner: ctx.actor(),
            scope: &scope,
            content,
            attribute,
            provenance: &provenance,
            model_id,
            tool_name,
            expires_at,
        }
        .write(&self.pool, target, forget)
        .await?;
        if instruction {
            *ctx.pin_receipt.write().unwrap_or_else(|e| e.into_inner()) = Some(if forget {
                crate::runtime_context::PinReceipt::Forgotten
            } else {
                crate::runtime_context::PinReceipt::Saved
            });
        }
        Ok(json!({"saved":!forget,"forgotten":forget,"id":item.id,"version":item.version,"scope":scope_name(&item.scope)}).to_string())
    }
}

#[derive(Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HistoryAction {
    Channel,
    Search,
    Read,
    Get,
    Inbox,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryArgs {
    pub action: HistoryAction,
    pub before_message_id: Option<String>,
    pub query: Option<String>,
    pub limit: Option<i64>,
    pub conversation_id: Option<String>,
    pub message_id: Option<String>,
    pub offset: Option<i64>,
    pub source: Option<String>,
    pub before: Option<Map<String, Value>>,
}

pub struct HistoryTool {
    reads: Option<Arc<dyn crate::tool_registry::ConversationReads>>,
    pool: Arc<SqlitePool>,
    message_store: Arc<AgentMessageStore>,
    agent_manager: Arc<AgentManager>,
}

impl HistoryTool {
    pub fn with_reads(
        mut self,
        reads: Option<Arc<dyn crate::tool_registry::ConversationReads>>,
    ) -> Self {
        self.reads = reads;
        self
    }
    pub fn new(
        pool: Arc<SqlitePool>,
        message_store: Arc<AgentMessageStore>,
        agent_manager: Arc<AgentManager>,
    ) -> Self {
        Self {
            pool,
            reads: None,
            message_store,
            agent_manager,
        }
    }
}

#[async_trait]
impl TypedTool for HistoryTool {
    type Args = HistoryArgs;
    type Output = String;
    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::HISTORY;
    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Registered)
    }
    fn concurrency_safe_for_args(&self, _: &Value) -> bool {
        true
    }
    fn action_scope(&self, args: &Value) -> crate::ActionScope {
        if args["action"] == "channel" {
            crate::ActionScope::Conversation
        } else {
            crate::ActionScope::Workspace
        }
    }
    fn returns_outside_content(&self, args: &Value) -> bool {
        args["action"] == "channel"
    }
    fn offered(&self, ctx: &ToolContext) -> bool {
        if crate::channel_turn::channel_of_context(ctx).is_some() {
            ctx.channel_group
                && ctx.turn != crate::caller::TurnAuthority::Background
                && self.reads.is_some()
        } else {
            ctx.telegram_card_dm_id.is_none()
        }
    }
    async fn call(&self, ctx: &ToolContext, args: HistoryArgs) -> Result<String> {
        if matches!(args.action, HistoryAction::Channel) {
            if !ctx.channel_group
                || ctx.turn == crate::caller::TurnAuthority::Background
                || crate::channel_turn::channel_of_context(ctx).is_none()
                || args.conversation_id.is_some()
            {
                return Err(inaccessible());
            }
            return self
                .reads
                .as_ref()
                .ok_or_else(inaccessible)?
                .history(ctx, args.query, args.message_id, args.before_message_id)
                .await;
        }
        if crate::channel_turn::channel_of_context(ctx).is_some()
            || ctx.telegram_card_dm_id.is_some()
        {
            return Err(inaccessible());
        }
        if !workspace_context(ctx)
            || ctx
                .conversation_id
                .as_deref()
                .is_some_and(|id| id.starts_with("group:"))
        {
            return Err(inaccessible());
        }
        if matches!(args.action, HistoryAction::Inbox) {
            return TeamInbox::new(self.message_store.clone(), self.agent_manager.clone())
                .check(ctx)
                .await;
        }
        HistoryRecall::new(self.pool.clone()).run(ctx,json!({
            "action":args.action,"query":args.query,"limit":args.limit,"conversationId":args.conversation_id,
            "messageId":args.message_id,"offset":args.offset,"source":args.source,"before":args.before
        })).await
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
