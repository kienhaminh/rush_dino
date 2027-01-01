//! Frozen per-session prefix snapshot and append-only `[Runtime update]` delta tracking so
//! mid-session plugin or memory changes never invalidate prompt caches.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    memory::{MemoryItem, format_memory_block},
    plugin::{PluginRecord, SkillRecord, format_skills_block},
};

/// One chronological runtime update injected right before `before_message_id` in LLM history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextDelta {
    pub before_message_id: String,
    pub content: String,
}

/// Frozen session prefix (`[Long-term memory]`, `[Available skills]`) plus append-only deltas
/// recorded whenever plugins or memory rules change mid-session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextSnapshot {
    pub memory_block: Option<String>,
    pub skills_block: Option<String>,
    #[serde(default)]
    pub enabled_plugins: Vec<String>,
    #[serde(default)]
    pub memory_fingerprints: Vec<(String, String)>,
    #[serde(default)]
    pub deltas: Vec<ContextDelta>,
}

impl ContextSnapshot {
    /// Captures the initial frozen prefix at the start of a session (or after compaction).
    pub fn capture(rules: &[MemoryItem], plugins: &[PluginRecord], skills: &[SkillRecord]) -> Self {
        let mut enabled_plugins: Vec<String> = plugins
            .iter()
            .filter(|p| p.enabled)
            .map(|p| p.id.clone())
            .collect();
        enabled_plugins.sort();
        Self {
            memory_block: format_memory_block(rules),
            skills_block: format_skills_block(skills),
            enabled_plugins,
            memory_fingerprints: fingerprints(rules),
            deltas: Vec::new(),
        }
    }

    /// Compares current live plugins and memory rules against the last known state. If anything
    /// changed mid-session, appends a compact `[Runtime update]` delta anchored before
    /// `before_message_id` without mutating the frozen prefix, returning `true`.
    pub fn record_delta(
        &mut self,
        rules: &[MemoryItem],
        plugins: &[PluginRecord],
        before_message_id: &str,
    ) -> bool {
        let mut sections = Vec::new();

        // 1) Diff enabled plugins
        let old_plugins: BTreeSet<&str> = self.enabled_plugins.iter().map(String::as_str).collect();
        let enabled_now: BTreeMap<&str, &PluginRecord> = plugins
            .iter()
            .filter(|p| p.enabled)
            .map(|p| (p.id.as_str(), p))
            .collect();
        let new_plugins: BTreeSet<&str> = enabled_now.keys().copied().collect();

        for id in new_plugins.difference(&old_plugins) {
            if let Some(plugin) = enabled_now.get(id) {
                let tools = if plugin.tools.is_empty() {
                    "none".to_owned()
                } else {
                    plugin.tools.join(", ")
                };
                let skills = if plugin.skills.is_empty() {
                    "none".to_owned()
                } else {
                    plugin.skills.join(", ")
                };
                sections.push(format!(
                    "Plugin enabled: {} (tools: {}; skills: {}). Use plugin(describe/call) for tools and skills(load) for skills.",
                    plugin.id, tools, skills
                ));
            }
        }
        for id in old_plugins.difference(&new_plugins) {
            sections.push(format!(
                "Plugin disabled: {id} (its tools and skills are no longer available)."
            ));
        }

        // 2) Diff active memory rules (additions or updates)
        let old_mem: BTreeMap<&str, &str> = self
            .memory_fingerprints
            .iter()
            .map(|(id, ts)| (id.as_str(), ts.as_str()))
            .collect();
        let changed_rules: Vec<&MemoryItem> = rules
            .iter()
            .filter(|r| {
                let ts = r.updated_at.to_rfc3339();
                old_mem.get(r.id.as_str()).is_none_or(|prev| *prev != ts)
            })
            .collect();
        if !changed_rules.is_empty() {
            let mut block = String::from("Memory rules added/updated:");
            for item in changed_rules {
                block.push_str(&format!(
                    "\n- [{}] ({} · by {}) {}: {}",
                    item.id, item.kind, item.author, item.title, item.content
                ));
            }
            sections.push(block);
        }

        if sections.is_empty() {
            return false;
        }

        self.enabled_plugins = new_plugins.into_iter().map(str::to_owned).collect();
        self.memory_fingerprints = fingerprints(rules);
        self.deltas.push(ContextDelta {
            before_message_id: before_message_id.to_owned(),
            content: format!("[Runtime update]\n{}", sections.join("\n")),
        });
        true
    }
}

fn fingerprints(rules: &[MemoryItem]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = rules
        .iter()
        .map(|r| (r.id.clone(), r.updated_at.to_rfc3339()))
        .collect();
    out.sort();
    out
}
