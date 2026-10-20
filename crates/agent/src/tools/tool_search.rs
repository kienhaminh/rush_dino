use std::{
    collections::BTreeSet,
    sync::{Arc, RwLock},
};

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use rushdino_providers::types::ToolDefinition;
use serde_json::{json, Value};

use crate::tool_registry::Tool;

pub struct ToolSearchTool {
    catalog: Vec<ToolDefinition>,
    selected: RwLock<BTreeSet<String>>,
    jev_selected: RwLock<BTreeSet<String>>,
    disabled: Arc<RwLock<Vec<String>>>,
}

pub(crate) fn is_core(name: &str) -> bool {
    matches!(
        name,
        "message" | "request_user_input" | "project" | "skill_search" | "command"
    )
}

impl ToolSearchTool {
    pub(crate) fn new(
        mut catalog: Vec<ToolDefinition>,
        disabled: Arc<RwLock<Vec<String>>>,
    ) -> Self {
        catalog.retain(|tool| tool.name != "tool_search");
        catalog.sort_by(|a, b| a.name.cmp(&b.name));
        catalog.dedup_by(|a, b| a.name == b.name);
        let selected = catalog
            .iter()
            .filter(|tool| is_core(&tool.name))
            .map(|tool| tool.name.clone())
            .collect();
        Self {
            catalog,
            selected: RwLock::new(selected),
            jev_selected: RwLock::new(BTreeSet::new()),
            disabled,
        }
    }

    pub(crate) async fn select_with_jev(&self, jev: &rushdino_common::jev::JevClient, query: &str) {
        if query.trim().is_empty() {
            return;
        }
        let candidates: Vec<_> = {
            let disabled = self.disabled.read().expect("tool registry lock poisoned");
            self.catalog
                .iter()
                .filter(|tool| !is_core(&tool.name) && !disabled.contains(&tool.name))
                .map(|tool| {
                    (
                        tool.name.clone(),
                        format!(
                            "{}: {}",
                            tool.name,
                            tool.description.chars().take(1000).collect::<String>()
                        ),
                    )
                })
                .collect()
        };
        if candidates.is_empty() {
            return;
        }
        let descriptions: Vec<_> = candidates.iter().map(|(_, text)| text.clone()).collect();
        let query: String = query.chars().take(8000).collect();
        let started = std::time::Instant::now();
        let scores = match tokio::time::timeout(
            std::time::Duration::from_secs(2),
            jev.rank_tools(&query, &descriptions),
        )
        .await
        {
            Ok(Ok(scores)) => scores,
            Ok(Err(err)) => {
                tracing::warn!(error = %err, "Jev tool selection failed; using agent discovery");
                return;
            }
            Err(_) => {
                tracing::warn!("Jev tool selection timed out; using agent discovery");
                return;
            }
        };
        let mut ranked: Vec<_> = candidates
            .into_iter()
            .zip(scores)
            .filter(|(_, score)| *score >= 0.5)
            .collect();
        ranked.sort_by(|((a, _), a_score), ((b, _), b_score)| {
            b_score.total_cmp(a_score).then_with(|| a.cmp(b))
        });
        ranked.truncate(10);
        let names: Vec<_> = ranked.into_iter().map(|((name, _), _)| name).collect();
        self.jev_selected
            .write()
            .expect("tool search lock poisoned")
            .extend(names.iter().cloned());
        self.selected
            .write()
            .expect("tool search lock poisoned")
            .extend(names.iter().cloned());
        tracing::info!(selected_tools = ?names, duration_ms = started.elapsed().as_millis() as u64,
            "Jev tool selection completed");
    }

    pub(crate) fn selection_source(&self, name: &str) -> &'static str {
        if is_core(name) {
            "core"
        } else if self
            .jev_selected
            .read()
            .expect("tool search lock poisoned")
            .contains(name)
        {
            "jev"
        } else if name == "tool_search"
            || self
                .selected
                .read()
                .expect("tool search lock poisoned")
                .contains(name)
        {
            "agent_search"
        } else {
            "unadvertised"
        }
    }

    pub fn active_definitions(&self) -> Vec<ToolDefinition> {
        let selected = self.selected.read().expect("tool search lock poisoned");
        let disabled = self.disabled.read().expect("tool registry lock poisoned");
        let mut definitions: Vec<_> = self
            .catalog
            .iter()
            .filter(|tool| selected.contains(&tool.name) && !disabled.contains(&tool.name))
            .cloned()
            .collect();
        if !disabled.iter().any(|name| name == self.name()) {
            definitions.push(ToolDefinition {
                name: self.name().to_owned(),
                description: self.description().to_owned(),
                parameters: self.parameters(),
            });
        }
        definitions.sort_by(|a, b| a.name.cmp(&b.name));
        definitions
    }
}

#[async_trait]
impl Tool for ToolSearchTool {
    fn name(&self) -> &str {
        "tool_search"
    }

    fn description(&self) -> &str {
        "Find tools by exact name or English keywords describing a capability. Matching tools become callable with their full schemas on the next model request in this turn. Search again when another capability is needed."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": {"type": "string", "description": "Exact tool name or capability keywords, e.g. read file, search web, schedule"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 10, "default": 5}
            },
            "required": ["query"],
            "additionalProperties": false
        })
    }

    async fn execute(&self, args: Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|query| !query.is_empty())
            .ok_or_else(|| AppError::Validation("query must be a nonempty string".to_owned()))?
            .to_lowercase();
        let limit = match args.get("limit") {
            None => 5,
            Some(value) => value
                .as_u64()
                .filter(|limit| (1..=10).contains(limit))
                .ok_or_else(|| {
                    AppError::Validation("limit must be an integer from 1 to 10".to_owned())
                })? as usize,
        };
        let terms: Vec<_> = query
            .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
            .filter(|term| !term.is_empty())
            .collect();
        let mut matches: Vec<_> = self
            .catalog
            .iter()
            .filter(|tool| {
                !self
                    .disabled
                    .read()
                    .expect("tool registry lock poisoned")
                    .contains(&tool.name)
            })
            .filter_map(|tool| {
                let name = tool.name.to_lowercase();
                let description = tool.description.to_lowercase();
                let score = if name == query {
                    usize::MAX
                } else {
                    terms.iter().fold(0, |score, term| {
                        score
                            + usize::from(name.contains(term)) * 3
                            + usize::from(description.contains(term))
                    })
                };
                (score > 0).then_some((score, tool))
            })
            .collect();
        matches.sort_by(|(a_score, a), (b_score, b)| {
            b_score.cmp(a_score).then_with(|| a.name.cmp(&b.name))
        });
        let total_matches = matches.len();
        matches.truncate(limit);
        let mut selected = self.selected.write().expect("tool search lock poisoned");
        let tools: Vec<_> = matches
            .into_iter()
            .map(|(_, tool)| {
                selected.insert(tool.name.clone());
                json!({"name": tool.name, "description": tool.description})
            })
            .collect();
        Ok(json!({
            "tools": tools,
            "total_matches": total_matches,
            "message": "Matched schemas are available on the next request. If no tools match, try an exact name or different English keywords."
        }).to_string())
    }
}
