use super::*;

fn make_params() -> SystemPromptParams {
    SystemPromptParams {
        agent_prompt: "You are Dino.".to_owned(),
        agent_rules: Some("Follow peer rules.".to_owned()),
        tool_guides: vec!["Guide from a tool.".to_owned()],
        workspace_dir: Some("/home/user/.rushdino".to_owned()),
        ..Default::default()
    }
}

#[test]
fn the_prompt_carries_only_what_the_tools_and_the_bot_bring() {
    let prompt = build_system_prompt(make_params());
    assert!(prompt.contains("Guide from a tool."), "{prompt}");
    assert!(prompt.contains("Follow peer rules."), "{prompt}");
    assert!(
        !prompt.contains("Tool name index"),
        "the tool schemas already list every tool"
    );
    assert!(
        !prompt.contains("operator-only"),
        "the server enforces operator-only actions; the prompt does not list them"
    );
    assert!(!prompt.contains("team-coordination"));
    assert!(
        !prompt.contains("Use tool_search"),
        "Main receives every schema"
    );
}

#[test]
fn the_tooling_section_lists_the_guides_the_tools_bring() {
    let guides = vec![
        "Guide from bash.".to_owned(),
        " ".to_owned(),
        "Guide from update_plan.".to_owned(),
    ];
    let section = build_tooling_section(&guides).join("\n");
    let bash = section.find("Guide from bash.").unwrap();
    let plan = section.find("Guide from update_plan.").unwrap();
    assert!(bash < plan, "{section}");
    // Without guides there is no section: the builder adds nothing about any tool.
    assert!(build_tooling_section(&[]).is_empty());
    assert!(build_tooling_section(&[" ".to_owned()]).is_empty());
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
fn build_system_prompt_is_deterministic_and_sorts_skills_and_agents() {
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
    first.guidance = Some("## Learned guidance\n- Check inputs.".to_owned());
    first.pinned_instructions = Some("## Pinned instructions\nKeep it brief.".to_owned());
    first.user_preference_summary = Some("Prefers concise responses.".to_owned());

    let mut reversed = first.clone();
    reversed.skills.reverse();

    let prompt_a = build_system_prompt(first);
    let prompt_b = build_system_prompt(reversed);
    assert_eq!(prompt_a, prompt_b);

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
