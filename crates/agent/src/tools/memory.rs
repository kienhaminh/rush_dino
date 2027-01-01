//! Unified live-chat `memory` tool (`action: save | search | delete`) backed by [`MemoryStore`].
use std::str::FromStr;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    constants::{MEMORY_DEFAULT_SEARCH_LIMIT, MEMORY_MAX_SEARCH_LIMIT, MEMORY_SHARED_OWNER},
    memory::{
        MemoryItem, MemoryKind, MemoryQuery, MemoryStore, MemoryTier, MemoryUpdate, NewMemory,
    },
    react_loop::ToolOutput,
    session::SessionStore,
    tool_registry::{Tool, parse_args},
};

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum MemoryAction {
    Save,
    Search,
    Delete,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MemoryArgs {
    action: MemoryAction,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    tier: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    content: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

/// Gives live chat bots save/update, search, and delete access over the shared [`MemoryStore`],
/// automatically anchoring new memories to the current `session_id` and latest `source_seq`.
pub struct MemoryTool {
    store: MemoryStore,
    author: String,
    session_anchor: Option<(String, SessionStore)>,
}

impl MemoryTool {
    pub fn new(store: MemoryStore, author: impl Into<String>) -> Self {
        Self {
            store,
            author: author.into(),
            session_anchor: None,
        }
    }

    /// Links newly saved memories to `session_id` and its latest message `seq` for nightly dreaming.
    pub fn with_session(mut self, session_id: impl Into<String>, sessions: SessionStore) -> Self {
        let trimmed = session_id.into().trim().to_owned();
        if !trimmed.is_empty() {
            self.session_anchor = Some((trimmed, sessions));
        }
        self
    }

    async fn handle_save(&self, args: MemoryArgs) -> ToolOutput {
        let tier = match args.tier.as_deref().map(MemoryTier::from_str).transpose() {
            Ok(v) => v,
            Err(e) => return ToolOutput::err(e.to_string()),
        };
        let kind = match args.kind.as_deref().map(MemoryKind::from_str).transpose() {
            Ok(v) => v,
            Err(e) => return ToolOutput::err(e.to_string()),
        };

        if let Some(id) = args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if args.title.is_none()
                && args.content.is_none()
                && kind.is_none()
                && tier.is_none()
                && args.owner.is_none()
            {
                return ToolOutput::err(
                    "updating a memory requires at least one of: title, content, kind, tier, owner",
                );
            }
            let patch = MemoryUpdate {
                author: self.author.clone(),
                title: args.title,
                content: args.content,
                kind,
                tier,
                owner: args.owner,
                bump_evidence: true,
            };
            return match self.store.update(id, patch).await {
                Ok(item) => ToolOutput::ok(format!("Updated {}", format_line(&item))),
                Err(e) => ToolOutput::err(e.to_string()),
            };
        }

        let Some(title) = args.title else {
            return ToolOutput::err("missing required field 'title' for save");
        };
        let Some(content) = args.content else {
            return ToolOutput::err("missing required field 'content' for save");
        };

        let mut entry = match tier.unwrap_or(MemoryTier::Episode) {
            MemoryTier::Episode => {
                NewMemory::episode(kind.unwrap_or(MemoryKind::Fact), title, content)
            }
            MemoryTier::Rule => NewMemory::rule(kind.unwrap_or(MemoryKind::Fact), title, content),
        }
        .with_author(self.author.clone());
        if let Some(owner) = args.owner {
            entry = entry.with_owner(owner);
        }
        if let Some((session_id, sessions)) = &self.session_anchor {
            entry = entry.with_session_id(session_id.clone());
            if let Ok(Some(seq)) = sessions.latest_seq(session_id).await {
                entry = entry.with_source_seq(seq);
            }
        }

        match self.store.save(entry).await {
            Ok(item) => ToolOutput::ok(format!("Saved {}", format_line(&item))),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_search(&self, args: MemoryArgs) -> ToolOutput {
        let tier = match args.tier.as_deref().map(MemoryTier::from_str).transpose() {
            Ok(v) => v,
            Err(e) => return ToolOutput::err(e.to_string()),
        };
        let kind = match args.kind.as_deref().map(MemoryKind::from_str).transpose() {
            Ok(v) => v,
            Err(e) => return ToolOutput::err(e.to_string()),
        };
        let query = MemoryQuery {
            query: args.query,
            owner: args.owner,
            tier,
            kind,
            limit: args.limit.unwrap_or(MEMORY_DEFAULT_SEARCH_LIMIT),
        };
        match self.store.search(&query).await {
            Ok(items) if items.is_empty() => ToolOutput::ok("No matching memories found."),
            Ok(items) => {
                let lines: Vec<String> = items.iter().map(format_line).collect();
                ToolOutput::ok(lines.join("\n"))
            }
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_delete(&self, args: MemoryArgs) -> ToolOutput {
        let Some(id) = args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput::err("missing required field 'id' for delete");
        };
        match self.store.archive(id).await {
            Ok(true) => ToolOutput::ok(format!("Archived memory [{id}].")),
            Ok(false) => ToolOutput::err(format!("memory '{id}' not found")),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }
}

#[async_trait]
impl Tool for MemoryTool {
    fn name(&self) -> &str {
        "memory"
    }

    fn description(&self) -> &str {
        "Save, update, search, or delete shared long-term memories across bots."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["save", "search", "delete"],
                    "description": "Operation to perform."
                },
                "id": {
                    "type": "string",
                    "description": "Memory ID (optional on save to update an existing record; required on delete)."
                },
                "owner": {
                    "type": "string",
                    "description": format!("Target owner ('{MEMORY_SHARED_OWNER}' by default, or a specific bot id to leave a note for that bot).")
                },
                "tier": {
                    "type": "string",
                    "enum": ["episode", "rule"],
                    "description": "Use 'rule' for direct user instructions/durable preferences; default 'episode' for observations."
                },
                "kind": {
                    "type": "string",
                    "enum": ["profile", "fact", "strategy"],
                    "description": "Category: 'profile' (user preferences), 'fact' (project/context), 'strategy' (lessons/workflows)."
                },
                "title": {
                    "type": "string",
                    "description": "Short 1-line summary (required when saving a new memory)."
                },
                "content": {
                    "type": "string",
                    "description": "Concise actionable memory text (required when saving a new memory)."
                },
                "query": {
                    "type": "string",
                    "description": "Full-text search query for action='search' (omit to list recent memories)."
                },
                "limit": {
                    "type": "integer",
                    "minimum": 1,
                    "maximum": MEMORY_MAX_SEARCH_LIMIT,
                    "description": format!("Maximum results for action='search' (default {MEMORY_DEFAULT_SEARCH_LIMIT}).")
                }
            },
            "required": ["action"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> ToolOutput {
        let parsed: MemoryArgs = match parse_args(args) {
            Ok(v) => v,
            Err(err) => return err,
        };
        match parsed.action {
            MemoryAction::Save => self.handle_save(parsed).await,
            MemoryAction::Search => self.handle_search(parsed).await,
            MemoryAction::Delete => self.handle_delete(parsed).await,
        }
    }
}

fn format_line(item: &MemoryItem) -> String {
    format!(
        "[{}] ({} · {} · owner={} · by {}) {}: {}",
        item.id, item.tier, item.kind, item.owner, item.author, item.title, item.content
    )
}
