use super::*;
use rushdino_common::AppConfig;

async fn setup() -> (tempfile::TempDir, OrchestrationService) {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::init_pool(&home.path().join("work.db"))
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let config = AppConfig {
        data_dir: home.path().to_path_buf(),
        ..Default::default()
    };
    let service = OrchestrationService::new(&config, &pool).await.unwrap();
    sqlx::query("INSERT OR IGNORE INTO conversations(id,title,source,created_at,updated_at) VALUES('desktop','Desktop','desktop','now','now')")
        .execute(&pool).await.unwrap();
    for project in ["p-a", "p-b"] {
        sqlx::query(
            "INSERT INTO projects(id,name,path,created_at,updated_at) VALUES(?,?,?,'now','now')",
        )
        .bind(project)
        .bind(project)
        .bind(home.path().to_string_lossy().into_owned())
        .execute(&pool)
        .await
        .unwrap();
    }
    (home, service)
}

fn graph() -> WorkflowGraph {
    let criteria = ["Summarize the supplied notes"];
    serde_json::from_value(json!({
        "schemaVersion": 4, "objective": "Summarize", "criteria": criteria,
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

fn agent(project: Option<&str>, depth: u8) -> Caller {
    Caller {
        actor: "bronto".into(),
        run: Some("run-1".into()),
        project: project.map(str::to_owned),
        depth,
        ..Default::default()
    }
}

async fn create(
    service: &OrchestrationService,
    caller: Option<&Caller>,
    command: &str,
    project: &str,
) -> OperationResult<String> {
    let owner = service.graph_owner().unwrap().to_owned();
    let digest =
        rushdino_common::orchestration::command_digest("operator_workflow", &(&owner, command))
            .unwrap();
    let work = format!("work_{}", &digest[..32]);
    let created = service
        .create_project_graph(
            &work,
            &GraphCommand {
                action: GraphAction::Create,
                command_id: command.to_owned(),
                expected_version: 0,
                graph: Some(graph()),
                reason: None,
            },
            "desktop",
            caller.and_then(|caller| caller.run.as_deref()),
            project,
            caller.map(|caller| caller.actor.as_str()),
        )
        .await?;
    Ok(created["workflowId"].as_str().unwrap().to_owned())
}

fn request(command: &str, project: &str) -> NewWorkflow {
    NewWorkflow {
        command_id: command.into(),
        expected_version: 0,
        project_id: project.into(),
        graph: graph(),
    }
}

fn not_found(error: OperationError) -> bool {
    matches!(error, OperationError::Store(StoreError::NotFound))
}

#[tokio::test]
async fn an_agent_in_a_project_reaches_only_its_projects_workflows() {
    let (_home, service) = setup().await;
    let owner = service.graph_owner().unwrap().to_owned();
    let theirs = create(&service, None, "theirs", "p-b").await.unwrap();
    let inside = agent(Some("p-a"), 0);
    let ours = create(&service, Some(&inside), "ours", "p-a")
        .await
        .unwrap();

    // It cannot create in another Project, and can replay its own attributed Workflow.
    assert!(service
        .workflow_create(&owner, Some(&inside), request("elsewhere", "p-b"))
        .await
        .is_err());
    let attributed: Option<String> =
        sqlx::query_scalar("SELECT agent_id FROM work_project_context WHERE work_id=?")
            .bind(&ours)
            .fetch_one(service.store.pool())
            .await
            .unwrap();
    assert_eq!(attributed.as_deref(), Some("bronto"));
    let replay = service
        .workflow_create(&owner, Some(&inside), request("ours", "p-a"))
        .await
        .unwrap();
    assert_eq!(replay["workflowId"], ours);
    assert_eq!(replay["replayed"], true);

    let listed = service
        .workflow_list(&owner, Some(&inside), None, None)
        .await
        .unwrap();
    let ids: Vec<_> = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["workflowId"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(ids, vec![ours.clone()]);
    assert!(service
        .workflow_list(&owner, Some(&inside), Some("p-b"), None)
        .await
        .is_err());
    assert_eq!(
        service
            .workflow_list(&owner, None, None, None)
            .await
            .unwrap()["items"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    assert!(service
        .workflow_get(&owner, Some(&inside), &ours)
        .await
        .is_ok());
    assert!(not_found(
        service
            .workflow_get(&owner, Some(&inside), &theirs)
            .await
            .unwrap_err()
    ));
    assert!(not_found(
        service
            .workflow_nodes(&owner, Some(&inside), &theirs)
            .await
            .unwrap_err()
    ));
    assert!(not_found(
        service
            .workflow_events(&owner, Some(&inside), &theirs, None, None)
            .await
            .unwrap_err()
    ));
    assert!(not_found(
        service
            .workflow_delete(&owner, Some(&inside), &theirs, 1)
            .await
            .unwrap_err()
    ));
    assert!(service.workflow_get(&owner, None, &theirs).await.is_ok());
}

#[tokio::test]
async fn delegated_agents_cannot_control_workflows_and_only_the_operator_reconciles() {
    let (_home, service) = setup().await;
    let owner = service.graph_owner().unwrap().to_owned();
    let work = create(&service, None, "draft", "p-a").await.unwrap();
    let delegated = agent(None, 1);
    assert!(matches!(
        service
            .workflow_create(&owner, Some(&delegated), request("delegated", "p-a"))
            .await,
        Err(OperationError::App(AppError::Validation(_)))
    ));
    let pause = |action: GraphAction, reason: Option<&str>| GraphCommand {
        action,
        command_id: format!("{action:?}"),
        expected_version: 1,
        graph: None,
        reason: reason.map(|_| serde_json::from_value(json!("kill_switch")).unwrap()),
    };
    assert!(service
        .workflow_command(
            &owner,
            Some(&delegated),
            &work,
            &pause(GraphAction::Start, None)
        )
        .await
        .is_err());
    assert!(service
        .workflow_delete(&owner, Some(&delegated), &work, 1)
        .await
        .is_err());
    let refusal = |result: OperationResult<Value>| match result {
        Err(OperationError::Refused { code, .. }) => code,
        other => panic!("expected a refusal, got {other:?}"),
    };
    let main = agent(None, 0);
    assert_eq!(
        refusal(
            service
                .workflow_command(
                    &owner,
                    Some(&main),
                    &work,
                    &pause(GraphAction::Reconcile, None)
                )
                .await
        ),
        "operator_reconciles"
    );
    assert_eq!(
        refusal(
            service
                .workflow_command(&owner, None, &work, &pause(GraphAction::Create, None))
                .await
        ),
        "create_through_chat"
    );
    assert_eq!(
        refusal(
            service
                .workflow_command(&owner, None, &work, &pause(GraphAction::Pause, Some("x")))
                .await
        ),
        "system_pause_reason"
    );
}

#[tokio::test]
async fn deleting_needs_the_current_version_and_a_command_id_replays() {
    let (_home, service) = setup().await;
    let owner = service.graph_owner().unwrap().to_owned();
    let work = create(&service, None, "replayed", "p-a").await.unwrap();
    assert_eq!(
        service
            .workflow_create(&owner, None, request("replayed", "p-a"))
            .await
            .unwrap()["workflowId"]
            .as_str()
            .unwrap(),
        work
    );
    assert!(matches!(
        service
            .workflow_create(&owner, None, request(" ", "p-a"))
            .await,
        Err(OperationError::Refused {
            code: "invalid_command_id",
            ..
        })
    ));
    let version = service.store.graph_get(&owner, &work).await.unwrap()["workflowVersion"]
        .as_u64()
        .unwrap();
    assert!(service
        .workflow_delete(&owner, None, &work, version + 1)
        .await
        .is_err());
    service
        .workflow_delete(&owner, None, &work, version)
        .await
        .unwrap();
    assert!(service.store.graph_get(&owner, &work).await.is_err());
}

#[tokio::test]
async fn unsupported_policy_cannot_start_or_restart_workflow_execution() {
    let (_home, service) = setup().await;
    let owner = service.graph_owner().unwrap().to_owned();
    let work = create(&service, None, "policy-workflow", "p-a")
        .await
        .unwrap();
    let caller = Caller {
        permission_policy: rushdino_agent::caller::PermissionPolicy::FullAccess,
        ..agent(Some("p-a"), 0)
    };
    for action in [
        GraphAction::Start,
        GraphAction::Resume,
        GraphAction::Retry,
        GraphAction::Revise,
    ] {
        let command = GraphCommand {
            action,
            command_id: format!("policy-{action:?}"),
            expected_version: 0,
            graph: (action == GraphAction::Revise).then(graph),
            reason: None,
        };
        let error = service
            .workflow_command(&owner, Some(&caller), &work, &command)
            .await
            .unwrap_err();
        assert!(
            matches!(error, OperationError::App(AppError::Validation(ref message)) if message.contains("permission policy is not supported")),
            "{error:?}"
        );
    }
}
