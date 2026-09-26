use std::{fs::read_dir, io::Write};

use uuid::Uuid;

use super::*;

fn temp_dir() -> PathBuf {
    std::env::temp_dir().join(Uuid::new_v4().to_string())
}

fn sample_template(name: &str) -> AgentTemplate {
    AgentTemplate {
        name: name.to_owned(),
        description: "A test agent".to_owned(),
        system_prompt: "You are a helpful assistant.".to_owned(),
        icon: None,
        tools: None,
        skills: None,
        color: None,
        model: None,
        inbox_enabled: false,
        claim_tags: None,
        sandbox_policy: None,
    }
}

#[test]
fn get_returns_none_for_missing_file() {
    let dir = temp_dir();
    fs::create_dir_all(&dir).unwrap();
    let manager = AgentManager::new(dir.clone());

    assert!(manager.get("nonexistent").is_none());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn save_and_get_round_trip() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());
    let template = sample_template("my-agent");

    manager.save(&template).expect("save should succeed");

    let loaded = manager.get("my-agent").expect("template should be found");
    assert_eq!(loaded, template);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn list_returns_all_valid_agents() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());
    let template = sample_template("list-agent");

    manager.save(&template).expect("save should succeed");

    let templates = manager.list();
    assert_eq!(templates.len(), 1);
    assert_eq!(templates[0], template);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn list_skips_invalid_toml() {
    let dir = temp_dir();
    fs::create_dir_all(&dir).unwrap();
    let bad_path = dir.join("bad.toml");
    let mut file = fs::File::create(&bad_path).unwrap();
    file.write_all(b"not valid toml ][").unwrap();

    let manager = AgentManager::new(dir.clone());
    let templates = manager.list();
    assert!(templates.is_empty());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn delete_removes_template_and_workspace() {
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());
    let template = sample_template("delete-me");

    manager.save(&template).expect("save should succeed");
    fs::create_dir_all(dir.join("delete-me")).unwrap();
    fs::write(dir.join("delete-me").join("AGENTS.md"), "hello").unwrap();

    manager.delete("delete-me").expect("delete should succeed");

    assert!(!dir.join("delete-me.md").exists());
    assert!(!dir.join("delete-me.toml").exists());
    assert!(!dir.join("delete-me").exists());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn markdown_parse_save_and_get_round_trips() {
    let content =
        "---\nname: test-agent\ndescription: A test\nicon: 🤖\n---\n\nYou are a test agent.";
    let template = parse_agent_markdown(content).expect("should parse");
    assert_eq!(template.name, "test-agent");
    assert_eq!(template.description, "A test");
    assert_eq!(template.icon.as_deref(), Some("🤖"));
    assert_eq!(template.system_prompt, "You are a test agent.");

    let content =
        "---\nname: ml-agent\ndescription: ML specialist\nmodel: gpt-4o\n---\n\nYou are an ML agent.";
    let template = parse_agent_markdown(content).expect("should parse");
    assert_eq!(template.model.as_deref(), Some("gpt-4o"));
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());
    manager.save(&template).expect("save should succeed");
    let loaded = manager.get("ml-agent").expect("should load");
    assert_eq!(loaded.model.as_deref(), Some("gpt-4o"));
    let _ = fs::remove_dir_all(&dir);

    let content = "---\nname: basic\ndescription: Basic agent\n---\n\nHello.";
    let template = parse_agent_markdown(content).expect("should parse");
    assert!(template.model.is_none());

    let content = "---\nname: planner\ndescription: Plans work\ntools: read, agent_inbox\nskills: skill-creator\n---\n\nPlan carefully.";
    let template = parse_agent_markdown(content).expect("should parse");
    assert_eq!(template.skills.as_deref(), Some("skill-creator"));
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());
    manager.save(&template).expect("save should succeed");
    let loaded = manager.get("planner").expect("should load");
    assert_eq!(loaded.skills.as_deref(), Some("skill-creator"));
    let _ = fs::remove_dir_all(&dir);

    let content =
        "---\nname: writer\ndescription: Writer\ninbox_enabled: true\n---\n\nReply briefly.";
    let template = parse_agent_markdown(content).expect("should parse");
    assert!(template.inbox_enabled);
    let dir = temp_dir();
    let manager = AgentManager::new(dir.clone());
    manager.save(&template).expect("save should succeed");
    let loaded = manager.get("writer").expect("should load");
    assert!(loaded.inbox_enabled);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn markdown_with_claim_metadata_remains_loadable() {
    let content = "---\nname: legacy-agent\ndescription: Existing profile\nclaims_tasks: false\nclaim_tags: code, review\n---\n\nKeep this agent available.";
    let template = parse_agent_markdown(content).expect("markdown agent should be parsed");
    assert_eq!(template.name, "legacy-agent");
    assert_eq!(template.system_prompt, "Keep this agent available.");
    assert_eq!(template.claim_tags.as_deref(), Some("code, review"));
}

#[test]
fn bundled_agent_templates_do_not_pin_models() {
    let common_agents_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../common/src/agents");
    let entries = read_dir(&common_agents_dir).expect("bundled agents dir should exist");

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !matches!(ext, "toml" | "md") {
            continue;
        }

        let content = fs::read_to_string(&path).expect("bundled agent template should load");
        assert!(
            !content.lines().any(|line| {
                let trimmed = line.trim_start();
                trimmed.starts_with("model = ") || trimmed.starts_with("model:")
            }),
            "bundled agent template {} still pins a model",
            path.display()
        );
    }
}

#[test]
fn bundled_agent_templates_define_expected_team_skills() {
    let common_agents_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../common/src/agents");
    let manager = AgentManager::new(common_agents_dir);

    let designer = manager
        .get("designer")
        .expect("designer template should load");
    let planner = manager
        .get("planner")
        .expect("planner template should load");
    let workflow_generator = manager
        .get("workflow-generator")
        .expect("workflow-generator template should load");
    let writer = manager.get("writer").expect("writer template should load");

    assert_eq!(designer.skills.as_deref(), Some("image-generator"));
    assert_eq!(planner.skills.as_deref(), Some("skill-creator"));
    assert_eq!(
        workflow_generator.skills.as_deref(),
        Some("plan-orchestration")
    );
    assert!(writer.skills.is_none());
}

#[test]
fn bundled_agent_templates_enable_agent_inbox() {
    let common_agents_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../common/src/agents");
    let entries = read_dir(&common_agents_dir).expect("bundled agents dir should exist");

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !matches!(ext, "toml" | "md") {
            continue;
        }

        let content = fs::read_to_string(&path).expect("bundled agent template should load");
        let Some(template) = parse_agent_markdown(&content) else {
            continue;
        };
        let tools = template.tools.unwrap_or_default();
        assert!(
            tools.split(',').any(|tool| tool.trim() == "agent_inbox"),
            "bundled agent template {} is missing agent_inbox",
            path.display()
        );
        assert!(
            template.inbox_enabled,
            "bundled agent template {} should enable inbox processing",
            path.display()
        );
    }
}

#[test]
fn save_rejects_names_colliding_with_desktop_conversation() {
    let dir = temp_dir();
    fs::create_dir_all(&dir).unwrap();
    let manager = AgentManager::new(dir.clone());

    for name in ["desktop", "Desktop"] {
        assert!(
            manager.save(&sample_template(name)).is_err(),
            "{name} must be rejected"
        );
    }
    assert!(manager.save(&sample_template("desktop helper")).is_ok());

    let _ = fs::remove_dir_all(&dir);
}
