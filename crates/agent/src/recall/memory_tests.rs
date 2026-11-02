//! Failure mode: an Observation store that cannot be read fails the whole search, hiding the
//! memory files that match.
use std::sync::Arc;

use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::*;

#[tokio::test]
async fn file_results_survive_an_unreadable_observation_store() {
    let home = tempfile::tempdir().expect("home");
    std::fs::write(home.path().join("MEMORY.md"), "The user prefers tabs.\n").unwrap();
    // No migrations: the observations table does not exist, so its query fails.
    let pool = SqlitePool::connect(":memory:").await.expect("sqlite");
    let tool = MemoryRecall::new(
        Arc::new(MemoryManager::new(home.path().to_path_buf())),
        ObservationStore::new(Arc::new(pool)),
        None,
    );
    let output = tool.run(json!({"query": "tabs"})).await.expect("search");
    let output: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(
        output["global"]["files"][0]["path"], "MEMORY.md",
        "{output}"
    );
    assert_eq!(output["global"]["observations"], json!([]), "{output}");
    assert!(output.get("project").is_none(), "{output}");
}

/// Failure modes: a Project's Memory read as global Memory, another Project's Memory leaking
/// into this one, or a search outside any Project missing Project Memory or merging Projects.
#[tokio::test]
async fn memory_comes_in_separate_project_and_global_layers() {
    let home = tempfile::tempdir().expect("home");
    let pool = Arc::new(
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    sqlx::query(
        "INSERT INTO projects (id,name,created_at,updated_at) \
         VALUES ('p1','Billing','now','now'), ('p2','Shop','now','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    for (id, scope, text) in [
        ("g", "global", "The user writes prices in euros."),
        ("a", "p1", "Billing prices are shown in dollars."),
        ("b", "p2", "Shop prices are shown in yen."),
    ] {
        sqlx::query(
            "INSERT INTO derived_records (id,scope,kind,subject,attribute,claim_scope,polarity,text,evidence_json,status,created_at,updated_at) \
             VALUES (?,?,'memory','prices','currency',?,'positive',?,?,'active','now','now')",
        )
        .bind(id)
        .bind(scope)
        .bind(scope)
        .bind(text)
        .bind(if id == "a" { "[\"o1\"]" } else { "[]" })
        .execute(pool.as_ref())
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO observations (id,source_id,project_id,provenance,kind,content,evidence_json,created_at) \
         VALUES ('o1','source-1','p1','user','correction','Billing prices use dollars.', \
                 '{\"conversationId\":\"chat-1\",\"messageId\":\"message-1\"}','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let tool = MemoryRecall::new(
        Arc::new(MemoryManager::new(home.path().to_path_buf())),
        ObservationStore::new(pool),
        None,
    );
    let in_project = |args: Value| {
        project_scope::within(
            Some(project_scope::ProjectScope::Project("p1".into())),
            tool.run(args),
        )
    };

    let both: Value =
        serde_json::from_str(&in_project(json!({"query": "prices"})).await.unwrap()).unwrap();
    assert_eq!(both["project"]["name"], "Billing", "{both}");
    assert_eq!(both["project"]["memory"][0]["id"], "a", "{both}");
    assert_eq!(both["project"]["memory"][0]["evidence"], json!(["o1"]));
    assert_eq!(
        both["project"]["observations"][0]["evidence"]["conversationId"],
        "chat-1"
    );
    assert_eq!(
        both["project"]["observations"][0]["evidence"]["messageId"],
        "message-1"
    );
    assert_eq!(both["project"]["memory"].as_array().unwrap().len(), 1);
    assert_eq!(both["global"]["memory"][0]["id"], "g", "{both}");
    assert_eq!(both["global"]["memory"].as_array().unwrap().len(), 1);
    assert!(
        !both.to_string().contains("yen"),
        "another Project leaked: {both}"
    );
    assert!(both["precedence"].is_string());

    let project_only: Value = serde_json::from_str(
        &in_project(json!({"query": "prices", "layer": "project"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(project_only.get("global").is_none(), "{project_only}");

    let outside: Value =
        serde_json::from_str(&tool.run(json!({"query": "prices"})).await.unwrap()).unwrap();
    // Outside any Project the harness finds every Project's Memory, each in its own layer.
    assert!(outside.get("project").is_none(), "{outside}");
    assert_eq!(outside["global"]["memory"][0]["id"], "g");
    let projects: Vec<(String, String)> = outside["projects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|layer| {
            assert_eq!(layer["memory"].as_array().unwrap().len(), 1, "{layer}");
            (
                layer["projectId"].as_str().unwrap().to_owned(),
                layer["memory"][0]["id"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    assert_eq!(
        projects,
        [
            ("p1".to_owned(), "a".to_owned()),
            ("p2".to_owned(), "b".to_owned())
        ],
        "{outside}"
    );
    assert_eq!(outside["projects"][0]["name"], "Billing");
    assert!(outside["precedence"].is_string());
    let projects_only: Value = serde_json::from_str(
        &tool
            .run(json!({"query": "prices", "layer": "project"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(projects_only.get("global").is_none(), "{projects_only}");
    assert_eq!(projects_only["projects"].as_array().unwrap().len(), 2);

    // A shared Telegram group is read by other people: it gets no Project Memory.
    let pool = tool.observations.pool().clone();
    sqlx::query("INSERT INTO conversations (id,title,created_at,updated_at,kind,owner_id,source) VALUES ('group','Group','now','now','user','local','telegram')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    sqlx::query("INSERT INTO telegram_group_bindings (bot_id,chat_id,conversation_id,title,created_at) VALUES (1,2,'group','Group','now')")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let in_group = crate::tools::bash::ToolExecutionContext {
        actor_id: "main".into(),
        session_id: None,
        conversation_id: Some("group".into()),
        run_id: None,
        delegation_depth: 0,
        turn: crate::caller::Turn::Agent,
        permission_policy: crate::caller::PermissionPolicy::default(),
        permission_task: None,
        workspace_override: None,
        root_run_id: None,
        root_chat: None,
        parent_context: None,
        ws_event_tx: None,
    };
    let group: Value = serde_json::from_str(
        &crate::tools::bash::with_tool_execution_context(
            in_group,
            tool.run(json!({"query": "prices"})),
        )
        .await
        .unwrap(),
    )
    .unwrap();
    assert!(group.get("projects").is_none(), "{group}");
    assert!(!group.to_string().contains("dollars"), "{group}");
    assert!(!group.to_string().contains("message-1"), "{group}");
}
