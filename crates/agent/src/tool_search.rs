//! A turn-local projection of the already filtered catalog. Dispatch retains
//! the original registry and reviews every call, including calls from history.
use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use rushdino_providers::types::ToolDefinition;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::tool_registry::{ToolCategory, ToolContext, ToolMetadata, ToolRegistry, TypedTool};

mod metadata;
mod rank;

#[cfg(test)]
mod eval;

const SEARCH: &str = "tool_search";
const CORE: &[&str] = &["bash", "memory", "read", "send_user"];

pub(crate) struct TurnTools {
    initial: Vec<ToolDefinition>,
    search: Option<Arc<Search>>,
}

impl TurnTools {
    pub fn new(initial: Vec<ToolDefinition>, registry: &ToolRegistry, discover: bool) -> Self {
        if !discover || registry.is_disabled(SEARCH) || registry.get(SEARCH).is_some() {
            return Self {
                initial,
                search: None,
            };
        }
        let (mut core, catalog): (Vec<_>, Vec<_>) = initial
            .into_iter()
            .partition(|def| CORE.contains(&def.name.as_str()));
        if catalog.is_empty() {
            return Self {
                initial: core,
                search: None,
            };
        }
        let search = Arc::new(Search {
            catalog,
            loaded: Mutex::default(),
            index: OnceLock::new(),
        });
        let mut definition = crate::tool_registry::tool_to_definition(search.clone());
        for (name, hint) in [
            (
                "team_tasks",
                " To find existing teammates, load team_tasks and call list_agents.",
            ),
            (
                "manage_bots",
                " To create a requested teammate, load manage_bots.",
            ),
            (
                "group_chat",
                " For persistent group conversations, load group_chat.",
            ),
            (
                "skill_search",
                " To find installed skills, load skill_search.",
            ),
            ("skill_load", " Read matching skills with skill_load."),
            (
                "view_image",
                " Inspect local images visually with view_image.",
            ),
            (
                "render_preview",
                " See a local HTML render at a chosen viewport with render_preview.",
            ),
        ] {
            if search.catalog.iter().any(|tool| tool.name == name) {
                definition.description.push_str(hint);
            }
        }
        core.push(definition);
        registry.insert(search.clone());
        Self {
            initial: core,
            search: Some(search),
        }
    }

    pub fn definitions(&self) -> Vec<ToolDefinition> {
        let mut defs = self.initial.clone();
        if let Some(search) = &self.search {
            let loaded = search.loaded.lock().unwrap_or_else(|e| e.into_inner());
            defs.extend(loaded.iter().map(|&i| search.catalog[i].clone()));
        }
        defs
    }
}

struct Search {
    catalog: Vec<ToolDefinition>,
    index: OnceLock<rank::Index>,
    // Append once, so a second lookup preserves the existing schema prefix.
    loaded: Mutex<Vec<usize>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    query: String,
}

#[async_trait]
impl TypedTool for Search {
    type Args = SearchArgs;
    type Output = Value;

    fn name(&self) -> &str {
        SEARCH
    }

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(SEARCH, ToolCategory::Registered)
    }

    fn description(&self) -> &str {
        "Discover and load tools by task keywords or up to 3 exact names. Use * to list available tools. Select ambiguous matches by exact name. Loaded tools remain available for this turn."
    }

    async fn call(&self, _: &ToolContext, args: SearchArgs) -> Result<Value> {
        let query = args.query.trim();
        if query.is_empty() {
            return Err(AppError::Validation(
                "Provide a tool name, keywords or *".into(),
            ));
        }
        if query.chars().count() > 512 {
            return Err(AppError::Validation(
                "Use at most 512 characters for tool search".into(),
            ));
        }
        if query == "*" {
            return Ok(
                json!({"available":self.catalog.iter().map(|d| &d.name).collect::<Vec<_>>()}),
            );
        }
        let index = self.index.get_or_init(|| rank::Index::new(&self.catalog));
        let ranked = index.search(&self.catalog, query);
        if ranked.kind == rank::Match::Candidates {
            let candidates: Vec<_> = ranked
                .indices
                .iter()
                .map(|&i| {
                    let name = &self.catalog[i].name;
                    let summary =
                        metadata::lookup(name).map_or("Connected tool", |data| data.summary);
                    json!({"name":name,"summary":summary})
                })
                .collect();
            return Ok(
                json!({"candidates":candidates,"hint":"Search by exact name to load a tool."}),
            );
        }
        let indices = ranked.load();
        if indices.is_empty() {
            return Ok(
                json!({"loaded":[], "hint":"Try other keywords or * to list available names."}),
            );
        }
        let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        for &i in indices {
            if !loaded.contains(&i) {
                loaded.push(i);
            }
        }
        let names: Vec<_> = indices.iter().map(|&i| &self.catalog[i].name).collect();
        Ok(json!({"loaded":names}))
    }
}
