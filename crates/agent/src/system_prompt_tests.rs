use rushdino_providers::types::ToolDefinition;

use super::*;

fn make_params() -> SystemPromptParams {
    SystemPromptParams {
        agent_prompt: "You are Dino.".to_owned(),
        agent_rules: Some("Follow peer rules.".to_owned()),
        tool_defs: vec![ToolDefinition {
            name: "web_search".to_owned(),
            description: "Search the web".to_owned(),
            parameters: serde_json::Value::Null,
        }],
        workspace_dir: Some("/home/user/.rushdino".to_owned()),
        ..Default::default()
    }
}

#[test]
fn a_session_that_loads_skills_gets_pointers_not_the_guidance() {
    let tool = |name: &str| ToolDefinition {
        name: name.into(),
        description: format!("{name} tool"),
        parameters: serde_json::Value::Null,
    };
    let mut params = make_params();
    params.tool_defs = ["skill_search", "bash", "message_agent"].map(tool).to_vec();
    let prompt = build_system_prompt(params);
    assert!(!prompt.contains("team-coordination"));
    assert!(prompt.contains(OPERATOR_ADMIN_NOTE));
    assert!(prompt.contains("create_agent"));
    assert!(prompt.contains("update_agent"));
    assert!(prompt.contains("deleting bots"));
    assert!(prompt.contains("Follow peer rules."));
    assert!(
        !prompt.contains("Use tool_search"),
        "Main receives every schema"
    );
}

#[test]
fn the_tooling_section_lists_the_guides_the_tools_bring() {
    let tools = ["bash", "update_plan"]
        .map(|name| ToolDefinition {
            name: name.into(),
            description: String::new(),
            parameters: serde_json::Value::Null,
        })
        .to_vec();
    let guides = vec![
        "Guide from bash.".to_owned(),
        " ".to_owned(),
        "Guide from update_plan.".to_owned(),
    ];
    let section = build_tooling_section(&tools, &guides).join("\n");
    assert!(
        section.contains("Tool name index: bash, update_plan"),
        "{section}"
    );
    let bash = section.find("Guide from bash.").unwrap();
    let plan = section.find("Guide from update_plan.").unwrap();
    assert!(bash < plan, "{section}");
    // Without guides the builder adds nothing about any tool: the text comes from the tools.
    let bare = build_tooling_section(&tools, &[]).join("\n");
    assert!(!bare.contains("git reset"), "{bare}");
    assert!(!bare.contains("2 to 6"), "{bare}");
    assert!(build_tooling_section(&[], &guides).is_empty());
}

#[test]
fn workspace_dir_is_named_in_the_prompt() {
    let mut params = make_params();
    params.workspace_dir = Some("/rd/home".to_owned());
    let prompt = build_system_prompt(params);
    assert!(prompt.contains("/rd/home"));
}

#[test]
fn includes_agents_section_when_agents_present() {
    let mut params = make_params();
    params.agents = vec![
        AgentEntry {
            id: None,
            name: "researcher".to_owned(),
            description: "Research specialist".to_owned(),
            icon: Some("📚".to_owned()),
            claim_tags: Some("Research".to_owned()),
        },
        AgentEntry {
            id: None,
            name: "software-engineer".to_owned(),
            description: "Software engineer".to_owned(),
            icon: None,
            claim_tags: None,
        },
        AgentEntry {
            id: Some("build-lead".to_owned()),
            name: "Build Lead".to_owned(),
            description: "Leads build planning".to_owned(),
            icon: Some("🧭".to_owned()),
            claim_tags: Some("build,planning".to_owned()),
        },
    ];
    let prompt = build_system_prompt(params);
    assert!(prompt.contains("## Peer Bots"));
    assert!(prompt.contains("researcher"));
    assert!(prompt.contains("Research specialist"));
    assert!(prompt.contains("(Research)"));
    assert!(prompt.contains("📚"));
    assert!(prompt.contains("software-engineer"));
    assert!(prompt.contains("🤖"));
    assert!(
        prompt.contains("**Build Lead** (`build-lead`) 🧭 — Leads build planning (build,planning)")
    );
    assert!(!prompt.contains("[Space"));
    assert!(!prompt.contains("## Oversight Level"));
}

#[test]
fn build_system_prompt_is_deterministic_and_sorts_tools_skills_and_agents() {
    let mut first = make_params();
    first.skills = vec![
        SkillEntry {
            name: "b-skill".to_owned(),
            description: "Skill B".to_owned(),
        },
        SkillEntry {
            name: "a-skill".to_owned(),
            description: "Skill A".to_owned(),
        },
    ];
    first.tool_defs = vec![
        ToolDefinition {
            name: "z_tool".to_owned(),
            description: "Tool Z".to_owned(),
            parameters: serde_json::Value::Null,
        },
        ToolDefinition {
            name: "a_tool".to_owned(),
            description: "Tool A".to_owned(),
            parameters: serde_json::Value::Null,
        },
    ];
    first.guidance = Some("## Learned guidance\n- Check inputs.".to_owned());
    first.pinned_instructions = Some("## Pinned instructions\nKeep it brief.".to_owned());
    first.user_preference_summary = Some("Prefers concise responses.".to_owned());

    let mut reversed = first.clone();
    reversed.skills.reverse();
    reversed.tool_defs.reverse();

    let prompt_a = build_system_prompt(first);
    let prompt_b = build_system_prompt(reversed);
    assert_eq!(prompt_a, prompt_b);

    let a_pos = prompt_a.find("a_tool").unwrap();
    let z_pos = prompt_a.find("z_tool").unwrap();
    assert!(a_pos < z_pos);

    let a_skill_pos = prompt_a.find("a-skill").unwrap();
    let b_skill_pos = prompt_a.find("b-skill").unwrap();
    assert!(a_skill_pos < b_skill_pos);

    assert!(prompt_a.contains("## Learned guidance"));
    assert!(prompt_a.contains("## Pinned instructions"));
    assert!(prompt_a.contains("## User Preferences"));
    assert!(prompt_a.contains("Prefers concise responses."));
}

#[test]
fn recent_task_log_does_not_mutate_static_system_prompt_prefix() {
    let mut first = make_params();
    first.recent_task_log = Some("- 2026-06-01T10:00:00Z · Task: a → Outcome: done".to_owned());

    let mut second = make_params();
    second.recent_task_log = Some("- 2026-06-01T10:05:00Z · Task: b → Outcome: ok".to_owned());

    let prompt_a = build_system_prompt(first);
    let prompt_b = build_system_prompt(second);
    assert_eq!(prompt_a, prompt_b);
    assert!(!prompt_a.contains("## Recent Task Log"));
}
