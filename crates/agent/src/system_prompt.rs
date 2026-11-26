use rushdino_providers::types::ToolDefinition;
use serde::{Deserialize, Serialize};

use crate::memory_bootstrap::BootstrapContextFile;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PromptLayers {
    pub l1_static: String,
    pub l2_slow: String,
    pub l3_fast: String,
    /// Guidance approved from dreams when the Epoch froze (ADR 0035).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub guidance: String,
    /// The user's pinned instructions when the Epoch froze.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pinned_instructions: String,
}

impl PromptLayers {
    pub fn as_vec(&self) -> Vec<String> {
        let mut layers = Vec::new();
        if !self.l1_static.trim().is_empty() {
            layers.push(self.l1_static.clone());
        }
        if !self.l2_slow.trim().is_empty() {
            layers.push(self.l2_slow.clone());
        }
        if !self.guidance.trim().is_empty() {
            layers.push(self.guidance.clone());
        }
        if !self.l3_fast.trim().is_empty() {
            layers.push(self.l3_fast.clone());
        }
        if !self.pinned_instructions.trim().is_empty() {
            layers.push(self.pinned_instructions.clone());
        }
        layers
    }

    pub fn full_prompt(&self) -> String {
        self.as_vec().join("\n\n")
    }

    /// `(name, entry line)` of each skill listed under `## Skills` in L2.
    pub fn skill_index(&self) -> Vec<(String, String)> {
        let Some(start) = self.l2_slow.find("## Skills\n") else {
            return Vec::new();
        };
        self.l2_slow[start..]
            .lines()
            .skip(1)
            .take_while(|line| !line.is_empty() && !line.starts_with('#'))
            .filter_map(|line| {
                let name = line.strip_prefix("- ")?.split(": ").next()?;
                Some((name.to_owned(), line.to_owned()))
            })
            .collect()
    }
}

#[derive(Clone)]
pub struct SkillEntry {
    pub name: String,
    pub description: String,
}

#[derive(Clone)]
pub struct AgentEntry {
    pub name: String,
    pub description: String,
    pub icon: Option<String>,
    pub claim_tags: Option<String>,
    pub owns: Option<String>,
    pub oversight: Option<String>,
}

#[derive(Clone)]
pub struct SystemPromptParams {
    pub agent_prompt: String,
    pub agent_temperament: Option<String>,
    pub agent_rules: Option<String>,
    pub agent_owns: Option<String>,
    pub agent_anti_jobs: Option<String>,
    pub agent_oversight: Option<String>,
    pub agent_proof_requirements: Option<String>,
    pub tool_defs: Vec<ToolDefinition>,
    pub skills: Vec<SkillEntry>,
    pub agents: Vec<AgentEntry>,
    pub ctx_files: Vec<BootstrapContextFile>,
    pub truncation_warnings: Vec<String>,
    pub workspace_dir: Option<String>,
    pub user_preference_summary: Option<String>,
}

fn build_core_rules_section(has_message_agent: bool) -> Vec<String> {
    let mut lines = vec![
        "## Core Rules".to_owned(),
        "- Always reply in the same language the user is writing in.".to_owned(),
        "- Own scoped work directly; report completion only with verified evidence (file paths, diffs, command results, or quoted sources).".to_owned(),
        "- Clarify ambiguous targets or broad irreversible changes before acting.".to_owned(),
        "- Follow host Security approvals strictly; never bypass refusals, expand access, or expose credentials.".to_owned(),
    ];
    if has_message_agent {
        lines.push(
            "- Coordinate specialist bots via `message_agent` with clear boundaries and expected proof, then synthesize results into one clear answer.".to_owned(),
        );
    }
    lines.push(String::new());
    lines
}

// Expects `tools` to be pre-sorted by name (caller's responsibility).
fn build_tooling_section(tools: &[ToolDefinition]) -> Vec<String> {
    if tools.is_empty() {
        return vec![];
    }
    let mut lines = vec!["## Tooling".to_owned()];
    if tools.iter().any(|tool| tool.name == "send_user") {
        lines.push(
            "Use `send_user` for progress updates and answers; plain text alongside tool calls is internal.".to_owned(),
        );
    } else if tools.iter().any(|tool| tool.name == "message") {
        lines.push(
            "When a request needs tools, open with one short sentence before your first tool call so the user hears back right away.".to_owned(),
        );
    }
    lines.push(format!(
        "Tool name index: {}",
        tools
            .iter()
            .map(|tool| tool.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    for tool in tools.iter().filter(|tool| {
        matches!(
            tool.name.as_str(),
            "message" | "request_user_input" | "send_user" | "skill_search"
        )
    }) {
        lines.push(format!("- {}: {}", tool.name, tool.description));
    }
    if tools.iter().any(|tool| tool.name == "bash") {
        lines.push(RUSHDINO_CLI.to_owned());
    }
    if tools.iter().any(|tool| tool.name == "bash")
        && tools
            .iter()
            .any(|tool| tool.name == "edit" || tool.name == "write")
    {
        lines.push(BACKGROUND_PROCESSES.to_owned());
    }
    if tools.iter().any(|tool| tool.name == "message_agent") {
        lines.push("Before messaging another bot or updating peer rules, load `team-coordination`.".to_owned());
    }
    lines.push(String::new());
    lines
}

const RUSHDINO_CLI: &str = "Manage RushDino via `rushdino` in `bash` (`rushdino catalog list --json` for commands, `rushdino image generate` with `timeoutSeconds >= 200`); `accepted` is pending and `unknown` needs reconciliation.";

/// Long-running commands (ADR 0060).
const BACKGROUND_PROCESSES: &str = "Run long-lived servers or watchers with `rushdino process start --name <name> -- <command>`, never `&` or `nohup`, and stop them when done.";

fn build_agents_section(agents: &[AgentEntry]) -> Vec<String> {
    if agents.is_empty() {
        return vec![];
    }
    let mut lines = vec!["## Peer Bots".to_owned()];
    for agent in agents {
        let icon = agent.icon.as_deref().unwrap_or("🤖");
        let oversight = agent
            .oversight
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(|value| format!(" [{value}]"))
            .unwrap_or_default();
        let owns = agent
            .owns
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(|value| format!(" | owns: {value}"))
            .unwrap_or_default();
        let tags = agent
            .claim_tags
            .as_deref()
            .filter(|tags| !tags.trim().is_empty())
            .map(|tags| format!(" ({tags})"))
            .unwrap_or_default();
        let desc = if agent.description.trim().is_empty() {
            String::new()
        } else {
            format!(" — {}", agent.description.trim())
        };
        lines.push(format!(
            "- **{}** {}{}{}{}{}",
            agent.name, icon, oversight, desc, owns, tags
        ));
    }
    lines.push(String::new());
    lines
}

fn build_workspace_section(workspace_dir: Option<&str>) -> Vec<String> {
    let Some(dir) = workspace_dir else {
        return vec![];
    };
    vec![
        "## Workspace".to_owned(),
        format!("Working directory: {dir}"),
        "Treat this directory as the workspace root for file operations unless told otherwise.".to_owned(),
        String::new(),
    ]
}

pub fn build_prompt_layers(params: SystemPromptParams) -> PromptLayers {
    // L1 static: minimal immutable harness shared for prompt caching.
    let mut sorted_tools = params.tool_defs.clone();
    sorted_tools.sort_by(|a, b| a.name.cmp(&b.name));
    let has_message_agent = sorted_tools.iter().any(|tool| tool.name == "message_agent");

    let mut l1_lines = build_core_rules_section(has_message_agent);
    l1_lines.extend(build_tooling_section(&sorted_tools));
    while l1_lines.last().is_some_and(|l| l.is_empty()) {
        l1_lines.pop();
    }
    let l1_static = l1_lines.join("\n");

    // L2 slow: bot identity/rules from SQLite `bots`, skills, workspace, and peer bots.
    let mut l2_lines = Vec::new();
    let agent_prompt = params.agent_prompt.trim();
    if !agent_prompt.is_empty() {
        l2_lines.push(agent_prompt.to_owned());
        l2_lines.push(String::new());
    }
    if let Some(temperament) = params
        .agent_temperament
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        l2_lines.push("## Temperament".to_owned());
        l2_lines.push(temperament.to_owned());
        l2_lines.push(String::new());
    }
    if let Some(rules) = params
        .agent_rules
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        l2_lines.push("## Rules & Permissions".to_owned());
        l2_lines.push(rules.to_owned());
        l2_lines.push(String::new());
    }
    if let Some(owns) = params
        .agent_owns
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        l2_lines.push("## What You Own".to_owned());
        l2_lines.push(owns.to_owned());
        l2_lines.push(String::new());
    }
    if let Some(anti_jobs) = params
        .agent_anti_jobs
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        l2_lines.push("## Anti-Jobs (Never Do Without Approval)".to_owned());
        l2_lines.push(anti_jobs.to_owned());
        l2_lines.push(String::new());
    }
    if let Some(oversight) = params
        .agent_oversight
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        l2_lines.push("## Oversight Level".to_owned());
        l2_lines.push(oversight.to_owned());
        l2_lines.push(String::new());
    }
    if let Some(proof) = params
        .agent_proof_requirements
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        l2_lines.push("## Required Proof".to_owned());
        l2_lines.push(proof.to_owned());
        l2_lines.push(String::new());
    }
    if sorted_tools.iter().any(|tool| tool.name == "skill_search") {
        l2_lines.push("## Skill discovery".to_owned());
        l2_lines.push("Search installed skills live with `skill_search` and load with `skill_load` before following one.".to_owned());
        l2_lines.push(String::new());
    } else if !params.skills.is_empty() {
        let mut sorted_skills = params.skills.clone();
        sorted_skills.sort_by(|a, b| a.name.cmp(&b.name));
        l2_lines.push("## Skills".to_owned());
        l2_lines.push("Use `read` to open a listed skill's SKILL.md before following it.".to_owned());
        for skill in &sorted_skills {
            l2_lines.push(format!("- {}: {}", skill.name, skill.description));
        }
        l2_lines.push(String::new());
    }
    let mut sorted_agents = params.agents.clone();
    sorted_agents.sort_by(|a, b| a.name.cmp(&b.name));
    l2_lines.extend(build_agents_section(&sorted_agents));
    l2_lines.extend(build_workspace_section(params.workspace_dir.as_deref()));
    while l2_lines.last().is_some_and(|l| l.is_empty()) {
        l2_lines.pop();
    }
    let l2_slow = l2_lines.join("\n");

    // L3 fast: kept empty in production; retained only for layer struct compatibility.
    let mut l3_lines = Vec::new();
    if let Some(user_pref) = params
        .user_preference_summary
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        l3_lines.push("## User Preferences".to_owned());
        l3_lines.push(user_pref.to_owned());
    }
    let l3_fast = l3_lines.join("\n");

    PromptLayers {
        l1_static,
        l2_slow,
        l3_fast,
        guidance: String::new(),
        pinned_instructions: String::new(),
    }
}

#[cfg(test)]
#[path = "system_prompt_tests.rs"]
mod tests;
