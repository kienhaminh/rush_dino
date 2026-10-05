use super::{build_runtime_skills, build_runtime_tool_sections, AgentSkillRecord, AgentToolRecord};

#[test]
fn runtime_tool_sections_report_effective_tools_and_unavailable_configuration() {
    let sections = build_runtime_tool_sections(
        vec![
            AgentToolRecord {
                id: "read".to_owned(),
                label: "read".to_owned(),
                description: "Read files".to_owned(),
                enabled: true,
                source: "core".to_owned(),
            },
            AgentToolRecord {
                id: "write".to_owned(),
                label: "write".to_owned(),
                description: "Write files".to_owned(),
                enabled: true,
                source: "core".to_owned(),
            },
            AgentToolRecord {
                id: "bash".to_owned(),
                label: "bash".to_owned(),
                description: "Run commands".to_owned(),
                enabled: false,
                source: "core".to_owned(),
            },
            AgentToolRecord {
                id: "delegate".to_owned(),
                label: "delegate".to_owned(),
                description: "Delegate work".to_owned(),
                enabled: true,
                source: "core".to_owned(),
            },
            AgentToolRecord {
                id: "message".to_owned(),
                label: "message".to_owned(),
                description: "Present a message".to_owned(),
                enabled: true,
                source: "core".to_owned(),
            },
            AgentToolRecord {
                id: "spawn_agents".to_owned(),
                label: "spawn_agents".to_owned(),
                description: "Create a teammate".to_owned(),
                enabled: false,
                source: "core".to_owned(),
            },
            AgentToolRecord {
                id: "agent_team".to_owned(),
                label: "agent_team".to_owned(),
                description: "Manage teammates".to_owned(),
                enabled: false,
                source: "core".to_owned(),
            },
            AgentToolRecord {
                id: "agent_inbox".to_owned(),
                label: "agent_inbox".to_owned(),
                description: "Inbox messaging".to_owned(),
                enabled: true,
                source: "core".to_owned(),
            },
            AgentToolRecord {
                id: "tool_search".to_owned(),
                label: "tool_search".to_owned(),
                description: "Discover tools".to_owned(),
                enabled: true,
                source: "runtime".to_owned(),
            },
        ],
        Some("read, agent_inbox, bash, spawn_agents, agent_team, missing_tool"),
    );

    let tools = sections
        .into_iter()
        .flat_map(|section| section.tools.into_iter())
        .map(|tool| (tool.id, tool.enabled))
        .collect::<std::collections::HashMap<_, _>>();

    assert_eq!(tools.get("read"), Some(&true));
    assert_eq!(tools.get("write"), Some(&false));
    assert_eq!(tools.get("bash"), Some(&false));
    assert_eq!(tools.get("delegate"), Some(&true));
    assert_eq!(tools.get("message"), Some(&true));
    assert_eq!(tools.get("spawn_agents"), Some(&false));
    assert_eq!(tools.get("agent_team"), Some(&false));
    assert_eq!(tools.get("agent_inbox"), Some(&true));
    assert_eq!(tools.get("tool_search"), Some(&true));
    assert_eq!(tools.get("missing_tool"), Some(&false));
}

#[test]
fn unrestricted_runtime_tool_sections_include_all_available_tools() {
    let sections = build_runtime_tool_sections(
        vec![
            AgentToolRecord {
                id: "read".to_owned(),
                label: "read".to_owned(),
                description: "Read files".to_owned(),
                enabled: true,
                source: "core".to_owned(),
            },
            AgentToolRecord {
                id: "disabled".to_owned(),
                label: "disabled".to_owned(),
                description: "Globally disabled".to_owned(),
                enabled: false,
                source: "core".to_owned(),
            },
            AgentToolRecord {
                id: "tool_search".to_owned(),
                label: "tool_search".to_owned(),
                description: "Discover tools".to_owned(),
                enabled: false,
                source: "runtime".to_owned(),
            },
        ],
        None,
    );

    let tools = sections
        .into_iter()
        .flat_map(|section| section.tools.into_iter())
        .map(|tool| (tool.id, tool.enabled))
        .collect::<std::collections::HashMap<_, _>>();

    assert_eq!(tools.get("read"), Some(&true));
    assert_eq!(tools.get("disabled"), Some(&false));
    assert_eq!(tools.get("tool_search"), Some(&false));
}

#[test]
fn runtime_tool_sections_apply_base_tools_to_empty_configuration() {
    let sections = build_runtime_tool_sections(
        ["read", "delegate", "message", "tool_search"]
            .into_iter()
            .map(|id| AgentToolRecord {
                id: id.to_owned(),
                label: id.to_owned(),
                description: String::new(),
                enabled: true,
                source: "core".to_owned(),
            })
            .collect(),
        Some(""),
    );

    let tools = sections
        .into_iter()
        .flat_map(|section| section.tools.into_iter())
        .map(|tool| (tool.id, tool.enabled))
        .collect::<std::collections::HashMap<_, _>>();

    assert_eq!(tools.get("read"), Some(&false));
    assert_eq!(tools.get("delegate"), Some(&true));
    assert_eq!(tools.get("message"), Some(&true));
    assert_eq!(tools.get("tool_search"), Some(&true));
}

#[test]
fn runtime_skills_only_include_configured_agent_skills() {
    let skills = build_runtime_skills(
        vec![
            AgentSkillRecord {
                name: "skill-creator".to_owned(),
                description: "Create skills".to_owned(),
                group: "built-in".to_owned(),
                source: "builtin".to_owned(),
                enabled: true,
            },
            AgentSkillRecord {
                name: "oracle".to_owned(),
                description: "Research helper".to_owned(),
                group: "workspace".to_owned(),
                source: "workspace".to_owned(),
                enabled: true,
            },
        ],
        Some("oracle"),
    );

    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].name, "oracle");
}
