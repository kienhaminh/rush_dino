//! Dream-only `memory_curate` tool for consolidating, superseding, crediting usage, and pruning
//! shared memories with an enforced Echo-Gap promotion guard.
use std::str::FromStr;

use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{
    constants::{
        DREAM_AUTHOR, MEMORY_DEFAULT_SEARCH_LIMIT, MEMORY_MAX_SEARCH_LIMIT, MEMORY_SHARED_OWNER,
    },
    memory::{
        MemoryItem, MemoryKind, MemoryQuery, MemoryStore, MemoryTier, MemoryUpdate, NewMemory,
    },
    react_loop::ToolOutput,
    tool_registry::{Tool, parse_args},
};

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum CurateAction {
    Save,
    Search,
    Delete,
    MarkUsed,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CurateArgs {
    action: CurateAction,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    ids: Option<Vec<String>>,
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
    supersedes: Option<Vec<String>>,
    #[serde(default)]
    user_confirmed: Option<bool>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

/// Memory curation tool exposed exclusively to the nightly dreamer.
pub struct CurateTool {
    store: MemoryStore,
}

impl CurateTool {
    pub fn new(store: MemoryStore) -> Self {
        Self { store }
    }

    async fn handle_save(&self, args: CurateArgs) -> ToolOutput {
        let tier = match args.tier.as_deref().map(MemoryTier::from_str).transpose() {
            Ok(v) => v,
            Err(e) => return ToolOutput::err(e.to_string()),
        };
        let kind = match args.kind.as_deref().map(MemoryKind::from_str).transpose() {
            Ok(v) => v,
            Err(e) => return ToolOutput::err(e.to_string()),
        };
        let supersedes = clean_ids(args.supersedes.unwrap_or_default());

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
                author: DREAM_AUTHOR.to_owned(),
                title: args.title,
                content: args.content,
                kind,
                tier,
                owner: args.owner,
                bump_evidence: true,
            };
            return match self.store.update(id, patch).await {
                Ok(item) => {
                    let superseded = self
                        .store
                        .supersede(&supersedes, &item.id)
                        .await
                        .unwrap_or(0);
                    let suffix = if superseded > 0 {
                        format!(" (superseded {superseded})")
                    } else {
                        String::new()
                    };
                    ToolOutput::ok(format!("Updated {}{suffix}", format_line(&item)))
                }
                Err(e) => ToolOutput::err(e.to_string()),
            };
        }

        let Some(title) = args.title else {
            return ToolOutput::err("missing required field 'title' for save");
        };
        let Some(content) = args.content else {
            return ToolOutput::err("missing required field 'content' for save");
        };

        let requested_tier = tier.unwrap_or(MemoryTier::Episode);
        let corroborated = supersedes.len() >= 2 || args.user_confirmed.unwrap_or(false);
        // Echo-Gap guard: offline dreaming cannot mint a brand-new `rule` without >= 2 sources
        // or direct user confirmation verified in the transcript.
        let effective_tier = if requested_tier == MemoryTier::Rule && !corroborated {
            MemoryTier::Episode
        } else {
            requested_tier
        };

        let evidence = i64::try_from(supersedes.len()).unwrap_or(1).max(1);
        let mut entry = match effective_tier {
            MemoryTier::Episode => {
                NewMemory::episode(kind.unwrap_or(MemoryKind::Fact), title, content)
            }
            MemoryTier::Rule => NewMemory::rule(kind.unwrap_or(MemoryKind::Fact), title, content),
        }
        .with_author(DREAM_AUTHOR)
        .with_evidence(evidence);
        if let Some(owner) = args.owner {
            entry = entry.with_owner(owner);
        }

        match self.store.save(entry).await {
            Ok(item) => {
                let superseded = self
                    .store
                    .supersede(&supersedes, &item.id)
                    .await
                    .unwrap_or(0);
                let mut notes = Vec::new();
                if effective_tier != requested_tier {
                    notes.push("downgraded to episode pending corroboration".to_owned());
                }
                if superseded > 0 {
                    notes.push(format!("superseded {superseded}"));
                }
                let suffix = if notes.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", notes.join("; "))
                };
                ToolOutput::ok(format!("Saved {}{suffix}", format_line(&item)))
            }
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_search(&self, args: CurateArgs) -> ToolOutput {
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

    async fn handle_delete(&self, args: CurateArgs) -> ToolOutput {
        let Some(id) = args.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolOutput::err("missing required field 'id' for delete");
        };
        match self.store.archive(id).await {
            Ok(true) => ToolOutput::ok(format!("Archived memory [{id}].")),
            Ok(false) => ToolOutput::err(format!("memory '{id}' not found")),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }

    async fn handle_mark_used(&self, args: CurateArgs) -> ToolOutput {
        let ids = clean_ids(args.ids.unwrap_or_default());
        if ids.is_empty() {
            return ToolOutput::err("missing non-empty 'ids' array for mark_used");
        }
        match self.store.record_used(&ids).await {
            Ok(count) => ToolOutput::ok(format!("Recorded usage for {count} memory item(s).")),
            Err(e) => ToolOutput::err(e.to_string()),
        }
    }
}

#[async_trait]
impl Tool for CurateTool {
    fn name(&self) -> &str {
        "memory_curate"
    }

    fn description(&self) -> &str {
        "Consolidate, promote, supersede, credit usage on, search, or archive shared memories during dreaming."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["save", "search", "delete", "mark_used"],
                    "description": "Curation operation to perform."
                },
                "id": {
                    "type": "string",
                    "description": "Existing memory ID to update (save) or archive (delete)."
                },
                "ids": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Existing rule IDs that proved useful today (required for mark_used)."
                },
                "owner": {
                    "type": "string",
                    "description": format!("Target owner ('{MEMORY_SHARED_OWNER}' by default, or a specific bot id).")
                },
                "tier": {
                    "type": "string",
                    "enum": ["episode", "rule"],
                    "description": "Memory tier; brand-new 'rule' requires >=2 supersedes or user_confirmed=true."
                },
                "kind": {
                    "type": "string",
                    "enum": ["profile", "fact", "strategy"],
                    "description": "Semantic category."
                },
                "title": {
                    "type": "string",
                    "description": "Short 1-line summary."
                },
                "content": {
                    "type": "string",
                    "description": "Concise actionable memory text."
                },
                "supersedes": {
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Old episode or rule IDs merged/replaced by this save."
                },
                "user_confirmed": {
                    "type": "boolean",
                    "description": "Set true only when verified directly in user transcript messages."
                },
                "query": {
                    "type": "string",
                    "description": "Full-text search query for action='search'."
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
        let parsed: CurateArgs = match parse_args(args) {
            Ok(v) => v,
            Err(err) => return err,
        };
        match parsed.action {
            CurateAction::Save => self.handle_save(parsed).await,
            CurateAction::Search => self.handle_search(parsed).await,
            CurateAction::Delete => self.handle_delete(parsed).await,
            CurateAction::MarkUsed => self.handle_mark_used(parsed).await,
        }
    }
}

fn clean_ids(raw: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for id in raw {
        let trimmed = id.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
            out.push(trimmed.to_owned());
        }
    }
    out
}

fn format_line(item: &MemoryItem) -> String {
    let anchor = match (item.session_id.as_deref(), item.source_seq) {
        (Some(sid), Some(seq)) => format!(" · session={sid} · seq={seq}"),
        (Some(sid), None) => format!(" · session={sid}"),
        _ => String::new(),
    };
    format!(
        "[{}] ({} · {} · owner={} · by {}{anchor}) {}: {}",
        item.id, item.tier, item.kind, item.owner, item.author, item.title, item.content
    )
}
