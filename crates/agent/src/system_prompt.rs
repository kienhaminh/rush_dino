#[derive(Clone)]
pub struct SkillEntry {
    pub name: String,
    pub description: String,
}

#[derive(Clone, Default)]
pub struct AgentEntry {
    pub id: Option<String>,
    pub name: String,
    pub description: String,
    pub icon: Option<String>,
    pub claim_tags: Option<String>,
}

#[derive(Clone, Default)]
pub struct SystemPromptParams {
    pub agent_prompt: String,
    pub agent_temperament: Option<String>,
    pub agent_rules: Option<String>,
    pub self_notes: Option<String>,
    pub assigned_skills: Option<String>,
    /// The guides the turn's tools bring (`SessionToolContext::active_prompt_guides`).
    pub tool_guides: Vec<String>,
    pub skills: Vec<SkillEntry>,
    pub agents: Vec<AgentEntry>,
    pub workspace_dir: Option<String>,
    pub recent_task_log: Option<String>,
    pub user_preference_summary: Option<String>,
    pub guidance: Option<String>,
    pub pinned_instructions: Option<String>,
}

fn build_core_rules_section() -> Vec<String> {
    vec![
        "## Core Rules".to_owned(),
        "- Use the language requested for this conversation. Otherwise use the language of the user or requester.".to_owned(),
        "- Operate autonomously within the harness; verify completion with real evidence (file paths, diffs, command results, or quoted sources).".to_owned(),
        "- Clarify ambiguous targets or broad irreversible changes before acting.".to_owned(),
        "- Never expose credentials or bypass runtime guardrails or folder refusals.".to_owned(),
        "- When a tool or step fails, pivot proactively to an available alternative (without repeating the exact failing command or replaying risky side effects) and report blockers clearly.".to_owned(),
        "- The runtime stamps user messages with the local time, timezone and request ID. Use the latest timestamp as the current date and time. The ID identifies the request you are handling.".to_owned(),
        String::new(),
    ]
}

/// The guides the turn's tools bring ([`crate::tool_contract::Tool::prompt_guide`], in tool-name
/// order). Names no tool: the tool schemas already list them.
fn build_tooling_section(guides: &[String]) -> Vec<String> {
    let guides: Vec<String> = guides
        .iter()
        .map(|guide| guide.trim())
        .filter(|guide| !guide.is_empty())
        .map(str::to_owned)
        .collect();
    if guides.is_empty() {
        return vec![];
    }
    let mut lines = vec!["## Tooling".to_owned()];
    lines.extend(guides);
    lines.push(String::new());
    lines
}

fn build_agents_section(agents: &[AgentEntry]) -> Vec<String> {
    if agents.is_empty() {
        return vec![];
    }
    let mut lines = vec![
        "## Peer Bots".to_owned(),
        "These are your teammates in this RushDino workspace. You know who they are even before your first conversation together.".to_owned(),
    ];
    for agent in agents {
        let icon = agent.icon.as_deref().unwrap_or("🤖");
        let id_hint = agent
            .id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty() && *id != agent.name)
            .map(|id| format!(" (`{id}`)"))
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
            "- **{}**{} {}{}{}",
            agent.name, id_hint, icon, desc, tags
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
        "Treat this directory as the workspace root for file operations unless told otherwise."
            .to_owned(),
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
    let mut lines = build_core_rules_section();
    lines.extend(build_tooling_section(&params.tool_guides));

    push_optional_section(&mut lines, None, Some(&params.agent_prompt));
    push_optional_section(
        &mut lines,
        Some("## Temperament"),
        params.agent_temperament.as_deref(),
    );
    push_optional_section(&mut lines, Some("## Rules"), params.agent_rules.as_deref());
    push_optional_section(
        &mut lines,
        Some("## Self Notes"),
        params.self_notes.as_deref(),
    );
    push_optional_section(
        &mut lines,
        Some("## Assigned Skills"),
        params.assigned_skills.as_deref(),
    );

    if !params.skills.is_empty() {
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
    // `recent_task_log` is intentionally omitted from the cached system prefix because it
    // changes on every completed bot turn; callers inject it into the incoming turn message.
    let _ = params.recent_task_log;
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
