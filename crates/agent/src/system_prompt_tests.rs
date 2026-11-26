use rushdino_providers::types::ToolDefinition;

use super::*;

fn make_params() -> SystemPromptParams {
    SystemPromptParams {
        agent_prompt: "You are Dino.".to_owned(),
        agent_temperament: None,
        agent_rules: Some("Follow peer rules.".to_owned()),
        agent_owns: None,
        agent_anti_jobs: None,
        agent_oversight: None,
        agent_proof_requirements: None,
        tool_defs: vec![ToolDefinition {
            name: "web_search".to_owned(),
            description: "Search the web".to_owned(),
            parameters: serde_json::Value::Null,
        }],
        skills: vec![],
        agents: vec![],
        ctx_files: vec![],
        truncation_warnings: vec![],
        workspace_dir: Some("/home/user/.rushdino".to_owned()),
        user_preference_summary: None,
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
    let prompt = build_prompt_layers(params).full_prompt();
    assert!(prompt.contains("load `team-coordination`"));
    assert!(prompt.contains(RUSHDINO_CLI));
    assert!(prompt.contains("Follow peer rules."));
    assert!(
        !prompt.contains("Use tool_search"),
        "Main receives every schema"
    );
}

#[test]
fn workspace_dir_is_named_in_the_prompt() {
    let mut params = make_params();
    params.workspace_dir = Some("/rd/home".to_owned());
    let prompt = build_prompt_layers(params).full_prompt();
    assert!(prompt.contains("/rd/home"));
}

#[test]
fn includes_agents_section_when_agents_present() {
    let mut params = make_params();
    params.agents = vec![
        AgentEntry {
            name: "researcher".to_owned(),
            description: "Research specialist".to_owned(),
            icon: Some("📚".to_owned()),
            claim_tags: Some("Research".to_owned()),
            owns: Some("Source-backed research briefs".to_owned()),
            oversight: Some("hand_over".to_owned()),
        },
        AgentEntry {
            name: "software-engineer".to_owned(),
            description: "Software engineer".to_owned(),
            icon: None,
            claim_tags: None,
            owns: None,
            oversight: None,
        },
    ];
    let prompt = build_prompt_layers(params).full_prompt();
    assert!(prompt.contains("## Peer Bots"));
    assert!(prompt.contains("researcher"));
    assert!(prompt.contains("Research specialist"));
    assert!(prompt.contains("[hand_over]"));
    assert!(prompt.contains("owns: Source-backed research briefs"));
    assert!(prompt.contains("📚"));
    assert!(prompt.contains("software-engineer"));
    assert!(prompt.contains("🤖")); // fallback for icon: None
}

#[test]
fn editing_agent_prompt_preserves_l1_static_and_updates_l2_slow() {
    let mut first = make_params();
    first.agent_prompt = "Original SOUL.md content".to_owned();
    let mut second = make_params();
    second.agent_prompt = "Edited SOUL.md content".to_owned();

    let layers_a = build_prompt_layers(first);
    let layers_b = build_prompt_layers(second);

    assert_eq!(layers_a.l1_static, layers_b.l1_static);
    assert_ne!(layers_a.l2_slow, layers_b.l2_slow);
    assert!(layers_b.l2_slow.contains("Edited SOUL.md content"));
    assert!(!layers_b.l1_static.contains("Edited SOUL.md content"));
}

#[test]
fn build_prompt_layers_orders_and_isolates_layers() {
    let mut params = make_params();
    params.skills = vec![
        SkillEntry {
            name: "b-skill".to_owned(),
            description: "Skill B".to_owned(),
        },
        SkillEntry {
            name: "a-skill".to_owned(),
            description: "Skill A".to_owned(),
        },
    ];
    params.tool_defs = vec![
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
    params.user_preference_summary = Some("Prefers concise responses.".to_owned());

    let layers = build_prompt_layers(params);
    // L1 static contains tools sorted by name
    assert!(layers.l1_static.contains("a_tool"));
    assert!(layers.l1_static.contains("z_tool"));
    let a_pos = layers.l1_static.find("a_tool").unwrap();
    let z_pos = layers.l1_static.find("z_tool").unwrap();
    assert!(a_pos < z_pos);

    // L2 slow contains skills sorted by name
    assert!(layers.l2_slow.contains("a-skill"));
    assert!(layers.l2_slow.contains("b-skill"));
    let a_skill_pos = layers.l2_slow.find("a-skill").unwrap();
    let b_skill_pos = layers.l2_slow.find("b-skill").unwrap();
    assert!(a_skill_pos < b_skill_pos);

    // L3 fast contains user preference summary
    assert!(layers.l3_fast.contains("## User Preferences"));
    assert!(layers.l3_fast.contains("Prefers concise responses."));
    assert!(!layers.l1_static.contains("Prefers concise responses."));
    assert!(!layers.l2_slow.contains("Prefers concise responses."));
}
