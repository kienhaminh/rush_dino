use super::*;
use rushdino_common::AppConfig;

#[tokio::test]
async fn deletion_preserves_history_and_refuses_stale_or_referenced_definitions() {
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
    let owner = service.graph_owner().unwrap();
    let definition = json!({"id":"p", "version":1, "name":"Plan", "purpose":"purpose", "instructions":"instructions", "completionCriteria":["done"], "enabled":true, "maxNodes":1, "reviewState":"draft", "createdAt":"now", "updatedAt":"now"});
    sqlx::query("INSERT INTO process_definitions VALUES (?, 'p', 1, 'now', 'now', NULL)")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO process_revisions VALUES (?, 'p', 1, ?, 'now')")
        .bind(owner)
        .bind(definition.to_string())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO process_approvals VALUES (?, 'p', 1, 'now')")
        .bind(owner)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO process_definitions VALUES ('other', 'p', 1, 'now', 'now', 'now')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO cron_jobs(id,name,description,schedule_kind,schedule_payload,target_kind,target_payload,created_at,updated_at) VALUES('other-owner','s','','every','{}','task',?, 'now','now')")
        .bind(json!({"kind":"task","workflow_id":"p"}).to_string()).execute(&pool).await.unwrap();
    sqlx::query("DELETE FROM cron_jobs WHERE id='other-owner'")
        .execute(&pool)
        .await
        .unwrap();
    assert!(matches!(
        service.process_delete(owner, None, "p", 2).await,
        Err(AppError::Conflict(_))
    ));
    assert!(matches!(
        service.process_delete("other", None, "p", 1).await,
        Err(AppError::NotFound(_))
    ));
    let caller = rushdino_agent::caller::Caller {
        actor: "agent".into(),
        ..Default::default()
    };
    assert!(matches!(
        service.process_delete(owner, Some(&caller), "p", 1).await,
        Err(AppError::Refused { .. })
    ));
    sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,preferred_process_id,state,created_at,updated_at) VALUES('t',?,'c','d',0,'title','request','[]','project','p','draft','now','now')").bind(owner).execute(&pool).await.unwrap();
    assert!(matches!(
        service.process_delete(owner, None, "p", 1).await,
        Err(AppError::Conflict(_))
    ));
    sqlx::query(
        "UPDATE tasks SET preferred_process_id=NULL,state='needs_attention' WHERE task_id='t'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO task_preparations(task_id,owner_id,idea,context_json,state,proposal_json,created_at,updated_at) VALUES('t',?,'idea','[]','proposed',?,'now','now')")
        .bind(owner).bind(json!({"processId":"p"}).to_string()).execute(&pool).await.unwrap();
    assert!(matches!(
        service.process_delete(owner, None, "p", 1).await,
        Err(AppError::Conflict(_))
    ));
    sqlx::query("UPDATE tasks SET preferred_process_id='p',state='completed' WHERE task_id='t'")
        .execute(&pool)
        .await
        .unwrap();
    for (task, phase, selected, catalog) in [
        ("selected", "phase-selected", Some(json!({"id":"p"})), None),
        (
            "catalog",
            "phase-catalog",
            None,
            Some(json!([{"id":"p","enabled":true,"mode":"fixed","reviewState":"approved"}])),
        ),
    ] {
        sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,state,created_at,updated_at) VALUES(?,?,?,'d',0,'title','request','[]','project','planning','now','now')")
            .bind(task).bind(owner).bind(task).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,process_snapshot_json,catalog_snapshot_json,state,created_at,updated_at) VALUES(?,?,?,0,?,?,'planning','now','now')")
            .bind(phase).bind(owner).bind(task).bind(selected.map(|v| v.to_string())).bind(catalog.map(|v| v.to_string())).execute(&pool).await.unwrap();
        assert!(
            matches!(
                service.process_delete(owner, None, "p", 1).await,
                Err(AppError::Conflict(_))
            ),
            "active {task} snapshot must block deletion"
        );
        sqlx::query("UPDATE tasks SET state='completed' WHERE task_id=?")
            .bind(task)
            .execute(&pool)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO cron_jobs(id,name,description,schedule_kind,schedule_payload,target_kind,target_payload,created_at,updated_at) VALUES('s','s','','every','{}','task',?, 'now','now')").bind(json!({"kind":"task","workflow_id":"p"}).to_string()).execute(&pool).await.unwrap();
    assert!(matches!(
        service.process_delete(owner, None, "p", 1).await,
        Err(AppError::Conflict(_))
    ));
    sqlx::query("DELETE FROM cron_jobs WHERE id='s'")
        .execute(&pool)
        .await
        .unwrap();
    for (task, selection, preferred, selected) in [
        ("adaptive", "adaptive", None, None),
        (
            "pinned",
            "pinned",
            Some("different"),
            Some(json!({"id":"different"})),
        ),
        (
            "auto-selected",
            "auto",
            None,
            Some(json!({"id":"different"})),
        ),
    ] {
        sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,preferred_process_id,workflow_selection,state,created_at,updated_at) VALUES(?,?,?,'d',0,'title','request','[]','project',?,?,'running','now','now')")
            .bind(task).bind(owner).bind(task).bind(preferred).bind(selection).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,process_snapshot_json,catalog_snapshot_json,state,created_at,updated_at) VALUES(?,?,?,0,?,?,'running','now','now')")
            .bind(task).bind(owner).bind(task).bind(selected.map(|v| v.to_string())).bind(json!([{"id":"p"}]).to_string()).execute(&pool).await.unwrap();
    }
    sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,workflow_selection,state,created_at,updated_at) VALUES('retry',?,'retry','d',0,'title','request','[]','project','auto','running','now','now')")
        .bind(owner).execute(&pool).await.unwrap();
    for (phase, ordinal, catalog) in [
        (
            "retry-old",
            0,
            json!([{"id":"p","enabled":true,"mode":"fixed","reviewState":"approved"}]),
        ),
        (
            "retry-new",
            1,
            json!([{"id":"p","enabled":false,"mode":"fixed","reviewState":"approved"}]),
        ),
    ] {
        sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,catalog_snapshot_json,state,created_at,updated_at) VALUES(?,?,'retry',?,?,'planning','now','now')")
            .bind(phase).bind(owner).bind(ordinal).bind(catalog.to_string()).execute(&pool).await.unwrap();
    }
    for (task, item) in [
        (
            "draft-auto",
            json!({"id":"p","enabled":true,"mode":"fixed","reviewState":"draft"}),
        ),
        (
            "adaptive-auto",
            json!({"id":"p","enabled":true,"mode":"adaptive","reviewState":"approved"}),
        ),
    ] {
        sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,workflow_selection,state,created_at,updated_at) VALUES(?,?,?,'d',0,'title','request','[]','project','auto','planning','now','now')")
            .bind(task).bind(owner).bind(task).execute(&pool).await.unwrap();
        sqlx::query("INSERT INTO task_phases(phase_id,owner_id,task_id,ordinal,catalog_snapshot_json,state,created_at,updated_at) VALUES(?,?,?,0,?,'planning','now','now')")
            .bind(task).bind(owner).bind(task).bind(json!([item]).to_string()).execute(&pool).await.unwrap();
    }
    service.process_delete(owner, None, "p", 1).await.unwrap();
    let stale_schedule = sqlx::query("INSERT INTO cron_jobs(id,name,description,schedule_kind,schedule_payload,target_kind,target_payload,created_at,updated_at) VALUES('late','s','','every','{}','task',?, 'now','now')").bind(json!({"kind":"task","workflow_id":"p"}).to_string()).execute(&pool).await;
    assert!(
        stale_schedule.is_err(),
        "a schedule validated before deletion cannot be inserted afterward"
    );
    assert!(service.process_list(owner).await.unwrap().is_empty());
    assert!(matches!(
        service.process_delete(owner, None, "p", 1).await,
        Err(AppError::NotFound(_))
    ));
    assert!(service.process_approve(owner, "p", 1).await.is_err());
    let retained: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM process_revisions JOIN process_approvals USING(owner_id,process_id,version) WHERE owner_id=? AND process_id='p'").bind(owner).fetch_one(&pool).await.unwrap();
    assert_eq!(retained, 1);
    let preferred: String =
        sqlx::query_scalar("SELECT preferred_process_id FROM tasks WHERE task_id='t'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(preferred, "p");
}
