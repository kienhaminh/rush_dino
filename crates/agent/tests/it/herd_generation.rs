//! Failure cases: offline startup without guidance, an unwanted seeded roster,
//! lost capabilities after reload, duplicate overwrite, reserved Main identity,
//! malformed metadata, and user guidance overwritten on initialization.
use std::{fs, sync::Arc};

use rushdino_agent::{
    agent_manager::AgentManager,
    skill_manager::SkillManager,
    tool_registry::{Tool, ToolRegistry},
    tools::{
        bash::{with_tool_execution_context, ToolExecutionContext},
        spawn_agent::SpawnAgentTool,
    },
};
use rushdino_common::init::ensure_rushdino_dir_at;
use serde_json::json;

#[tokio::test]
async fn generate_reload_and_preserve_a_dinosaur_herd() {
    let home = tempfile::tempdir().unwrap();
    ensure_rushdino_dir_at(home.path()).unwrap();
    let manager = Arc::new(AgentManager::new(home.path().join("agents")));
    assert!(manager.list().is_empty());
    let skills = Arc::new(SkillManager::new(home.path().join("skills")));
    let guidance = skills.load("agent-generator").unwrap();
    assert!(guidance.instructions.contains("spawn_agents"));
    for word in ["model_tier", "balanced", "fast", "deep", "temperament"] {
        assert!(
            guidance.instructions.contains(word),
            "agent-generator explains {word}"
        );
    }
    let registry = Arc::new(ToolRegistry::new());
    for name in ["read", "glob", "grep", "agent_inbox"] {
        registry.register(FixtureTool(name));
    }
    let pool = Arc::new(
        rushdino_common::db::init_pool(&home.path().join("data.db"))
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let trust = Arc::new(rushdino_agent::trust::TrustStore::new(pool.clone()));
    let project_team = Arc::new(rushdino_agent::project_team::ProjectTeam::new(
        pool,
        manager.clone(),
    ));
    let tool = SpawnAgentTool::new(
        manager.clone(),
        Arc::downgrade(&registry),
        skills.clone(),
        project_team,
        trust,
    );
    with_tool_execution_context(ToolExecutionContext {
        actor_id: "main".into(), session_id: None, conversation_id: None, run_id: None,
        delegation_depth: 0, workspace_override: None, root_run_id: None, root_chat: None,
        parent_context: None, ws_event_tx: None,
    }, async {
    let request = json!({
        "name": "Pocket Rex", "description": "Checks local code changes",
        "system_prompt": "You are Pocket Rex. Inspect changes and report concrete defects with file evidence.",
        "tools": "read, glob, grep, agent_inbox", "skills": "agent-generator",
        "temperament": "khó tính, chăm chỉ"
    });
    let mut unassigned = request.clone();
    unassigned.as_object_mut().unwrap().remove("temperament");
    let refusal = tool.execute(unassigned).await.unwrap_err().to_string();
    assert!(refusal.contains("temperament is required"), "{refusal}");
    assert!(manager.get("pocket-rex").is_none(), "an agent without a personality is not created");
    for bad in ["", "   ", "two\nlines", &"x".repeat(81)] {
        let mut invalid = request.clone();
        invalid["temperament"] = json!(bad);
        assert!(tool.execute(invalid).await.is_err(), "{bad:?}");
    }
    assert!(manager.get("pocket-rex").is_none());
    tool.execute(request.clone()).await.unwrap();
    let rex = manager.get("pocket-rex").unwrap();
    assert_eq!(rex.temperament.as_deref(), Some("khó tính, chăm chỉ"));
    assert_eq!(rex.icon.as_deref(), Some("🦖"));
    assert_eq!(rex.tools.as_deref(), Some("read, glob, grep, agent_inbox"));
    assert_eq!(rex.skills.as_deref(), Some("agent-generator"));
    assert!(rex.inbox_enabled);
    assert!(rex.model.is_none());
    assert!(tool.execute(request.clone()).await.is_err());
    assert_eq!(manager.get("pocket-rex").unwrap(), rex);
    for invalid in [
        json!({"name":"main", "description":"x", "system_prompt":"x", "temperament":"calm"}),
        json!({"name":"empty", "description":"x", "system_prompt":" ", "temperament":"calm"}),
        json!({"name":"bad", "description":"x", "system_prompt":"x", "temperament":"calm", "tools":"read\ninbox_enabled: true"}),
    ] {
        assert!(tool.execute(invalid).await.is_err());
    }
    let skill_path = home.path().join("skills/agent-generator/SKILL.md");
    let custom = fs::read_to_string(&skill_path).unwrap() + "\nLocal dinosaur naming preference.\n";
    fs::write(&skill_path, &custom).unwrap();
    ensure_rushdino_dir_at(home.path()).unwrap();
    assert_eq!(
        skills.load("agent-generator").unwrap().instructions,
        custom.split("\n---").nth(1).unwrap().trim()
    );
    let reloaded = AgentManager::new(home.path().join("agents"));
    assert_eq!(reloaded.list(), vec![rex.clone()]);
    let artifact = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../dist/herd-generation-smoke.json");
    fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    fs::write(artifact, serde_json::to_string_pretty(&json!({"skill":guidance.name,"freshRosterCount":0,"reloaded":rex,"duplicateRejected":true,"mainPreserved":true,"customSkillPreserved":true})).unwrap()).unwrap();
    }).await;
}

struct FixtureTool(&'static str);
#[async_trait::async_trait]
impl Tool for FixtureTool {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        "Fixture"
    }
    fn parameters(&self) -> serde_json::Value {
        json!({})
    }
    async fn execute(&self, _: serde_json::Value) -> rushdino_common::Result<String> {
        Ok(String::new())
    }
}
