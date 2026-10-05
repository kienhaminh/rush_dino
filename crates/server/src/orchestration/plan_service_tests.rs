use super::*;
use rushdino_common::{orchestration::PlanGraph, AppConfig};

async fn setup() -> (tempfile::TempDir, OrchestrationService) {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&home.path().join("work.db"))
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let mut config = AppConfig {
        data_dir: home.path().to_path_buf(),
        ..Default::default()
    };
    config.security.hmac_auth_enabled = true;
    let service = OrchestrationService::new(&config, &pool).await.unwrap();
    service.set_background(Arc::new(FixedProvider));
    (home, service)
}

struct FixedProvider;

#[async_trait::async_trait]
impl rushdino_agent::background_model::BackgroundProviderSource for FixedProvider {
    async fn resolve(&self) -> Result<rushdino_agent::background_model::BackgroundProvider> {
        let provider = rushdino_providers::ProviderService::from_config(
            &rushdino_providers::types::ProviderConfig::Ollama {
                base_url: "http://127.0.0.1:9/v1".into(),
                model: "test-model".into(),
                api_key: None,
            },
        )?;
        Ok(rushdino_agent::background_model::BackgroundProvider {
            provider: Arc::new(provider),
            provider_name: "ollama".into(),
            profile_id: "test-provider".into(),
        })
    }
}

fn graph(objective: &str) -> PlanGraph {
    serde_json::from_value(json!({
        "schemaVersion":2, "objective":objective, "criteria":["Summarize the supplied notes"],
        "maxConcurrency":1, "nodes":[{
            "id":"summary", "capability":"agent", "instructions":"Summarize the supplied notes.",
            "dependsOn":[], "inputs":[], "outputs":["summary"], "timeoutSeconds":60, "maxAttempts":1
        }]
    }))
    .unwrap()
}

async fn create(service: &OrchestrationService, id: &str, objective: &str) {
    service
        .execute_graph_command(
            id,
            &GraphCommand {
                action: GraphAction::Create,
                command_id: format!("create-{id}"),
                expected_version: 0,
                graph: Some(graph(objective)),
                reason: None,
            },
            Some("desktop"),
            None,
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn scheduled_recovery_starts_original_draft_without_reading_template() {
    let (_home, service) = setup().await;
    let digest = rushdino_common::orchestration::command_digest(
        "scheduled_work",
        &("missing-template", "cron-gap"),
    )
    .unwrap();
    let work = format!("work_{}", &digest[..32]);
    create(&service, &work, "Already admitted notes").await;
    let result = service
        .start_scheduled_plan("missing-template", "cron-gap", None)
        .await
        .unwrap();
    assert_eq!(result["state"], "executing");
    assert_eq!(result["planId"], work);
}

#[tokio::test]
async fn external_plan_tool_cannot_inspect_another_conversation() {
    let (_home, service) = setup().await;
    create(&service, "desktop-plan", "Desktop notes").await;
    sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES ('telegram-chat','Telegram','user','local','telegram','now','now')")
        .execute(service.store.pool())
        .await
        .unwrap();
    let context = PlanToolContext {
        conversation_id: "telegram-chat".into(),
        run_id: "run".into(),
        tool_call_id: "tool".into(),
    };
    let result = service
        .graph_tool(context, json!({"action":"get","planId":"desktop-plan"}))
        .await;
    assert!(matches!(result, Err(AppError::NotFound(_))));
}

#[tokio::test]
async fn work_tool_read_actions_return_nodes_history_and_events() {
    let (_home, service) = setup().await;
    create(&service, "desktop-plan", "Desktop notes").await;
    sqlx::query("INSERT INTO conversations (id,title,kind,owner_id,source,created_at,updated_at) VALUES ('desktop-chat','Desktop','user','local','desktop','now','now')")
        .execute(service.store.pool())
        .await
        .unwrap();
    let context = || PlanToolContext {
        conversation_id: "desktop-chat".into(),
        run_id: "run".into(),
        tool_call_id: "tool".into(),
    };

    let nodes = service
        .graph_tool(context(), json!({"action":"nodes","planId":"desktop-plan"}))
        .await
        .unwrap();
    let items = nodes["nodes"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["nodeId"], "summary");
    assert_eq!(items[0]["status"], "pending");

    let history = service
        .graph_tool(
            context(),
            json!({"action":"node_attempts","planId":"desktop-plan","nodeId":"summary"}),
        )
        .await
        .unwrap();
    assert!(history["attempts"].as_array().unwrap().is_empty());

    let events = service
        .graph_tool(
            context(),
            json!({"action":"events","planId":"desktop-plan","cursor":0}),
        )
        .await
        .unwrap();
    let listed = events["events"].as_array().unwrap();
    assert!(!listed.is_empty());
    assert_eq!(listed[0]["eventType"], "workflow_created");

    let missing_node = service
        .graph_tool(
            context(),
            json!({"action":"node_attempts","planId":"desktop-plan"}),
        )
        .await;
    assert!(matches!(missing_node, Err(AppError::Validation(_))));
}
