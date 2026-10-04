//! Failure cases: forged inbox identity, cross-inbox reads, management from a teammate,
//! unknown capabilities, accidental update resets, duplicate creation, and reload after deletion.
use std::sync::Arc;

use async_trait::async_trait;
use rushdino_agent::{
    agent_manager::AgentManager,
    agent_message_store::{AgentMessageState, AgentMessageStore},
    skill_manager::SkillManager,
    tool_registry::{SessionToolContext, Tool, ToolRegistry},
    tools::{
        agent_delete::AgentDeleteTool,
        agent_inbox::AgentInboxTool,
        agent_team::AgentTeamTool,
        bash::{with_tool_execution_context, ToolExecutionContext},
        spawn_agent::SpawnAgentTool,
    },
};
use rushdino_common::{db, init::ensure_rushdino_dir_at};
use serde_json::{json, Value};

struct RegisteredTool(&'static str);
#[async_trait]
impl Tool for RegisteredTool {
    fn name(&self) -> &str {
        self.0
    }
    fn description(&self) -> &str {
        "Fixture capability"
    }
    fn parameters(&self) -> Value {
        json!({"type":"object"})
    }
    async fn execute(&self, _: Value) -> rushdino_common::Result<String> {
        Ok("ok".into())
    }
}
fn context(actor: &str, depth: u8) -> ToolExecutionContext {
    ToolExecutionContext {
        actor_id: actor.into(),
        session_id: None,
        conversation_id: None,
        run_id: None,
        delegation_depth: depth,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    }
}

#[tokio::test]
async fn main_manages_team_and_inbox_identity_is_enforced() {
    let home = tempfile::tempdir().unwrap();
    ensure_rushdino_dir_at(home.path()).unwrap();
    let pool = Arc::new(db::init_pool(&home.path().join("data.db")).await.unwrap());
    db::run_migrations(&pool).await.unwrap();
    let manager = Arc::new(AgentManager::new(home.path().join("agents")));
    let skills = Arc::new(SkillManager::new(home.path().join("skills")));
    let registry = Arc::new(ToolRegistry::new());
    for name in ["read", "agent_inbox", "delegate", "message"] {
        registry.register(RegisteredTool(name));
    }
    let safety = Arc::new(
        rushdino_agent::safety::Safety::load((*pool).clone(), 3)
            .await
            .unwrap(),
    );
    let project_team = Arc::new(rushdino_agent::project_team::ProjectTeam::new(
        pool.clone(),
        manager.clone(),
    ));
    let team = AgentTeamTool::new(
        manager.clone(),
        Arc::downgrade(&registry),
        skills.clone(),
        safety.clone(),
        project_team.clone(),
    );
    let delete = AgentDeleteTool::new(manager.clone(), safety.clone(), project_team.clone());
    let spawn = SpawnAgentTool::new(
        manager.clone(),
        Arc::downgrade(&registry),
        skills,
        project_team,
        Arc::new(rushdino_agent::trust::TrustStore::new(pool.clone())),
    );
    registry.register(RegisteredTool("agent_team"));
    registry.register(RegisteredTool("agent_delete"));
    registry.register(RegisteredTool("spawn_agents"));
    for allowed in [
        vec![],
        vec!["agent_team", "agent_delete", "spawn_agents", "read"],
    ] {
        let base = SessionToolContext::new(registry.all_tools());
        let (teammate_registry, _) = base.for_teammate(&allowed).for_turn(&registry);
        assert!(teammate_registry.get("agent_team").is_none());
        assert!(teammate_registry.get("agent_delete").is_none());
        assert!(teammate_registry.get("spawn_agents").is_none());
        assert!(teammate_registry.get("read").is_some());
    }
    let store = Arc::new(AgentMessageStore::new(pool.clone()));
    let inbox = AgentInboxTool::new(store.clone(), manager.clone());
    let request = json!({"name":"pocket-rex","description":"Review code","system_prompt":"Review carefully.","tools":"read, agent_inbox","skills":"agent-generator","temperament":"grumpy"});
    assert!(delete.execute(json!({"name":"pocket-rex"})).await.is_err());
    assert!(spawn.execute(request.clone()).await.is_err());
    with_tool_execution_context(context("main", 0), async {
        spawn.execute(request.clone()).await.unwrap();
        assert!(spawn.execute(request.clone()).await.is_err());
        for (field, value) in [("tools", "missing-tool"), ("skills", "missing-skill"), ("tools", "agent_team"), ("tools", "agent_delete"), ("tools", "spawn_agents")] {
            let mut bad = request.clone(); bad["name"] = json!("bad-rex"); bad[field] = json!(value);
            assert!(spawn.execute(bad).await.is_err());
            assert!(manager.get("bad-rex").is_none());
        }
        registry.set_disabled(vec!["read".into()]);
        let mut disabled = request.clone(); disabled["name"] = json!("disabled-rex");
        assert!(spawn.execute(disabled).await.is_err());
        registry.set_disabled(vec![]);
        let schema = team.parameters();
        let branches = schema["oneOf"].as_array().unwrap();
        assert_eq!(branches.len(), 4);
        for branch in branches {
            assert_eq!(branch["additionalProperties"], false);
            let action = branch["properties"]["action"]["enum"][0].as_str().unwrap();
            assert!(branch["required"].as_array().unwrap().contains(&json!("action")));
            assert_eq!(branch["required"].as_array().unwrap().contains(&json!("name")), action != "list");
        }
        for invalid in [
            json!({"action":"list","name":"pocket-rex"}),
            json!({"action":"get"}),
            json!({"action":"get","name":" "}),
            json!({"action":"get","name":"pocket-rex","tools":"read"}),
            json!({"action":"resume","name":"pocket-rex","description":"x"}),
            json!({"action":"update","name":"pocket-rex"}),
            json!({"action":"delete","name":"pocket-rex"}),
        ] {
            assert!(team.execute(invalid).await.is_err());
            assert!(manager.get("pocket-rex").is_some());
        }
        for invalid in [json!({}), json!({"name":" "}), json!({"name":"pocket-rex","action":"delete"})] {
            assert!(delete.execute(invalid).await.is_err());
            assert!(manager.get("pocket-rex").is_some());
        }
        let listed: Value = serde_json::from_str(&team.execute(json!({"action":"list"})).await.unwrap()).unwrap();
        assert_eq!(listed["agents"].as_array().unwrap().len(), 1);
        team.execute(json!({"action":"update","name":"pocket-rex","description":"Inspect changes","inbox_enabled":false})).await.unwrap();
        let updated = manager.get("pocket-rex").unwrap();
        assert_eq!(updated.description, "Inspect changes");
        assert_eq!(updated.system_prompt, "Review carefully.");
        assert_eq!(updated.tools.as_deref(), Some("read, agent_inbox"));
        assert!(!updated.inbox_enabled);
        assert_eq!(updated.temperament.as_deref(), Some("grumpy"), "updating other fields keeps the personality");
        team.execute(json!({"action":"update","name":"pocket-rex","temperament":"grumpy"})).await.unwrap();
        let refusal = team.execute(json!({"action":"update","name":"pocket-rex","temperament":"free-spirited"})).await.unwrap_err().to_string();
        assert!(refusal.contains("never changes") && refusal.contains("agent_delete"), "{refusal}");
        for bad in [json!(null), json!(""), json!("a\nb"), json!(5)] {
            let result = team.execute(json!({"action":"update","name":"pocket-rex","temperament":bad})).await;
            assert!(result.is_err(), "a personality cannot be cleared or corrupted");
        }
        assert_eq!(manager.get("pocket-rex").unwrap().temperament.as_deref(), Some("grumpy"));
        let got: Value = serde_json::from_str(&team.execute(json!({"action":"get","name":"pocket-rex"})).await.unwrap()).unwrap();
        assert_eq!(got["agent"]["temperament"], "grumpy");

        // An older member with none can be given one, once.
        let mut older = manager.get("pocket-rex").unwrap();
        older.name = "old-rex".into();
        older.temperament = None;
        manager.save(&older).unwrap();
        team.execute(json!({"action":"update","name":"old-rex","temperament":"calm"})).await.unwrap();
        assert_eq!(manager.get("old-rex").unwrap().temperament.as_deref(), Some("calm"));
        assert!(team.execute(json!({"action":"update","name":"old-rex","temperament":"eager"})).await.is_err());
        manager.delete("old-rex").unwrap();
        assert_eq!(team.parameters()["oneOf"][2]["properties"]["temperament"]["type"], "string");
        let updated = manager.get("pocket-rex").unwrap();
        assert!(team.execute(json!({"action":"update","name":"ghost","description":"x"})).await.is_err());
        assert!(team.execute(json!({"action":"update","name":"pocket-rex","tools":"missing-tool"})).await.is_err());
        assert_eq!(manager.get("pocket-rex").unwrap(), updated);
        spawn.execute(json!({"name":"tiny-trike","description":"Write","system_prompt":"Write.","temperament":"shy"})).await.unwrap();
        inbox.execute(json!({"action":"send","to":"tiny-trike","content":"hello"})).await.unwrap();
        assert_eq!(store.inbox("tiny-trike", true).await.unwrap()[0].from_agent, "main");
    }).await;
    store
        .send(
            "main",
            "pocket-rex",
            "private",
            AgentMessageState::Processed,
            None,
        )
        .await
        .unwrap();
    with_tool_execution_context(context("tiny-trike", 0), async {
        for action in ["list", "get", "update", "resume"] {
            assert!(team
                .execute(json!({"action":action,"name":"pocket-rex"}))
                .await
                .is_err());
        }
        assert!(delete.execute(json!({"name":"pocket-rex"})).await.is_err());
        assert!(spawn.execute(request.clone()).await.is_err());
        assert!(inbox
            .execute(json!({"action":"check","from":"pocket-rex"}))
            .await
            .is_err());
        assert!(inbox
            .execute(json!({"action":"send","from":"main","to":"pocket-rex","content":"forged"}))
            .await
            .is_err());
        inbox
            .execute(json!({"action":"send","to":"pocket-rex","content":"real"}))
            .await
            .unwrap();
        let messages = store.inbox("pocket-rex", true).await.unwrap();
        assert_eq!(messages.len(), 2);
        assert!(messages.iter().any(|m| m.from_agent == "tiny-trike"));
        inbox.execute(json!({"action":"check"})).await.unwrap();
        assert!(store.inbox("tiny-trike", true).await.unwrap().is_empty());
    })
    .await;
    with_tool_execution_context(context("main", 1), async {
        assert!(delete.execute(json!({"name":"pocket-rex"})).await.is_err());
    })
    .await;
    with_tool_execution_context(context("main", 0), async {
        for run in ["failure-1", "failure-2", "failure-3"] {
            safety.record_agent("pocket-rex", run, true).await;
        }
        assert!(safety
            .auto_pause
            .is_paused(rushdino_agent::safety::ItemKind::Agent, "pocket-rex")
            .await
            .unwrap());
        team.execute(json!({"action":"resume", "name":"pocket-rex"}))
            .await
            .unwrap();
        assert!(!safety
            .auto_pause
            .is_paused(rushdino_agent::safety::ItemKind::Agent, "pocket-rex")
            .await
            .unwrap());
        team.execute(
            json!({"action":"update", "name":"pocket-rex", "tools":"", "skills":"", "model":null}),
        )
        .await
        .unwrap();
        let cleared = manager.get("pocket-rex").unwrap();
        assert_eq!(cleared.tools.as_deref(), Some(""));
        assert_eq!(cleared.skills.as_deref(), Some(""));
        assert!(cleared.model.is_none());
        std::fs::create_dir_all(home.path().join("agents/pocket-rex/workspace")).unwrap();
        std::fs::write(
            home.path().join("agents/pocket-rex/workspace/task.txt"),
            "work",
        )
        .unwrap();
        delete.execute(json!({"name":"pocket-rex"})).await.unwrap();
        assert!(!home.path().join("agents/pocket-rex").exists());
        assert!(AgentManager::new(home.path().join("agents"))
            .get("pocket-rex")
            .is_none());
        assert!(delete.execute(json!({"name":"main"})).await.is_err());
    })
    .await;
    let artifact = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../dist/team-management-smoke.json");
    std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    std::fs::write(artifact, serde_json::to_string_pretty(&json!({"mainManagement":true,"teammateManagementDenied":true,"capabilitiesValidated":true,"inboxIdentityBound":true,"partialUpdatePreserved":true,"deleteReloadVerified":true,"remainingAgents":manager.list()})).unwrap()).unwrap();
}

#[tokio::test]
async fn model_tiers_are_set_validated_and_reported_through_the_team_tools() {
    use rushdino_providers::{
        types::{OpenAIAuth, ProviderConfig},
        Provider,
    };
    let home = tempfile::tempdir().unwrap();
    ensure_rushdino_dir_at(home.path()).unwrap();
    let pool = Arc::new(db::init_pool(&home.path().join("data.db")).await.unwrap());
    db::run_migrations(&pool).await.unwrap();
    let manager = Arc::new(AgentManager::new(home.path().join("agents")));
    let skills = Arc::new(SkillManager::new(home.path().join("skills")));
    let registry = Arc::new(ToolRegistry::new());
    for name in ["read", "agent_inbox"] {
        registry.register(RegisteredTool(name));
    }
    let safety = Arc::new(
        rushdino_agent::safety::Safety::load((*pool).clone(), 3)
            .await
            .unwrap(),
    );
    let project_team = Arc::new(rushdino_agent::project_team::ProjectTeam::new(
        pool.clone(),
        manager.clone(),
    ));
    let provider = Arc::new(
        Provider::from_config(&ProviderConfig::OpenAI {
            auth: OpenAIAuth::ApiKey {
                api_key: "k".into(),
            },
            model: "gpt-6-sol".into(),
            base_url: None,
        })
        .unwrap(),
    );
    let team = AgentTeamTool::new(
        manager.clone(),
        Arc::downgrade(&registry),
        skills.clone(),
        safety,
        project_team.clone(),
    )
    .with_provider(provider);
    let spawn = SpawnAgentTool::new(
        manager.clone(),
        Arc::downgrade(&registry),
        skills,
        project_team,
        Arc::new(rushdino_agent::trust::TrustStore::new(pool.clone())),
    );
    let new_agent = |name: &str, tier: Option<Value>| {
        let mut args = json!({"name": name, "description": "Probe", "system_prompt": "Probe.", "temperament": "calm", "tools": "read, agent_inbox"});
        if let Some(tier) = tier {
            args["model_tier"] = tier;
        }
        args
    };
    let call = |args: Value| async {
        team.execute(args)
            .await
            .map(|text| serde_json::from_str::<Value>(&text).unwrap())
    };

    with_tool_execution_context(context("main", 0), async {
        spawn
            .execute(new_agent("tier-rex", Some(json!("Deep"))))
            .await
            .unwrap();
        assert_eq!(
            manager.get("tier-rex").unwrap().model_tier.as_deref(),
            Some("deep")
        );
        for bad in [json!("medium"), json!(""), json!(3)] {
            assert!(spawn
                .execute(new_agent("bad-tier", Some(bad)))
                .await
                .is_err());
            assert!(
                manager.get("bad-tier").is_none(),
                "an invalid tier creates nothing"
            );
        }
        spawn.execute(new_agent("inherit-rex", None)).await.unwrap();
        assert_eq!(
            manager.get("inherit-rex").unwrap().model_tier,
            None,
            "omitting the tier inherits the default"
        );

        let got = call(json!({"action":"get","name":"tier-rex"}))
            .await
            .unwrap();
        assert_eq!(got["model_choice"]["model"], "gpt-6-astra");
        assert_eq!(got["model_choice"]["source"], "tier");

        let updated = call(json!({"action":"update","name":"tier-rex","model_tier":"fast"}))
            .await
            .unwrap();
        assert_eq!(updated["model_choice"]["model"], "gpt-6-luna");
        assert_eq!(updated["agent"]["model_tier"], "fast");
        for bad in [json!("medium"), json!(5)] {
            assert!(
                call(json!({"action":"update","name":"tier-rex","model_tier":bad}))
                    .await
                    .is_err()
            );
        }
        assert_eq!(
            manager.get("tier-rex").unwrap().model_tier.as_deref(),
            Some("fast"),
            "a refused change writes nothing"
        );

        let pinned = call(json!({"action":"update","name":"tier-rex","model":"gpt-4.1"}))
            .await
            .unwrap();
        assert_eq!(
            (
                pinned["model_choice"]["model"].as_str(),
                pinned["model_choice"]["source"].as_str()
            ),
            (Some("gpt-4.1"), Some("pinned"))
        );
        let refusal = call(json!({"action":"update","name":"tier-rex","model":"made-up-model"}))
            .await
            .unwrap_err()
            .to_string();
        assert!(refusal.contains("model tier"), "{refusal}");
        assert_eq!(
            manager.get("tier-rex").unwrap().model.as_deref(),
            Some("gpt-4.1")
        );
        let unpinned = call(json!({"action":"update","name":"tier-rex","model":null}))
            .await
            .unwrap();
        assert_eq!(
            unpinned["model_choice"]["source"], "tier",
            "removing the pin falls back to the tier"
        );
        let cleared = call(json!({"action":"update","name":"tier-rex","model_tier":null}))
            .await
            .unwrap();
        assert_eq!(
            (
                cleared["model_choice"]["model"].as_str(),
                cleared["model_choice"]["source"].as_str()
            ),
            (Some("gpt-6-sol"), Some("default"))
        );

        let listed = call(json!({"action":"list"})).await.unwrap();
        for (tier, model) in [
            ("fast", "gpt-6-luna"),
            ("balanced", "gpt-6-sol"),
            ("deep", "gpt-6-astra"),
        ] {
            assert_eq!(
                listed["model_tiers"][tier]["model"], model,
                "Main can see what each tier means now"
            );
        }
        assert!(listed["agents"]
            .as_array()
            .unwrap()
            .iter()
            .all(|agent| agent["model_choice"]["model"].is_string()));
    })
    .await;
}
