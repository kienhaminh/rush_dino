//! Failure modes: one bot's or one project's Memory reaching another turn, or an Observation
//! store that cannot be read hiding the records that match.
use std::sync::Arc;

use serde_json::{json, Value};
use sqlx::SqlitePool;

use super::*;
use crate::runtime_context::ToolExecutionContext;

#[tokio::test]
async fn recall_excludes_observations_linked_to_a_personal_instruction() {
    use crate::observations::{Evidence, NewObservation, ObservationKind, Provenance};
    use crate::pinned_instructions::{NewPin, PinScope, PinnedInstructions, TrustedPinSource};

    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    sqlx::query("INSERT INTO conversations(id,title,kind,source,created_at,updated_at) VALUES ('chat','Chat','user','desktop','now','now')")
        .execute(pool.as_ref()).await.unwrap();
    sqlx::query("INSERT INTO messages(id,conversation_id,role,content,created_at) VALUES ('inbox-user:receipt','chat','user','Private rule','now'), ('reply','chat','assistant','Got it','now')")
        .execute(pool.as_ref()).await.unwrap();
    let observations = ObservationStore::new(pool.clone());
    for (label, user_id, message_id, redacted) in [
        ("direct", "receipt", "", false),
        ("transcript", "", "inbox-user:receipt", false),
        ("old summary", "later", "reply", false),
        ("clean follow-up", "later", "reply", true),
        ("still private", "receipt", "reply", true),
        ("independent", "unrelated", "", false),
    ] {
        let evidence = Evidence {
            user_message_id: Some(user_id.into()),
            message_id: Some(message_id.into()),
            derived_from: redacted
                .then(|| "private-pin-context-redacted".into())
                .into_iter()
                .collect(),
            ..Default::default()
        };
        observations
            .append(NewObservation {
                source_id: label.into(),
                provenance: Provenance::User,
                kind: ObservationKind::Correction,
                signal: None,
                content: format!("deploy {label}"),
                evidence,
            })
            .await
            .unwrap();
    }
    PinnedInstructions::new(pool, 2000)
        .create_scoped(
            NewPin {
                text: "Private rule".into(),
                ..Default::default()
            },
            TrustedPinSource {
                bot_id: "alice".into(),
                message_id: "receipt".into(),
                conversation_id: "chat".into(),
            },
            PinScope::Personal("alice".into()),
        )
        .await
        .unwrap();
    let found = MemoryRecall::new(observations)
        .run(&ToolExecutionContext::default(), json!({"query":"deploy"}))
        .await
        .unwrap();
    let found: Value = serde_json::from_str(&found).unwrap();
    let mut results: Vec<_> = found["observations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["content"].as_str().unwrap())
        .collect();
    results.sort_unstable();
    assert_eq!(results, ["deploy clean follow-up", "deploy independent"]);
}

async fn record(pool: &SqlitePool, id: &str, memory_scope: &str, text: &str) {
    sqlx::query(
        "INSERT INTO derived_records (id,kind,subject,attribute,claim_scope,polarity,text,status,created_at,updated_at,memory_scope) \
         VALUES (?1,'memory',?1,'fact','global','positive',?2,'active','now','now',?3)",
    )
    .bind(id)
    .bind(text)
    .bind(memory_scope)
    .execute(pool)
    .await
    .unwrap();
}

async fn found_ids(tool: &MemoryRecall, context: Option<ToolExecutionContext>) -> Vec<String> {
    let ctx = context.unwrap_or_default();
    let output = tool.run(&ctx, json!({"query": "deploy"})).await;
    let output: Value = serde_json::from_str(&output.unwrap()).unwrap();
    let mut ids: Vec<String> = output["memory"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    ids
}

#[tokio::test]
async fn search_returns_only_the_scopes_the_turn_may_recall() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    record(&pool, "general", "general", "We deploy on Fridays.").await;
    record(&pool, "scout", "bot:scout", "Scout checks deploy logs.").await;
    record(&pool, "other-bot", "bot:builder", "Builder deploy secret.").await;
    record(&pool, "p1", "space:p1", "P1 deploy uses fly.").await;
    record(&pool, "p2", "space:p2", "P2 deploy uses vercel.").await;
    sqlx::query(
        "INSERT INTO space_bindings (mission_id, folder, space_id) VALUES ('m1','/tmp/x','p1')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let tool = MemoryRecall::new(ObservationStore::new(pool));

    assert_eq!(found_ids(&tool, None).await, ["general"]);
    let scout_on_p1 = ToolExecutionContext {
        actor_id: "scout".into(),
        mission_id: Some("m1".into()),
        ..Default::default()
    };
    assert_eq!(
        found_ids(&tool, Some(scout_on_p1)).await,
        ["general", "p1", "scout"]
    );
    let main_elsewhere = ToolExecutionContext {
        actor_id: "main".into(),
        mission_id: Some("chat-mission".into()),
        ..Default::default()
    };
    assert_eq!(found_ids(&tool, Some(main_elsewhere)).await, ["general"]);
}

#[tokio::test]
async fn records_survive_an_unreadable_observation_store() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    record(&pool, "tabs", "general", "The user prefers tabs.").await;
    sqlx::query("DROP TABLE observations")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let tool = MemoryRecall::new(ObservationStore::new(pool));
    let output = tool
        .run(&ToolExecutionContext::default(), json!({"query": "tabs"}))
        .await
        .expect("search");
    let output: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(output["memory"][0]["id"], "tabs", "{output}");
    assert_eq!(output["observations"], json!([]), "{output}");
}

/// Failure mode: a search that returns records without their evidence, or leaves out the
/// Observations dreams have not consolidated yet.
#[tokio::test]
async fn memory_search_returns_records_and_unconsolidated_observations() {
    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    sqlx::query(
        "INSERT INTO derived_records (id,kind,subject,attribute,claim_scope,polarity,text,evidence_json,status,created_at,updated_at) \
         VALUES ('g','memory','prices','currency','global','positive','The user writes prices in euros.','[\"o1\"]','active','now','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO observations (id,source_id,provenance,kind,content,evidence_json,created_at) \
         VALUES ('o1','source-1','user','correction','Prices use euros.', \
                 '{\"conversationId\":\"chat-1\",\"messageId\":\"message-1\"}','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    let tool = MemoryRecall::new(ObservationStore::new(pool));
    let found: Value = serde_json::from_str(
        &tool
            .run(&ToolExecutionContext::default(), json!({"query": "prices"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert_eq!(found["memory"][0]["id"], "g", "{found}");
    assert_eq!(found["memory"][0]["evidence"], json!(["o1"]));
    assert_eq!(
        found["observations"][0]["evidence"]["conversationId"],
        "chat-1"
    );
    assert_eq!(
        found["observations"][0]["evidence"]["messageId"],
        "message-1"
    );
    assert_eq!(found["memory"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn search_isolates_source_failures_and_hides_private_state_in_channels() {
    use crate::agent_task_memory::{AgentTaskMemory, TaskEntry};
    use crate::pinned_instructions::{NewPin, PinScope, PinnedInstructions, TrustedPinSource};

    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    record(
        &pool,
        "private-memory",
        "general",
        "deploy workspace secret",
    )
    .await;
    let task_memory = AgentTaskMemory::new(pool.clone());
    task_memory
        .save_bot_memory("main", "deploy private note", "self")
        .await
        .unwrap();
    task_memory
        .append_task(
            "main",
            TaskEntry {
                mission_id: None,
                space_id: None,
                task: "deploy task",
                outcome: "done",
            },
        )
        .await
        .unwrap();
    PinnedInstructions::new(pool.clone(), 2000)
        .create_scoped(
            NewPin {
                text: "deploy private pin".into(),
                ..Default::default()
            },
            TrustedPinSource {
                bot_id: "main".into(),
                message_id: "request".into(),
                conversation_id: "chat".into(),
            },
            PinScope::Personal("main".into()),
        )
        .await
        .unwrap();
    sqlx::query("DROP TABLE bot_self_rules")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let recall = MemoryRecall::new(ObservationStore::new(pool));
    let home = ToolExecutionContext {
        actor_id: "main".into(),
        ..Default::default()
    };
    let result: Value =
        serde_json::from_str(&recall.run(&home, json!({"query":"deploy"})).await.unwrap()).unwrap();
    assert_eq!(result["self"]["notes"]["text"], "deploy private note");
    assert_eq!(result["tasks"][0]["task"], "deploy task");
    assert_eq!(result["instructions"][0]["text"], "deploy private pin");
    assert!(result["errors"]
        .as_array()
        .unwrap()
        .contains(&json!("self_rules")));
    let channel = ToolExecutionContext {
        conversation_id: Some("channel-public".into()),
        ..home
    };
    let result: Value = serde_json::from_str(
        &recall
            .run(&channel, json!({"query":"deploy"}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(result["self"].is_null());
    assert!(result["tasks"].as_array().unwrap().is_empty());
    assert!(result["instructions"].as_array().unwrap().is_empty());
    assert!(result["memory"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn search_memory_falls_back_to_conversation_space_and_clips_long_self_notes() {
    use crate::agent_task_memory::AgentTaskMemory;

    let pool = Arc::new(rushdino_common::test_db::memory_pool().await.unwrap());
    sqlx::query(
        "INSERT INTO spaces (id, name, path, created_at, updated_at) \
         VALUES ('sp-alpha', 'Alpha', '/tmp/alpha', 'now', 'now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO conversations (id, title, kind, source, created_at, updated_at) \
         VALUES ('chat-sp', 'Alpha chat', 'user', 'desktop', 'now', 'now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id, created_at, updated_at) \
         VALUES ('sf-alpha', 'sp-alpha', 'spec.md', 'chat-sp', 'm-sp-alpha', 'now', 'now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    record(
        &pool,
        "alpha-mem",
        "space:sp-alpha",
        "Alpha deploy uses blue-green.",
    )
    .await;

    let long_note = format!("{} deploy needle {}", "a".repeat(2000), "b".repeat(2000));
    AgentTaskMemory::new(pool.clone())
        .save_bot_memory("main", &long_note, "self")
        .await
        .unwrap();

    let recall = MemoryRecall::new(ObservationStore::new(pool));
    let ctx = ToolExecutionContext {
        actor_id: "main".into(),
        conversation_id: Some("chat-sp".into()),
        mission_id: None,
        ..Default::default()
    };
    let out: Value =
        serde_json::from_str(&recall.run(&ctx, json!({"query": "deploy"})).await.unwrap()).unwrap();
    assert_eq!(out["memory"][0]["id"], "alpha-mem", "{out}");
    assert_eq!(out["self"]["notes"]["truncated"], true, "{out}");
    let snippet = out["self"]["notes"]["text"].as_str().unwrap();
    assert!(snippet.contains("deploy needle"), "{snippet}");
    assert!(snippet.chars().count() < 1000, "{snippet}");
}
