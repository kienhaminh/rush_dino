use super::*;
use rushdino_common::AppConfig;

async fn setup() -> (tempfile::TempDir, OrchestrationService, String) {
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
    let owner = service.graph_owner().unwrap().to_owned();
    (home, service, owner)
}

fn input(command: &str, project: &str) -> TaskInput {
    serde_json::from_value(json!({
        "commandId": command, "expectedVersion": 0, "title": " Ship it ",
        "request": "Ship the release.", "criteria": ["Released"], "projectId": project,
    }))
    .unwrap()
}

fn agent(project: Option<&str>, depth: u8) -> Caller {
    Caller {
        actor: "bronto".into(),
        project: project.map(str::to_owned),
        depth,
        ..Default::default()
    }
}

#[tokio::test]
async fn an_agent_in_a_project_reaches_only_its_projects_tasks() {
    let (_home, service, owner) = setup().await;
    let theirs = service
        .create_task(&owner, None, input("theirs", "p-b"))
        .await
        .unwrap();
    let inside = agent(Some("p-a"), 0);
    let ours = service
        .create_task(&owner, Some(&inside), input("ours", "p-a"))
        .await
        .unwrap();
    assert_eq!(ours["title"], "Ship it", "validation trims in the domain");
    assert!(service
        .create_task(&owner, Some(&inside), input("elsewhere", "p-b"))
        .await
        .is_err());

    let listed = service
        .list_tasks(&owner, Some(&inside), None)
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], ours["id"]);
    assert!(service
        .list_tasks(&owner, Some(&inside), Some("p-b"))
        .await
        .is_err());
    assert_eq!(
        service.list_tasks(&owner, None, None).await.unwrap().len(),
        2
    );

    let theirs_id = theirs["id"].as_str().unwrap();
    assert!(service
        .get_task(&owner, Some(&inside), theirs_id)
        .await
        .is_err());
    let cancel = TaskCommand {
        command_id: "cancel".into(),
        expected_version: 1,
        action: "cancel".into(),
        ..Default::default()
    };
    assert!(service
        .command_task(&owner, Some(&inside), theirs_id, &cancel)
        .await
        .is_err());
    assert!(service.get_task(&owner, None, theirs_id).await.is_ok());
}

#[tokio::test]
async fn delegated_agents_cannot_control_tasks_and_input_is_validated() {
    let (_home, service, owner) = setup().await;
    let delegated = agent(None, 1);
    let refused = service
        .create_task(&owner, Some(&delegated), input("delegated", "p-a"))
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("delegated"), "{refused}");
    assert!(service
        .create_task(&owner, None, input(" ", "p-a"))
        .await
        .is_err());
    let task = service
        .create_task(&owner, None, input("draft", "p-a"))
        .await
        .unwrap();
    let blank = TaskCommand {
        command_id: String::new(),
        expected_version: 1,
        action: "cancel".into(),
        ..Default::default()
    };
    assert!(service
        .command_task(&owner, None, task["id"].as_str().unwrap(), &blank)
        .await
        .is_err());
    assert!(service
        .list_tasks(&owner, Some(&delegated), None)
        .await
        .is_ok());
}

#[tokio::test]
async fn unsupported_policy_cannot_start_or_resume_task_work() {
    let (_home, service, owner) = setup().await;
    let task = service
        .create_task(&owner, None, input("draft-policy", "p-a"))
        .await
        .unwrap();
    let caller = Caller {
        permission_policy: rushdino_agent::caller::PermissionPolicy::FullAccess,
        ..agent(Some("p-a"), 0)
    };
    for action in ["start", "resume"] {
        let request = TaskCommand {
            command_id: format!("policy-{action}"),
            expected_version: 0,
            action: action.into(),
            ..Default::default()
        };
        let error = service
            .command_task(
                &owner,
                Some(&caller),
                task["id"].as_str().unwrap(),
                &request,
            )
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("permission policy is not supported"),
            "{error}"
        );
    }
}
