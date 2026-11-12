use super::*;
use rushdino_common::AppConfig;

async fn setup() -> (tempfile::TempDir, OrchestrationService, String) {
    let home = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&home.path().join("work.db"))
        .await
        .unwrap();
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

#[tokio::test]
async fn agent_task_patch_merges_validates_and_replays_without_reapplying() {
    let (_home, service, owner) = setup().await;
    let caller = agent(Some("p-a"), 0);
    let task = service
        .create_task(&owner, Some(&caller), input("patch-draft", "p-a"))
        .await
        .unwrap();
    let id = task["id"].as_str().unwrap();
    let patch = || {
        serde_json::from_value::<TaskPatch>(json!({
            "commandId": "patch-title", "expectedVersion": 0, "title": " Renamed "
        }))
        .unwrap()
    };
    let changed = service
        .patch_task(&owner, Some(&caller), id, patch())
        .await
        .unwrap();
    assert_eq!(changed["title"], "Renamed");
    assert_eq!(changed["request"], "Ship the release.");
    assert_eq!(changed["criteria"], json!(["Released"]));
    assert_eq!(changed["projectId"], "p-a");
    assert_eq!(changed["version"], 1);
    assert_eq!(changed["replayed"], false);
    let replay = service
        .patch_task(&owner, Some(&caller), id, patch())
        .await
        .unwrap();
    assert_eq!(replay["version"], 1);
    assert_eq!(replay["replayed"], true);
    for (command, expected, fields, code) in [
        ("empty", 1, json!({}), "empty"),
        (
            "stale",
            0,
            json!({"request": "Another request"}),
            "version_conflict",
        ),
        (
            "invalid-final",
            1,
            json!({"workflowSelection": "pinned"}),
            "workflowSelection",
        ),
        (
            "patch-title",
            0,
            json!({"title": "Different"}),
            "command_content_conflict",
        ),
    ] {
        let mut value = json!({"commandId": command, "expectedVersion": expected});
        value
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let error = service
            .patch_task(
                &owner,
                Some(&caller),
                id,
                serde_json::from_value(value).unwrap(),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains(code), "{command}: {error}");
    }
    let cancel: TaskCommand = serde_json::from_value(
        json!({"commandId":"cancel-patched", "expectedVersion":1, "action":"cancel"}),
    )
    .unwrap();
    service
        .command_task(&owner, Some(&caller), id, &cancel)
        .await
        .unwrap();
    let patch = serde_json::from_value(
        json!({"commandId":"after-cancel", "expectedVersion":2, "title":"No"}),
    )
    .unwrap();
    assert!(
        matches!(service.patch_task(&owner, Some(&caller), id, patch).await, Err(AppError::Conflict(code)) if code == "task_not_draft")
    );
}

#[tokio::test]
async fn every_agent_task_write_enforces_compact_definition_limits_not_operator_reads() {
    let (_home, service, owner) = setup().await;
    let caller = agent(Some("p-a"), 0);
    for (name, field, invalid) in [
        ("title", "title", json!("t".repeat(81))),
        ("request", "request", json!("r".repeat(501))),
        (
            "criteria-count",
            "criteria",
            json!(["one", "two", "three", "four", "five", "six"]),
        ),
        ("criteria-length", "criteria", json!(["c".repeat(161)])),
        ("criteria-line", "criteria", json!(["one\ntwo"])),
    ] {
        let mut value = json!({"commandId":name, "expectedVersion":0, "title":"Okay", "request":"Okay", "criteria":["Okay"], "projectId":"p-a"});
        value[field] = invalid;
        assert!(
            service
                .create_task(
                    &owner,
                    Some(&caller),
                    serde_json::from_value(value.clone()).unwrap()
                )
                .await
                .is_err(),
            "{name}"
        );
        let legacy = service
            .create_task(&owner, None, serde_json::from_value(value.clone()).unwrap())
            .await
            .unwrap();
        let id = legacy["id"].as_str().unwrap();
        assert!(service.get_task(&owner, Some(&caller), id).await.is_ok());
        value["commandId"] = json!(format!("update-{name}"));
        assert!(
            service
                .update_task(
                    &owner,
                    Some(&caller),
                    id,
                    serde_json::from_value(value).unwrap()
                )
                .await
                .is_err(),
            "{name}"
        );
        let unchanged_field = if field == "title" { "request" } else { "title" };
        let mut patch = json!({"commandId":format!("patch-{name}"), "expectedVersion":0});
        patch[unchanged_field] = json!("Still legacy");
        let patch = serde_json::from_value(patch).unwrap();
        assert!(
            service
                .patch_task(&owner, Some(&caller), id, patch)
                .await
                .is_err(),
            "final definition: {name}"
        );
    }
    let mut boundary = input("boundaries", "p-a");
    boundary.title = format!(" {} ", "t".repeat(80));
    boundary.request = "界".repeat(500);
    boundary.criteria = vec!["界".repeat(160); 5];
    assert!(service
        .create_task(&owner, Some(&caller), boundary)
        .await
        .is_ok());
}

#[tokio::test]
async fn task_delete_receipt_replays_hidden_outcome_and_rechecks_authorization() {
    let (home, service, owner) = setup().await;
    let caller = agent(Some("p-a"), 0);
    let task = service
        .create_task(&owner, Some(&caller), input("receipt-delete", "p-a"))
        .await
        .unwrap();
    let id = task["id"].as_str().unwrap();
    let request = || TaskDeleteCommand {
        command_id: "delete-once".into(),
        expected_version: 0,
    };
    let deleted = service
        .delete_task_command(&owner, Some(&caller), id, &request())
        .await
        .unwrap();
    assert_eq!(
        deleted,
        json!({"id":id, "deleted":true, "version":1, "replayed":false})
    );
    assert!(service.get_task(&owner, Some(&caller), id).await.is_err());
    let replayed = service
        .delete_task_command(&owner, Some(&caller), id, &request())
        .await
        .unwrap();
    assert_eq!(
        replayed,
        json!({"id":id, "deleted":true, "version":1, "replayed":true})
    );
    let reopened_pool = rushdino_common::db::init_pool(&home.path().join("work.db"))
        .await
        .unwrap();
    let reopened = OrchestrationService::new(
        &AppConfig {
            data_dir: home.path().to_path_buf(),
            ..Default::default()
        },
        &reopened_pool,
    )
    .await
    .unwrap();
    assert_eq!(
        reopened
            .delete_task_command(&owner, Some(&caller), id, &request())
            .await
            .unwrap(),
        replayed
    );
    for denied in [agent(Some("p-b"), 0), agent(Some("p-a"), 1)] {
        assert!(service
            .delete_task_command(&owner, Some(&denied), id, &request())
            .await
            .is_err());
    }
    let changed = TaskDeleteCommand {
        expected_version: 1,
        ..request()
    };
    assert!(
        matches!(service.delete_task_command(&owner, Some(&caller), id, &changed).await, Err(AppError::Conflict(code)) if code == "command_content_conflict")
    );
    let other = service
        .create_task(&owner, Some(&caller), input("another-delete", "p-a"))
        .await
        .unwrap();
    assert!(
        matches!(service.delete_task_command(&owner, Some(&caller), other["id"].as_str().unwrap(), &request()).await, Err(AppError::Conflict(code)) if code == "command_content_conflict")
    );
    assert_eq!(
        service
            .get_task(&owner, Some(&caller), other["id"].as_str().unwrap())
            .await
            .unwrap()["version"],
        0
    );
}

#[tokio::test]
async fn task_command_identity_binds_target_within_owner_and_operation() {
    let (_home, service, owner) = setup().await;
    let first = service
        .create_task(&owner, None, input("identity-a", "p-a"))
        .await
        .unwrap();
    let second = service
        .create_task(&owner, None, input("identity-b", "p-a"))
        .await
        .unwrap();
    let first_id = first["id"].as_str().unwrap();
    let second_id = second["id"].as_str().unwrap();
    let cancel = TaskCommand {
        command_id: "stable".into(),
        expected_version: 0,
        action: "cancel".into(),
        ..Default::default()
    };
    assert_eq!(
        service
            .command_task(&owner, None, first_id, &cancel)
            .await
            .unwrap()["replayed"],
        false
    );
    assert_eq!(
        service
            .command_task(&owner, None, first_id, &cancel)
            .await
            .unwrap()["replayed"],
        true
    );
    assert!(
        matches!(service.command_task(&owner, None, second_id, &cancel).await, Err(AppError::Conflict(code)) if code == "command_content_conflict")
    );
    let patch = serde_json::from_value(
        json!({"commandId":"stable", "expectedVersion":0, "title":"Other operation"}),
    )
    .unwrap();
    service
        .patch_task(&owner, None, second_id, patch)
        .await
        .unwrap();
    let patch = serde_json::from_value(
        json!({"commandId":"stable", "expectedVersion":1, "title":"Wrong target"}),
    )
    .unwrap();
    assert!(
        matches!(service.patch_task(&owner, None, first_id, patch).await, Err(AppError::Conflict(code)) if code == "command_content_conflict")
    );
}

#[tokio::test]
async fn catalog_task_commands_own_caller_scoped_replay_and_compact_projections() {
    let (_home, service, owner) = setup().await;
    let caller = Caller {
        session: Some("session-a".into()),
        ..agent(Some("p-a"), 0)
    };
    let arguments = json!({"projectId":"p-a", "title":"Release", "request":"Ship the release", "criteria":["Released"], "expectedVersion":0});
    let created = service
        .invoke_task_command(
            &owner,
            Some(&caller),
            "task.create",
            "request-1",
            arguments.clone(),
        )
        .await
        .unwrap();
    let id = created["id"].as_str().unwrap();
    assert_eq!(created["state"], "draft");
    assert_eq!(created["replayed"], false);
    assert!(created.get("request").is_none());
    assert_eq!(
        service
            .invoke_task_command(
                &owner,
                Some(&caller),
                "task.create",
                "request-1",
                arguments.clone()
            )
            .await
            .unwrap()["replayed"],
        true
    );
    let other_caller = Caller {
        session: Some("session-b".into()),
        ..caller.clone()
    };
    let independent = service
        .invoke_task_command(
            &owner,
            Some(&other_caller),
            "task.create",
            "request-1",
            arguments,
        )
        .await
        .unwrap();
    assert_ne!(independent["id"], created["id"]);
    assert_eq!(independent["replayed"], false);
    let detail = service
        .invoke_task_command(&owner, Some(&caller), "task.get", "get", json!({"id":id}))
        .await
        .unwrap();
    assert_eq!(detail["request"], "Ship the release");
    assert_eq!(detail["criteria"], json!(["Released"]));
    assert!(detail.get("phases").is_none());
    assert!(detail.get("originConversationId").is_none());
    let updated = service
        .invoke_task_command(
            &owner,
            Some(&caller),
            "task.update",
            "request-1",
            json!({"id":id, "expectedVersion":0, "title":"Ready"}),
        )
        .await
        .unwrap();
    assert_eq!(updated["title"], "Ready");
    assert_eq!(updated["version"], 1);
    let wrong_target = service
        .invoke_task_command(
            &owner,
            Some(&caller),
            "task.update",
            "request-1",
            json!({"id":independent["id"], "expectedVersion":0, "title":"Ready"}),
        )
        .await
        .unwrap_err();
    assert!(matches!(wrong_target, AppError::Conflict(code) if code == "command_content_conflict"));
    let listed = service
        .invoke_task_command(&owner, Some(&caller), "task.list", "list", json!({}))
        .await
        .unwrap();
    assert_eq!(listed["items"].as_array().unwrap().len(), 2);
    assert!(listed["items"][0].get("criteria").is_none());
    let deletion = json!({"id":id,"expectedVersion":1});
    let deleted = service
        .invoke_task_command(
            &owner,
            Some(&caller),
            "task.delete",
            "request-1",
            deletion.clone(),
        )
        .await
        .unwrap();
    assert_eq!(
        deleted,
        json!({"id":id,"deleted":true,"version":2,"replayed":false})
    );
    assert_eq!(
        service
            .invoke_task_command(&owner, Some(&caller), "task.delete", "request-1", deletion)
            .await
            .unwrap()["replayed"],
        true
    );
}

#[tokio::test]
async fn concurrent_task_patches_admit_one_version_without_lost_fields() {
    let (_home, service, owner) = setup().await;
    let caller = agent(Some("p-a"), 0);
    let task = service
        .create_task(&owner, Some(&caller), input("patch-race", "p-a"))
        .await
        .unwrap();
    let id = task["id"].as_str().unwrap();
    let title = json!({"id":id, "expectedVersion":0, "title":"Title winner"});
    let request = json!({"id":id, "expectedVersion":0, "request":"Request winner"});
    let (first, second) = tokio::join!(
        service.invoke_task_command(
            &owner,
            Some(&caller),
            "task.update",
            "title-race",
            title.clone()
        ),
        service.invoke_task_command(
            &owner,
            Some(&caller),
            "task.update",
            "request-race",
            request.clone()
        ),
    );
    let (winner, loser, request_id, arguments, expected_title, expected_request) =
        match (first, second) {
            (Ok(winner), Err(loser)) => (
                winner,
                loser,
                "title-race",
                title,
                "Title winner",
                "Ship the release.",
            ),
            (Err(loser), Ok(winner)) => (
                winner,
                loser,
                "request-race",
                request,
                "Ship it",
                "Request winner",
            ),
            other => panic!("exactly one patch must win: {other:?}"),
        };
    assert_eq!(winner["version"], 1);
    assert!(matches!(loser, AppError::Conflict(code) if code == "version_conflict"));
    let current = service.get_task(&owner, Some(&caller), id).await.unwrap();
    assert_eq!(current["title"], expected_title);
    assert_eq!(current["request"], expected_request);
    assert_eq!(current["criteria"], json!(["Released"]));
    assert_eq!(
        service
            .invoke_task_command(&owner, Some(&caller), "task.update", request_id, arguments)
            .await
            .unwrap()["replayed"],
        true
    );
}

#[tokio::test]
async fn task_patch_distinguishes_explicit_workflow_clear_from_omission() {
    let (_home, service, owner) = setup().await;
    let task = service
        .create_task(&owner, None, input("patch-null", "p-a"))
        .await
        .unwrap();
    let id = task["id"].as_str().unwrap();
    let arguments =
        json!({"id":id,"expectedVersion":0,"title":"Clear workflow","preferredProcessId":null});
    let updated = service
        .invoke_task_command(&owner, None, "task.update", "clear", arguments.clone())
        .await
        .unwrap();
    assert_eq!(updated["version"], 1);
    assert_eq!(
        service
            .invoke_task_command(&owner, None, "task.update", "clear", arguments)
            .await
            .unwrap()["replayed"],
        true
    );
    let omitted = json!({"id":id,"expectedVersion":0,"title":"Clear workflow"});
    assert!(
        matches!(service.invoke_task_command(&owner, None, "task.update", "clear", omitted).await, Err(AppError::Conflict(code)) if code == "command_content_conflict")
    );
    assert!(service
        .invoke_task_command(
            &owner,
            None,
            "task.update",
            "null-title",
            json!({"id":id,"expectedVersion":1,"title":null})
        )
        .await
        .is_err());
}

#[tokio::test]
async fn catalog_task_lifecycle_replays_and_preserves_agent_admission() {
    let (_home, service, owner) = setup().await;
    let caller = agent(Some("p-a"), 0);
    let task = service
        .create_task(&owner, Some(&caller), input("lifecycle", "p-a"))
        .await
        .unwrap();
    let id = task["id"].as_str().unwrap();
    for denied in [
        agent(Some("p-b"), 0),
        agent(Some("p-a"), 1),
        Caller {
            permission_policy: rushdino_agent::caller::PermissionPolicy::FullAccess,
            ..caller.clone()
        },
    ] {
        assert!(service
            .invoke_task_command(
                &owner,
                Some(&denied),
                "task.start",
                "start",
                json!({"id":id,"expectedVersion":0})
            )
            .await
            .is_err());
    }
    let started = service
        .invoke_task_command(
            &owner,
            Some(&caller),
            "task.start",
            "start",
            json!({"id":id,"expectedVersion":0}),
        )
        .await
        .unwrap();
    assert_eq!(
        started,
        json!({"id":id,"title":"Ship it","state":"planning","version":1,"replayed":false})
    );
    assert_eq!(
        service
            .invoke_task_command(
                &owner,
                Some(&caller),
                "task.start",
                "start",
                json!({"id":id,"expectedVersion":0})
            )
            .await
            .unwrap()["replayed"],
        true
    );
    sqlx::query("UPDATE tasks SET state='needs_attention' WHERE owner_id=? AND task_id=?")
        .bind(&owner)
        .bind(id)
        .execute(service.store.pool())
        .await
        .unwrap();
    let resumed = service
        .invoke_task_command(
            &owner,
            Some(&caller),
            "task.resume",
            "resume",
            json!({"id":id,"expectedVersion":1}),
        )
        .await
        .unwrap();
    assert_eq!(resumed["state"], "planning");
    assert_eq!(resumed["version"], 2);
    assert_eq!(resumed["replayed"], false);
    assert_eq!(
        service
            .invoke_task_command(
                &owner,
                Some(&caller),
                "task.resume",
                "resume",
                json!({"id":id,"expectedVersion":1})
            )
            .await
            .unwrap()["replayed"],
        true
    );
    let cancelled = service
        .invoke_task_command(
            &owner,
            Some(&caller),
            "task.cancel",
            "cancel",
            json!({"id":id,"expectedVersion":2}),
        )
        .await
        .unwrap();
    assert_eq!(cancelled["state"], "cancelled");
    assert_eq!(cancelled["version"], 3);
    assert_eq!(cancelled["replayed"], false);
    assert_eq!(
        service
            .invoke_task_command(
                &owner,
                Some(&caller),
                "task.cancel",
                "cancel",
                json!({"id":id,"expectedVersion":2})
            )
            .await
            .unwrap()["replayed"],
        true
    );
}
