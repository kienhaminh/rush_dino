use super::*;
use rushdino_common::{orchestration::WorkflowGraph, AppConfig};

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

fn graph(objective: &str) -> WorkflowGraph {
    let criteria = ["Summarize the supplied notes"];
    serde_json::from_value(json!({
        "schemaVersion": 4, "objective": objective, "criteria": criteria,
        "validator": {"source": "return await validateWorkflow();", "criteria": criteria},
        "maxConcurrency": 1, "nodes": [{
            "id": "summary", "capability": "script",
            "script": {"source": "return {summary: 'notes'};"},
            "validator": {"source": "return await validateNode();", "criteria": ["The summary is typed."]},
            "instructions": "Summarize the supplied notes.",
            "dependsOn": [], "inputs": [], "outputs": [],
            "inputSchema": {"type": "object", "properties": {}, "additionalProperties": false},
            "outputSchema": {
                "type": "object", "properties": {"summary": {"type": "string"}},
                "required": ["summary"], "additionalProperties": false
            },
            "arguments": {}, "timeoutSeconds": 60, "maxAttempts": 1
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
async fn main_tool_deletes_workflow_only_with_current_version() {
    let (_home, service) = setup().await;
    sqlx::query("INSERT INTO conversations(id,title,source,created_at,updated_at) VALUES('delete-chat','Delete test','desktop','2026-10-09','2026-10-09')")
        .execute(service.store.pool()).await.unwrap();
    create(&service, "delete-tool-work", "Disposable draft").await;
    let context = || WorkflowToolContext {
        conversation_id: "delete-chat".into(),
        run_id: "delete-run".into(),
        tool_call_id: "delete-call".into(),
    };
    let detail = service
        .store
        .graph_get(service.graph_owner().unwrap(), "delete-tool-work")
        .await
        .unwrap();
    let version = detail["workflowVersion"].as_u64().unwrap();
    assert!(service
        .graph_tool(
            context(),
            json!({"action":"delete","workflowId":"delete-tool-work","expectedVersion":version+1})
        )
        .await
        .is_err());
    service
        .store
        .graph_get(service.graph_owner().unwrap(), "delete-tool-work")
        .await
        .unwrap();
    let result = service
        .graph_tool(
            context(),
            json!({"action":"delete","workflowId":"delete-tool-work","expectedVersion":version}),
        )
        .await
        .unwrap();
    assert_eq!(result["deleted"], true);
    assert!(service
        .store
        .graph_get(service.graph_owner().unwrap(), "delete-tool-work")
        .await
        .is_err());
}

#[tokio::test]
async fn later_task_script_batch_workflow_cannot_be_deleted() {
    let (_home, service) = setup().await;
    let owner = service.graph_owner().unwrap().to_owned();
    create(&service, "batch-one-work", "Second adaptive batch").await;
    let pool = service.store.pool();
    sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,state,created_at,updated_at) VALUES('batch-task',?,'batch-create','digest',1,'Batch task','Run batches','[\"Done\"]','project','running','2026-10-16','2026-10-16')")
        .bind(&owner).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,workflow_id,state,created_at,updated_at) VALUES('batch-phase',?,'batch-task',0,'batch-zero-work','running','2026-10-16','2026-10-16')")
        .bind(&owner).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO task_script_batches(phase_id,owner_id,task_id,ordinal,workflow_id,graph_json,created_at) VALUES('batch-phase',?,'batch-task',1,'batch-one-work','{}','2026-10-16')")
        .bind(&owner).execute(pool).await.unwrap();
    let version = service
        .store
        .graph_get(&owner, "batch-one-work")
        .await
        .unwrap()["workflowVersion"]
        .as_u64()
        .unwrap();

    let refused = service
        .store
        .graph_delete(&owner, "batch-one-work", version)
        .await;

    assert!(
        matches!(
            refused,
            Err(crate::orchestration::workflow_store::StoreError::Conflict(
                "task_phase_audit_required"
            ))
        ),
        "{refused:?}"
    );
    service
        .store
        .graph_get(&owner, "batch-one-work")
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
        .start_scheduled_workflow("missing-template", "cron-gap", None)
        .await
        .unwrap();
    assert_eq!(result["state"], "executing");
    assert_eq!(result["workflowId"], work);
}
