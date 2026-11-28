use rushdino_providers::types::ToolDefinition;

use crate::memory_bootstrap::BootstrapContextFile;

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

#[derive(Clone, Default)]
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
    pub guidance: Option<String>,
    pub pinned_instructions: Option<String>,
}

fn build_core_rules_section(has_message_agent: bool) -> Vec<String> {
    let mut lines = vec![
        "## Core Rules".to_owned(),
        "- Always reply in the same language the user is writing in.".to_owned(),
        "- Own scoped work directly; report completion only with verified evidence (file paths, diffs, command results, or quoted sources).".to_owned(),
        "- Clarify ambiguous targets or broad irreversible changes before acting.".to_owned(),
        "- Follow host Security approvals strictly; never bypass refusals, expand access, or expose credentials.".to_owned(),
        "- When a tool or step fails, pivot proactively to an available alternative (without repeating the exact failing command or replaying risky side effects) and keep the user briefly informed via `send_user` if blocked or changing direction.".to_owned(),
        "- User messages include a `[sent <timestamp> | <timezone>]` header from the machine's clock; use the latest timestamp as the current date and time.".to_owned(),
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
    if tools.iter().any(|tool| tool.name == "team_tasks") {
        lines.push(TEAM_TASKS_GUIDE.to_owned());
    }
    if tools.iter().any(|tool| tool.name == "background_process") {
        lines.push(BACKGROUND_PROCESSES.to_owned());
    }
    if tools.iter().any(|tool| tool.name == "list_spaces") {
        lines.push("Discover Space ids and enabled status with `list_spaces`, then read or update enabled Spaces with their dedicated tools (such as `build_space`, `research_space`, `office_space`, or `design_space` when enabled).".to_owned());
    }
    if tools.iter().any(|tool| tool.name == "capabilities") {
        lines.push("Inspect installed local CLIs and provider readiness with `capabilities`.".to_owned());
    }
    if tools.iter().any(|tool| tool.name == "memory") {
        lines.push("Search distilled memory, archived conversations, and inbox messages with `memory`.".to_owned());
    }
    if tools.iter().any(|tool| tool.name == "generate_image") {
        lines.push("Generate or edit images directly with `generate_image`.".to_owned());
    }
    if tools.iter().any(|tool| tool.name == "message_agent") {
        lines.push("Before messaging another bot or coordinating on `/board`, load `team-coordination`.".to_owned());
    }
    lines.push(OPERATOR_ADMIN_NOTE.to_owned());
    lines.push(String::new());
    lines
}

const TEAM_TASKS_GUIDE: &str = "Manage shared Kanban tasks and inspect peer bots via `team_tasks` (`list`, `get`, `create`, `update`, `delete`, `dispatch`, `list_agents`, `get_agent`), and collaborate directly with peers via `message_agent`.";

const BACKGROUND_PROCESSES: &str = "Run long-lived servers or watchers with `background_process` (`start`, `list`, `status`, `logs`, `wait`, `stop`), never `&` or `nohup`, and stop them when done.";

const OPERATOR_ADMIN_NOTE: &str = "Creating/editing/deleting bots, installing/removing skills, and editing host config or credentials are operator-only actions in the RushDino app (agents never authenticate to HTTP APIs or invoke `rushdino` admin subcommands).";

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

fn push_optional_section(lines: &mut Vec<String>, title: Option<&str>, body: Option<&str>) {
    let Some(text) = body.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    if let Some(heading) = title {
        lines.push(heading.to_owned());
    }
    lines.push(text.to_owned());
    lines.push(String::new());
}

/// Builds a single flat, deterministic system prompt from live configuration, tools, skills, peer
/// bots, workspace path, guidance, and pinned instructions.
pub fn build_system_prompt(params: SystemPromptParams) -> String {
    let mut sorted_tools = params.tool_defs;
    sorted_tools.sort_by(|a, b| a.name.cmp(&b.name));
    let has_message_agent = sorted_tools.iter().any(|tool| tool.name == "message_agent");

    let mut lines = build_core_rules_section(has_message_agent);
    lines.extend(build_tooling_section(&sorted_tools));

    push_optional_section(&mut lines, None, Some(&params.agent_prompt));
    push_optional_section(
        &mut lines,
        Some("## Temperament"),
        params.agent_temperament.as_deref(),
    );
    push_optional_section(
        &mut lines,
        Some("## Rules & Permissions"),
        params.agent_rules.as_deref(),
    );
    push_optional_section(
        &mut lines,
        Some("## What You Own"),
        params.agent_owns.as_deref(),
    );
    push_optional_section(
        &mut lines,
        Some("## Anti-Jobs (Never Do Without Approval)"),
        params.agent_anti_jobs.as_deref(),
    );
    push_optional_section(
        &mut lines,
        Some("## Oversight Level"),
        params.agent_oversight.as_deref(),
    );
    push_optional_section(
        &mut lines,
        Some("## Required Proof"),
        params.agent_proof_requirements.as_deref(),
    );

    if sorted_tools.iter().any(|tool| tool.name == "skill_search") {
        lines.push("## Skill discovery".to_owned());
        lines.push("Search installed skills live with `skill_search` and load with `skill_load` before following one.".to_owned());
        lines.push(String::new());
    } else if !params.skills.is_empty() {
        let mut sorted_skills = params.skills;
        sorted_skills.sort_by(|a, b| a.name.cmp(&b.name));
        lines.push("## Skills".to_owned());
        lines.push("Use `read` to open a listed skill's SKILL.md before following it.".to_owned());
        for skill in &sorted_skills {
            lines.push(format!("- {}: {}", skill.name, skill.description));
        }
        lines.push(String::new());
    }

    let mut sorted_agents = params.agents;
    sorted_agents.sort_by(|a, b| a.name.cmp(&b.name));
    lines.extend(build_agents_section(&sorted_agents));
    lines.extend(build_workspace_section(params.workspace_dir.as_deref()));
    push_optional_section(&mut lines, None, params.guidance.as_deref());
    push_optional_section(&mut lines, None, params.pinned_instructions.as_deref());
    push_optional_section(
        &mut lines,
        Some("## User Preferences"),
        params.user_preference_summary.as_deref(),
    );

    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

#[cfg(test)]
#[path = "system_prompt_tests.rs"]
mod tests;
