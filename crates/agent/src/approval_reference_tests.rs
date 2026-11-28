use super::{capture, load};
use sqlx::SqlitePool;

async fn message(pool: &SqlitePool, id: &str, conversation: &str, content: &str, time: &str) {
    sqlx::query("INSERT INTO messages (id, conversation_id, role, content, created_at) VALUES (?, ?, 'user', ?, ?)")
        .bind(id).bind(conversation).bind(content).bind(time).execute(pool).await.unwrap();
}

async fn save_run(pool: &SqlitePool, id: &str, conversation: &str, value: &serde_json::Value) {
    sqlx::query("INSERT INTO runtime_runs (id,kind,state,session_id,conversation_id,title,input_text,provider,model,created_at,updated_at,review_reference_json) VALUES (?,'assistant','queued',?,?,'title','current','p','m','now','now',?)")
        .bind(id).bind(conversation).bind(conversation).bind(value.to_string()).execute(pool).await.unwrap();
}

#[tokio::test]
async fn snapshot_survives_later_and_backdated_writes_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let pool = rushdino_common::test_db::file_pool(&path).await.unwrap();
    message(&pool, "one", "desktop", "original", "2020").await;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let snapshot = capture(&mut tx, "desktop").await.unwrap();
    tx.commit().await.unwrap();
    save_run(&pool, "run", "desktop", &snapshot).await;
    message(&pool, "later", "desktop", "later", "2022").await;
    message(&pool, "backdated", "desktop", "backdated", "2019").await;
    pool.close().await;
    let pool = rushdino_common::db::open_and_migrate(&path).await.unwrap();
    assert_eq!(
        load(&pool, Some("run"), "current", "main").await.unwrap(),
        Some(snapshot)
    );
    assert!(load(&pool, Some("run"), "different", "main")
        .await
        .unwrap()
        .is_none());
    assert!(load(&pool, Some("run"), "current", "other")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn reference_is_conversation_scoped_and_oversize_is_explicit() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("db.sqlite"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO conversations (id,title,source,created_at,updated_at) VALUES ('other','other','chat','now','now')").execute(&pool).await.unwrap();
    message(&pool, "one", "desktop", "private", "2020").await;
    message(&pool, "other-msg", "other", "other only", "2020").await;
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,tool_calls,created_at) VALUES ('hidden-step','other','assistant','Hidden tool-step proposal is not a visible confirmation target.',?,'2020')")
        .bind(r#"[{"id":"call"}]"#).execute(&pool).await.unwrap();
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let other = capture(&mut tx, "other").await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(other["messages"][0]["content"], "other only");
    assert!(!other.to_string().contains("private"));
    message(&pool, "two", "other", &"x".repeat(10000), "2021").await;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let value = capture(&mut tx, "other").await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(value["status"], "unavailable");
    assert!(!value.to_string().contains("private"));
    assert!(!value.to_string().contains(&"x".repeat(100)));
}

#[tokio::test]
async fn steering_review_reference_is_bounded_without_mutating_the_frozen_grant() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let snapshot = serde_json::json!({"status":"available","reference_only":true,"omitted_older":false,"messages":[]});
    for (run, count, content) in [
        ("small", 24, "stay within scope".to_owned()),
        ("large", 1, "é".repeat(4501)),
    ] {
        save_run(&pool, run, "desktop", &snapshot).await;
        for index in 0..count {
            let id = format!("{run}-{index}");
            message(&pool, &id, "desktop", &content, "now").await;
            sqlx::query("INSERT INTO run_steering(run_id,request_id,message_id) VALUES(?,?,?)")
                .bind(run)
                .bind(&id)
                .bind(&id)
                .execute(&pool)
                .await
                .unwrap();
        }
        let reference = load(&pool, Some(run), "current", "main")
            .await
            .unwrap()
            .unwrap();
        if run == "small" {
            assert_eq!(reference["status"], "available");
            assert_eq!(reference["steering"].as_array().unwrap().len(), 24);
            assert!(reference.to_string().len() <= 9000);
            message(&pool, "overflow", "desktop", "25th input", "now").await;
            sqlx::query("INSERT INTO run_steering(run_id,request_id,message_id) VALUES('small','overflow','overflow')")
                .execute(&pool).await.unwrap();
            assert_eq!(
                load(&pool, Some(run), "current", "main")
                    .await
                    .unwrap()
                    .unwrap()["status"],
                "unavailable"
            );
        } else {
            assert_eq!(reference["status"], "unavailable");
            assert_eq!(reference["reason"], "steering_reference_too_large");
            assert!(!reference.to_string().contains(&"é".repeat(100)));
        }
        let frozen: String =
            sqlx::query_scalar("SELECT review_reference_json FROM runtime_runs WHERE id=?")
                .bind(run)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&frozen).unwrap(),
            snapshot
        );
        let grant: String = sqlx::query_scalar("SELECT input_text FROM runtime_runs WHERE id=?")
            .bind(run)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(grant, "current");
    }
}

#[tokio::test]
async fn only_direct_root_run_can_load_its_saved_reference() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("db.sqlite"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO conversations (id,title,source,created_at,updated_at,parent_id) VALUES ('child','child','session','now','now','desktop')").execute(&pool).await.unwrap();
    let reference = serde_json::json!({"status":"available", "messages": []});
    save_run(&pool, "child-run", "child", &reference).await;
    assert!(load(&pool, Some("child-run"), "current", "main")
        .await
        .unwrap()
        .is_none());
    sqlx::query("INSERT INTO runtime_runs (id,kind,state,session_id,conversation_id,title,input_text,provider,model,created_at,updated_at) VALUES ('relay','assistant','queued','desktop','desktop','title','current','p','m','now','now')").execute(&pool).await.unwrap();
    sqlx::query("UPDATE runtime_runs SET review_reference_json = ?, source = 'ui_action' WHERE id = 'relay'").bind(reference.to_string()).execute(&pool).await.unwrap();
    assert!(load(&pool, Some("relay"), "current", "main")
        .await
        .unwrap()
        .is_none());
    let marked = "[Started by agent worker, not the user]\n\ncurrent";
    sqlx::query("UPDATE runtime_runs SET source = NULL, input_text = ? WHERE id = 'relay'")
        .bind(marked)
        .execute(&pool)
        .await
        .unwrap();
    assert!(load(&pool, Some("relay"), marked, "main")
        .await
        .unwrap()
        .is_none());
    assert!(load(&pool, Some("relay"), "current", "main")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn bounded_window_keeps_whole_newest_messages() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("db.sqlite"))
        .await
        .unwrap();
    for i in 0..30 {
        message(
            &pool,
            &format!("m{i}"),
            "desktop",
            &format!("content {i}"),
            &format!("{i:02}"),
        )
        .await;
    }
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let value = capture(&mut tx, "desktop").await.unwrap();
    assert_eq!(value["omitted_older"], true);
    let messages = value["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 24);
    assert_eq!(messages.first().unwrap()["content"], "content 6");
    assert_eq!(messages.last().unwrap()["content"], "content 29");
}

#[tokio::test]
async fn nested_execution_cannot_borrow_the_roots_reference_by_its_audit_run_id() {
    use crate::{
        caller::{Caller, Turn},
        runtime_context::with_tool_execution_context,
    };
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("db.sqlite"))
        .await
        .unwrap();
    let reference = serde_json::json!({"status":"available","reference_only":true,"omitted_older":false,"messages":[]});
    save_run(&pool, "root", "desktop", &reference).await;
    let root = Caller {
        actor: "main".into(),
        session: Some("desktop".into()),
        conversation: Some("desktop".into()),
        run: Some("root".into()),
        turn: Turn::Main,
        permission_task: Some("current".into()),
        ..Default::default()
    };
    assert_eq!(
        with_tool_execution_context(root.context(), load(&pool, Some("root"), "current", "main"))
            .await
            .unwrap(),
        Some(reference)
    );
    let mut child = root.clone();
    child.run = Some("child".into());
    child.root_run = Some("root".into());
    let mut background = root.clone();
    background.turn = Turn::Background;
    let mut wrong_grant = root.clone();
    wrong_grant.permission_task = Some("different grant".into());
    for caller in [child, background, wrong_grant] {
        assert!(with_tool_execution_context(
            caller.context(),
            load(&pool, Some("root"), "current", "main")
        )
        .await
        .unwrap()
        .is_none());
    }
}

async fn review(
    pool: &SqlitePool,
    id: &str,
    run: &str,
    agent: &str,
    disposition: (&str, &str),
    command: &str,
    completed: &str,
) {
    let (status, outcome) = disposition;
    let assessment =
        (status == "completed").then(|| serde_json::json!({"outcome": outcome}).to_string());
    let evidence = serde_json::json!({"command":command}).to_string();
    sqlx::query("INSERT INTO shell_reviews (id,run_id,agent_id,provider,requested_model,evidence_json,status,assessment_json,created_at,completed_at) VALUES (?,?,?,'p','m',?,?,?,?,?)")
        .bind(id).bind(run).bind(agent).bind(evidence).bind(status).bind(assessment).bind(completed).bind(if status == "completed" { Some(completed) } else { None }).execute(pool).await.unwrap();
}

#[tokio::test]
async fn snapshot_captures_only_latest_same_conversation_root_main_denial() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db.sqlite");
    let pool = rushdino_common::test_db::file_pool(&path).await.unwrap();
    sqlx::query("INSERT INTO conversations (id,title,source,created_at,updated_at) VALUES ('other','other','session','now','now')").execute(&pool).await.unwrap();
    let empty = serde_json::json!({});
    for (id, conv) in [
        ("root", "desktop"),
        ("other-run", "other"),
        ("relay", "desktop"),
        ("child", "desktop"),
        ("background", "desktop"),
    ] {
        save_run(&pool, id, conv, &empty).await;
    }
    sqlx::query("UPDATE runtime_runs SET input_text='[Started by agent main, not the user]' || char(10) || char(10) || 'relay' WHERE id='relay'").execute(&pool).await.unwrap();
    sqlx::query("UPDATE runtime_runs SET parent_run_id='root' WHERE id='child'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE runtime_runs SET source='ui_action' WHERE id='background'")
        .execute(&pool)
        .await
        .unwrap();
    review(
        &pool,
        "old",
        "root",
        "main",
        ("completed", "deny"),
        "old action",
        "2020",
    )
    .await;
    review(
        &pool,
        "chosen",
        "root",
        "main",
        ("completed", "deny"),
        "delete exact ids",
        "2021",
    )
    .await;
    review(
        &pool,
        "allowed",
        "root",
        "main",
        ("completed", "allow"),
        "allowed action",
        "2022",
    )
    .await;
    review(
        &pool,
        "pending",
        "root",
        "main",
        ("pending", "deny"),
        "pending action",
        "2023",
    )
    .await;
    review(
        &pool,
        "other-review",
        "other-run",
        "main",
        ("completed", "deny"),
        "other action",
        "2024",
    )
    .await;
    review(
        &pool,
        "relay-review",
        "relay",
        "main",
        ("completed", "deny"),
        "relay action",
        "2025",
    )
    .await;
    review(
        &pool,
        "child-review",
        "child",
        "main",
        ("completed", "deny"),
        "child action",
        "2026",
    )
    .await;
    review(
        &pool,
        "background-review",
        "background",
        "main",
        ("completed", "deny"),
        "background action",
        "2027",
    )
    .await;
    review(
        &pool,
        "agent-review",
        "root",
        "other",
        ("completed", "deny"),
        "agent action",
        "2028",
    )
    .await;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let snapshot = capture(&mut tx, "desktop").await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        snapshot["previous_denied_action"],
        serde_json::json!({"reference_only":true,"status":"available","review_id":"chosen","run_id":"root","command":"delete exact ids","completed_at":"2021"})
    );
    save_run(&pool, "current-run", "desktop", &snapshot).await;
    review(
        &pool,
        "later",
        "root",
        "main",
        ("completed", "deny"),
        "later action",
        "2030",
    )
    .await;
    review(
        &pool,
        "backdated",
        "root",
        "main",
        ("completed", "deny"),
        "backdated action",
        "2019",
    )
    .await;
    pool.close().await;
    let reopened = rushdino_common::db::open_and_migrate(&path).await.unwrap();
    assert_eq!(
        load(&reopened, Some("current-run"), "current", "main")
            .await
            .unwrap(),
        Some(snapshot)
    );
}

#[tokio::test]
async fn oversized_or_redacted_denied_command_is_explicitly_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let pool = rushdino_common::test_db::file_pool(&dir.path().join("db.sqlite"))
        .await
        .unwrap();
    save_run(&pool, "root", "desktop", &serde_json::json!({})).await;
    review(
        &pool,
        "big",
        "root",
        "main",
        ("completed", "deny"),
        &"x".repeat(1025),
        "2020",
    )
    .await;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let snapshot = capture(&mut tx, "desktop").await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(snapshot["previous_denied_action"]["status"], "unavailable");
    assert!(!snapshot.to_string().contains(&"x".repeat(100)));
    review(
        &pool,
        "redacted",
        "root",
        "main",
        ("completed", "deny"),
        "echo [REDACTED:credential]",
        "2021",
    )
    .await;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let snapshot = capture(&mut tx, "desktop").await.unwrap();
    assert_eq!(snapshot["previous_denied_action"]["status"], "unavailable");
    assert!(snapshot["previous_denied_action"].get("command").is_none());
    tx.commit().await.unwrap();
    review(
        &pool,
        "escaped",
        "root",
        "main",
        ("completed", "deny"),
        &"\n".repeat(700),
        "2022",
    )
    .await;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let snapshot = capture(&mut tx, "desktop").await.unwrap();
    assert_eq!(snapshot["previous_denied_action"]["status"], "unavailable");
    assert!(snapshot.to_string().len() < 10_500);
}
