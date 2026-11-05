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

#[tokio::test]
async fn deleting_a_task_checks_scope_and_version_and_retains_history() {
    let (_home, service, owner) = setup().await;
    let task = service
        .create_task(&owner, None, input("delete", "p-a"))
        .await
        .unwrap();
    let id = task["id"].as_str().unwrap();
    assert!(service
        .delete_task("other-owner", None, id, 0)
        .await
        .is_err());
    assert!(service
        .delete_task(&owner, Some(&agent(Some("p-b"), 0)), id, 0)
        .await
        .is_err());
    assert!(service
        .delete_task(&owner, Some(&agent(None, 1)), id, 0)
        .await
        .is_err());
    assert!(
        matches!(service.delete_task(&owner, None, id, 1).await, Err(AppError::Conflict(code)) if code == "version_conflict")
    );
    service.delete_task(&owner, None, id, 0).await.unwrap();
    assert!(service.get_task(&owner, None, id).await.is_err());
    assert!(service
        .list_tasks(&owner, None, None)
        .await
        .unwrap()
        .is_empty());
    assert!(service.delete_task(&owner, None, id, 0).await.is_err());
    let row = sqlx::query("SELECT state,reason,deleted_at FROM tasks WHERE task_id=?")
        .bind(id)
        .fetch_one(service.store.pool())
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("state"), "draft");
    assert_eq!(row.get::<Option<String>, _>("reason"), None);
    assert!(row.get::<Option<String>, _>("deleted_at").is_some());
}

#[tokio::test]
async fn deleting_a_task_refuses_active_or_uncertain_work_but_allows_settled_attention() {
    let (_home, service, owner) = setup().await;
    let task = service
        .create_task(&owner, None, input("attention-delete", "p-a"))
        .await
        .unwrap();
    let id = task["id"].as_str().unwrap();
    let pool = service.store.pool();
    sqlx::query("UPDATE tasks SET state='running' WHERE task_id=?")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    assert!(matches!(
        service.delete_task(&owner, None, id, 0).await,
        Err(AppError::Conflict(_))
    ));
    sqlx::query("UPDATE tasks SET state='needs_attention',reason='Review this' WHERE task_id=?")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,state,created_at,updated_at) VALUES('phase-delete',?,?,0,'needs_attention','now','now')").bind(&owner).bind(id).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO task_planner_calls(call_id,owner_id,task_id,phase_id,stage,request_json,planned_tokens,state,created_at,updated_at) VALUES('call-delete',?,?,'phase-delete','phase_plan','{}',0,'planning','now','now')").bind(&owner).bind(id).execute(pool).await.unwrap();
    assert!(matches!(
        service.delete_task(&owner, None, id, 0).await,
        Err(AppError::Conflict(_))
    ));
    sqlx::query("UPDATE task_planner_calls SET state='completed' WHERE call_id='call-delete'")
        .execute(pool)
        .await
        .unwrap();
    service.delete_task(&owner, None, id, 0).await.unwrap();
    let row = sqlx::query("SELECT reason,deleted_at FROM tasks WHERE task_id=?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(row.get::<String, _>("reason"), "Review this");
    assert!(row.get::<Option<String>, _>("deleted_at").is_some());
    let calls: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM task_planner_calls WHERE task_id=?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(calls, 1);
}

#[tokio::test]
async fn deleting_settled_tasks_keeps_historical_failed_planning_calls() {
    let (_home, service, owner) = setup().await;
    let pool = service.store.pool();
    for state in ["completed", "cancelled"] {
        let task = service
            .create_task(&owner, None, input(state, "p-a"))
            .await
            .unwrap();
        let id = task["id"].as_str().unwrap();
        let phase = format!("phase-{state}");
        sqlx::query("UPDATE tasks SET state=? WHERE task_id=?")
            .bind(state)
            .bind(id)
            .execute(pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,state,created_at,updated_at) VALUES(?,?,?,0,'needs_attention','now','now')").bind(&phase).bind(&owner).bind(id).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO task_planner_calls(call_id,owner_id,task_id,phase_id,stage,request_json,planned_tokens,state,created_at,updated_at) VALUES(?,?,?,?,'phase_plan','{}',0,'needs_attention','now','now')").bind(format!("planner-{state}")).bind(&owner).bind(id).bind(&phase).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO task_script_plans(call_id,phase_id,request_json,planned_tokens,state,created_at) VALUES(?,?,'{}',0,'needs_attention','now')").bind(format!("script-{state}")).bind(&phase).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO task_preparations(task_id,owner_id,idea,context_json,state,created_at,updated_at) VALUES(?,?,'idea','{}','cancelled','now','now')").bind(id).bind(&owner).execute(pool).await.unwrap();
        sqlx::query("INSERT INTO task_preparation_calls(call_id,owner_id,task_id,stage,attempt,request_json,state,created_at,updated_at) VALUES(?,?,?,'clarify',1,'{}','needs_attention','now','now')").bind(format!("prep-{state}")).bind(&owner).bind(id).execute(pool).await.unwrap();
        service.delete_task(&owner, None, id, 0).await.unwrap();
        let retained: i64 = sqlx::query_scalar("SELECT (SELECT COUNT(*) FROM task_planner_calls WHERE task_id=?) + (SELECT COUNT(*) FROM task_script_plans WHERE phase_id=?) + (SELECT COUNT(*) FROM task_preparation_calls WHERE task_id=?)")
            .bind(id).bind(&phase).bind(id).fetch_one(pool).await.unwrap();
        assert_eq!(retained, 3);
    }
}

#[tokio::test]
async fn task_cancel_reports_once_to_its_authenticated_telegram_origin() {
    let (_home, service, owner) = setup().await;
    let pool = service.store.pool();
    sqlx::query("INSERT INTO conversations(id,title,kind,owner_id,source,created_at,updated_at) VALUES('tg-origin','Telegram','user','local','telegram','now','now')").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,title,provider,model,created_at,updated_at) VALUES('root-run','assistant','running','tg-origin','test','test','test','now','now')").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO telegram_chat_bindings(bot_id,chat_id,user_id,conversation_id,created_at) VALUES(123,42,42,'tg-origin','now')").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO telegram_updates(bot_id,update_id,chat_id,user_id,conversation_id,state,run_id,created_at,updated_at,chat_type) VALUES(123,1,42,42,'tg-origin','running','root-run','now','now','private')").execute(pool).await.unwrap();
    let caller = Caller {
        actor: "main".into(),
        turn: rushdino_agent::caller::Turn::Main,
        run: Some("root-run".into()),
        conversation: Some("tg-origin".into()),
        ..Default::default()
    };
    let created = service
        .create_task(&owner, Some(&caller), input("telegram-task", "p-a"))
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap();
    let origin: Option<String> =
        sqlx::query_scalar("SELECT origin_conversation_id FROM tasks WHERE task_id=?")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(origin.as_deref(), Some("tg-origin"));
    let cancel = TaskCommand {
        command_id: "cancel-telegram".into(),
        expected_version: 0,
        action: "cancel".into(),
        ..Default::default()
    };
    service
        .command_task(&owner, Some(&caller), id, &cancel)
        .await
        .unwrap();
    service
        .command_task(&owner, Some(&caller), id, &cancel)
        .await
        .unwrap();
    let rows: Vec<(String, String, String)> = sqlx::query_as("SELECT n.conversation_id,n.kind,m.content FROM user_notifications n JOIN messages m ON m.id=n.message_id WHERE m.id=?")
        .bind(format!("task-result-{id}")).fetch_all(pool).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].0, "tg-origin");
    assert_eq!(rows[0].1, "outcome");
    assert!(rows[0].2.contains("cancel"));
    sqlx::query("UPDATE telegram_updates SET run_id=NULL WHERE bot_id=123 AND update_id=1")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE runtime_runs SET session_id='telegram:123:1' WHERE id='root-run'")
        .execute(pool)
        .await
        .unwrap();
    let first_run = service
        .create_task(&owner, Some(&caller), input("early", "p-a"))
        .await
        .unwrap();
    assert_eq!(first_run["originConversationId"], "tg-origin");
    sqlx::query("UPDATE telegram_updates SET run_id='root-run' WHERE bot_id=123 AND update_id=1")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO conversations(id,title,kind,owner_id,source,project_id,created_at,updated_at) VALUES('project-chat','Project','agent','local','project','p-a','now','now')").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO runtime_runs(id,kind,state,conversation_id,source,title,provider,model,created_at,updated_at) VALUES('project-run','assistant','running','project-chat','project_main','test','test','test','now','now')").execute(pool).await.unwrap();
    sqlx::query("INSERT INTO runtime_run_projects(run_id,project_id,agent_id,origin_conversation_id,root_run_id) VALUES('project-run','p-a','main','tg-origin','root-run')").execute(pool).await.unwrap();
    let project_caller = Caller {
        run: Some("project-run".into()),
        root_run: Some("project-run".into()),
        conversation: Some("project-chat".into()),
        root_conversation: Some("tg-origin".into()),
        project: Some("p-a".into()),
        ..caller.clone()
    };
    let relayed = service
        .create_task(&owner, Some(&project_caller), input("relay", "p-a"))
        .await
        .unwrap();
    assert_eq!(relayed["originConversationId"], "tg-origin");
    let forged = Caller {
        conversation: Some("elsewhere".into()),
        ..caller
    };
    let other = service
        .create_task(&owner, Some(&forged), input("forged", "p-a"))
        .await
        .unwrap();
    let origin: Option<String> =
        sqlx::query_scalar("SELECT origin_conversation_id FROM tasks WHERE task_id=?")
            .bind(other["id"].as_str())
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(origin.is_none());
}
