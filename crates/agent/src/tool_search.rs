//! A turn-local projection of the already filtered catalog. Dispatch retains
//! the original registry and reviews every call, including calls from history.
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use rushdino_providers::types::ToolDefinition;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::tool_registry::{ToolCategory, ToolContext, ToolMetadata, ToolRegistry, TypedTool};

use crate::tool_catalog;

mod rank;

#[cfg(test)]
mod eval;

pub(crate) struct TurnTools {
    initial: Vec<ToolDefinition>,
    search: Option<Arc<Search>>,
}

impl TurnTools {
    pub fn fixed(initial: Vec<ToolDefinition>) -> Self {
        Self {
            initial,
            search: None,
        }
    }

    pub fn initial(&self) -> &[ToolDefinition] {
        &self.initial
    }

    /// Split the permitted tools into the initial menu and a searchable catalog.
    pub fn new(
        offered: Vec<ToolDefinition>,
        registry: &ToolRegistry,
        initially_visible: impl Fn(&str) -> bool,
    ) -> Self {
        let (mut core, catalog): (Vec<_>, Vec<_>) = offered
            .into_iter()
            .partition(|def| initially_visible(&def.name));
        if catalog.is_empty() {
            return Self::fixed(core);
        }
        let search = Arc::new(Search {
            catalog,
            plugins: registry.plugins.clone(),
            loaded: Mutex::default(),
            index: OnceLock::new(),
            runtimes: registry.runtimes().clone(),
        });
        let mut definition = crate::tool_registry::tool_to_definition(search.clone());
        definition.description.push_str(&inventory(&search.catalog));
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
            defs.retain(|d| search.plugins.allows(&d.name));
        }
        defs
    }
}

/// Advertise only the filtered snapshot, once. Never inline external descriptions.
/// A connector with many actions takes one slot regardless of its tool count.
fn inventory(catalog: &[ToolDefinition]) -> String {
    let mut names = BTreeSet::new();
    for tool in catalog {
        let (name, connector) = match tool.name.split_once("__") {
            Some((prefix, _)) => (prefix, true),
            None => (tool.name.as_str(), false),
        };
        if !name.is_empty()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        {
            names.insert((connector, name));
        }
    }
    let mut hint = String::new();
    for (connector, name) in names {
        let suffix = if connector { "__*" } else { "" };
        if hint.len() + name.len() + suffix.len() + 1 > 384 {
            hint.push_str(" …");
            break;
        }
        hint.push(' ');
        hint.push_str(name);
        hint.push_str(suffix);
    }
    hint
}

struct Search {
    plugins: crate::tool_registry::PluginSelection,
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

    async fn call(&self, ctx: &ToolContext, args: SearchArgs) -> Result<Value> {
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
        let task = ctx.is_task();
        if query == "*" {
            if task {
                return Ok(
                    json!({"available": self.catalog.iter().filter(|d|self.plugins.allows(&d.name)).map(|d| &d.name).collect::<Vec<_>>() }),
                );
            }
            return Ok(json!({
                "available": self.catalog.iter().filter(|d|self.plugins.allows(&d.name)).map(|d| &d.name).collect::<Vec<_>>(),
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
                .filter(|&&i| self.plugins.allows(&self.catalog[i].name))
                .map(|&i| candidate(&self.catalog[i]))
                .collect();
            return Ok(
                json!({"candidates":candidates,"hint":rushdino_common::prompt!(tools.ambiguous)}),
            );
        }
        let indices: Vec<_> = ranked
            .load()
            .iter()
            .copied()
            .filter(|&i| self.plugins.allows(&self.catalog[i].name))
            .collect();
        if indices.is_empty() {
            return Ok(json!({"loaded":[], "hint":rushdino_common::prompt!(tools.miss)}));
        }
        let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        for &i in &indices {
            if !loaded.contains(&i) {
                loaded.push(i);
            }
        }
        let names: Vec<_> = indices.iter().map(|&i| &self.catalog[i].name).collect();
        if task {
            return Ok(json!({"loaded": names}));
        }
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

fn purpose(description: &str) -> &str {
    description
        .split_once(". ")
        .map_or(description, |(first, _)| first)
}

fn candidate(tool: &ToolDefinition) -> Value {
    let name = &tool.name;
    if tool_catalog::lookup(name).is_some() {
        let summary = purpose(&tool.description);
        return json!({"name": name, "summary": summary.chars().take(160).collect::<String>()});
    }
    // Keep connector-supplied text separate from trusted catalog guidance.
    let mut result = json!({"name": name});
    if let Some((connector, _)) = name.split_once("__") {
        result["connector"] = json!(connector);
    }
    let excerpt = tool
        .description
        .chars()
        .take(1024)
        .map(|ch| {
            if ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
                ' '
            } else {
                ch
            }
        })
        .collect::<String>();
    let summary = excerpt.split_whitespace().collect::<Vec<_>>().join(" ");
    if !summary.is_empty() {
        result["untrusted_description"] = json!(summary.chars().take(160).collect::<String>());
    }
    result
}

#[test]
fn yaml_matches_tool_arguments() {
    crate::tool_catalog::check_schema::<Search>();
}
