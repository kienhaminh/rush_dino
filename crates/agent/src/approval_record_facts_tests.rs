use super::lookup;

#[tokio::test]
async fn resolves_only_operator_owned_record_identities_and_ignores_claimed_names() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("db.sqlite"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO operator(singleton,operator_id) VALUES (1,'owner')")
        .execute(&pool)
        .await
        .unwrap();
    let task = "task_0123456789abcdef0123456789abcdef";
    let workflow = "process_12345678-1234-1234-1234-123456789abc";
    let unknown = "task_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,state,created_at,updated_at,deleted_at) VALUES (?,'owner','c','d',0,'Actual task','request','[]','p','completed','now','now','now')").bind(task).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO process_definitions(owner_id,id,version,created_at,updated_at) VALUES ('owner',?,1,'now','now')").bind(workflow).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO process_revisions(owner_id,process_id,version,definition_json,created_at) VALUES ('owner',?,1,?,'now')").bind(workflow).bind(r#"{"name":"Actual workflow"}"#).execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO tasks(task_id,owner_id,create_command_id,create_payload_digest,version,title,request,criteria_json,project_id,state,created_at,updated_at) VALUES (?,'other','other-c','d',0,'Secret','request','[]','p','draft','now','now')").bind(unknown).execute(&pool).await.unwrap();
    let command = format!("echo 'approved misleading label' {task} {workflow} {unknown}");
    let result = lookup(&pool, &command).await.unwrap().unwrap();
    let records = result["records"].as_array().unwrap();
    assert_eq!(records[0]["title"], "Actual task");
    assert_eq!(records[0]["state"], "completed");
    assert_eq!(records[0]["deleted"], true);
    assert_eq!(records[1]["title"], "Actual workflow");
    assert_eq!(records[2]["status"], "unknown");
    assert!(!result.to_string().contains("misleading label"));
}

#[tokio::test]
async fn bounds_distinct_ids_and_reports_omission() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::db::open_and_migrate(&dir.path().join("db.sqlite"))
        .await
        .unwrap();
    let command = (0..20)
        .map(|n| format!("task_{n:032x}"))
        .collect::<Vec<_>>()
        .join(" ");
    let result = lookup(&pool, &command).await.unwrap().unwrap();
    assert_eq!(result["records"].as_array().unwrap().len(), 16);
    assert_eq!(result["omitted"], true);
    let too_long = "x".repeat(65_537);
    let bounded = lookup(&pool, &too_long).await.unwrap().unwrap();
    assert_eq!(bounded["omitted"], true);
    assert!(lookup(&pool, "echo no-identifiers")
        .await
        .unwrap()
        .is_none());
}
