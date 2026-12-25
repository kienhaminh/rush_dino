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

use crate::tool_catalog as metadata;
mod rank;

#[cfg(test)]
mod eval;

const CORE: &[&str] = &["bash", "memory", "read", "send_user", "update_status"];
/// Tools no turn starts with, not even one that cannot search: a bot has to look for them.
const ON_DEMAND: &[&str] = &["video"];

/// What a turn that cannot search for tools is offered.
pub(crate) fn without_search(mut tools: Vec<ToolDefinition>) -> Vec<ToolDefinition> {
    tools.retain(|def| !ON_DEMAND.contains(&def.name.as_str()));
    tools
}

pub(crate) struct TurnTools {
    initial: Vec<ToolDefinition>,
    search: Option<Arc<Search>>,
}

impl TurnTools {
    /// `at_hand` names tools this turn is sure to need, offered without a search.
    pub fn new(
        initial: Vec<ToolDefinition>,
        registry: &ToolRegistry,
        discover: bool,
        at_hand: &[&str],
    ) -> Self {
        let name = crate::tool_catalog::TOOL_SEARCH.name;
        if !discover || registry.is_disabled(name) || registry.get(name).is_some() {
            return Self {
                initial: without_search(initial),
                search: None,
            };
        }
        let (mut core, catalog): (Vec<_>, Vec<_>) = initial.into_iter().partition(|def| {
            let name = def.name.as_str();
            CORE.contains(&name) || at_hand.contains(&name)
        });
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
            runtimes: registry.runtimes().clone(),
        });
        let mut definition = crate::tool_registry::tool_to_definition(search.clone());
        for (name, hint) in [
            (
                "team_tasks",
                include_str!("../../catalog/prompts/tools/find-team-tasks.md"),
            ),
            (
                "manage_bots",
                include_str!("../../catalog/prompts/tools/find-manage-bots.md"),
            ),
            (
                "group_chat",
                include_str!("../../catalog/prompts/tools/find-group-chat.md"),
            ),
            (
                "skill_search",
                include_str!("../../catalog/prompts/tools/find-skill-search.md"),
            ),
            (
                "skill_load",
                include_str!("../../catalog/prompts/tools/find-skill-load.md"),
            ),
            (
                "view_image",
                include_str!("../../catalog/prompts/tools/find-view-image.md"),
            ),
            (
                "video",
                include_str!("../../catalog/prompts/tools/find-video.md"),
            ),
            (
                "context_source",
                include_str!("../../catalog/prompts/tools/find-context-source.md"),
            ),
            (
                "preview_html",
                include_str!("../../catalog/prompts/tools/find-preview-html.md"),
            ),
            (
                "message_bot",
                include_str!("../../catalog/prompts/tools/find-message-bot.md"),
            ),
            (
                "context_handoff_write",
                include_str!("../../catalog/prompts/tools/find-context-handoff.md"),
            ),
            (
                "context_map",
                include_str!("../../catalog/prompts/tools/find-context-map.md"),
            ),
            (
                "routines",
                include_str!("../../catalog/prompts/tools/find-routines.md"),
            ),
            (
                "follow_up",
                include_str!("../../catalog/prompts/tools/find-follow-up.md"),
            ),
            (
                "request_user_input",
                include_str!("../../catalog/prompts/tools/find-request-user-input.md"),
            ),
            (
                "render_ui",
                include_str!("../../catalog/prompts/tools/find-render-ui.md"),
            ),
            (
                "app_guide",
                include_str!("../../catalog/prompts/tools/find-app-guide.md"),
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
    runtimes: Arc<crate::runtime_registry::RuntimeRegistry>,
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

    const SPEC: &'static crate::tool_catalog::ToolSpec = &crate::tool_catalog::TOOL_SEARCH;

    fn metadata(&self) -> ToolMetadata {
        ToolMetadata::builtin(Self::SPEC.name, ToolCategory::Registered)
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
            return Ok(json!({
                "available": self.catalog.iter().map(|d| &d.name).collect::<Vec<_>>(),
                "runtimes": self.runtimes.list().into_iter().map(|r| json!({
                    "id": r.runtime_id,
                    "name": r.name,
                    "kind": r.kind,
                })).collect::<Vec<_>>()
            }));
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
                json!({"candidates":candidates,"hint":include_str!("../../catalog/prompts/tools/ambiguous.md")}),
            );
        }
        let indices = ranked.load();
        if indices.is_empty() {
            return Ok(
                json!({"loaded":[], "hint":include_str!("../../catalog/prompts/tools/miss.md")}),
            );
        }
        let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        for &i in indices {
            if !loaded.contains(&i) {
                loaded.push(i);
            }
        }
        let names: Vec<_> = indices.iter().map(|&i| &self.catalog[i].name).collect();
        let runtime_matches: Vec<_> = indices
            .iter()
            .filter_map(|&i| {
                let name = &self.catalog[i].name;
                let devices = self.runtimes.device_names_providing(name);
                (!devices.is_empty()).then(|| {
                    json!({
                        "tool": name,
                        "devices": devices,
                    })
                })
            })
            .collect();
        if runtime_matches.is_empty() {
            Ok(json!({"loaded": names}))
        } else {
            Ok(json!({"loaded": names, "deviceRuntimes": runtime_matches}))
        }
    }
}

#[test]
fn yaml_matches_tool_arguments() {
    crate::tool_catalog::check_schema::<Search>();
}
