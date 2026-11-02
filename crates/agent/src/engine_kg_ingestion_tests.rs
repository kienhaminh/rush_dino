use std::{
    collections::HashSet,
    sync::{Arc, Mutex},
    time::Duration,
};

use async_trait::async_trait;
use rushdino_common::{AppError, Result};
use serde_json::Value;
use sqlx::{sqlite::SqlitePoolOptions, SqlitePool};
use tokio::sync::Notify;

use crate::{knowledge_graph::KnowledgeGraphAccess, project_scope::ProjectScope};

#[derive(Default)]
struct Graph {
    calls: Mutex<Vec<(String, String, Option<ProjectScope>)>>,
    fail_once: Mutex<HashSet<String>>,
    block: Mutex<HashSet<String>>,
    called: Notify,
}

#[async_trait]
impl KnowledgeGraphAccess for Graph {
    async fn ingest_text(
        &self,
        source_type: &str,
        source_ref: &str,
        text: &str,
        scope: Option<&ProjectScope>,
    ) -> Result<()> {
        assert_eq!(source_type, "conversation_message");
        self.calls
            .lock()
            .unwrap()
            .push((source_ref.to_owned(), text.to_owned(), scope.cloned()));
        self.called.notify_one();
        if self.fail_once.lock().unwrap().remove(source_ref) {
            return Err(AppError::Agent("temporary extraction failure".into()));
        }
        let blocked = self.block.lock().unwrap().contains(source_ref);
        if blocked {
            std::future::pending::<()>().await;
        }
        Ok(())
    }
    async fn facts_for_prompt(
        &self,
        _: &str,
        _: Option<&ProjectScope>,
        _: usize,
    ) -> Result<Vec<String>> {
        Ok(vec![])
    }
    async fn facts_as_json(&self, _: &str, _: Option<&ProjectScope>, _: usize) -> Result<Value> {
        Ok(Value::Null)
    }
}

async fn pool() -> Arc<SqlitePool> {
    let pool = Arc::new(
        SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap(),
    );
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    pool
}

async fn enqueue(pool: &SqlitePool, conversation: &str, message: &str, project: Option<&str>) {
    sqlx::query("INSERT OR IGNORE INTO conversations (id,title,source,created_at,updated_at) VALUES (?,?,'web','now','now')")
        .bind(conversation).bind(conversation).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,'now')")
        .bind(message).bind(conversation).bind(format!("text {message}")).execute(pool).await.unwrap();
    sqlx::query("INSERT INTO kg_ingestion_queue (message_id,project_id,origin_trace_id) VALUES (?,?,'trace')")
        .bind(message).bind(project).execute(pool).await.unwrap();
}

fn start(pool: &Arc<SqlitePool>, graph: &Arc<Graph>) -> crate::inbox_dispatcher::InboxTask {
    super::start(
        pool.clone(),
        graph.clone(),
        Arc::new(Notify::new()),
        crate::tracing::TraceStore::disabled(pool.clone()),
        Default::default(),
    )
}

async fn wait_for(mut predicate: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(3), async {
        while !predicate().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("worker did not reach expected state");
}

async fn stop(worker: crate::inbox_dispatcher::InboxTask) {
    worker.stop.send(true).unwrap();
    tokio::time::timeout(Duration::from_secs(3), worker.task)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn retry_delays_only_its_conversation_and_retains_scope_and_order() {
    let pool = pool().await;
    sqlx::query(
        "INSERT INTO projects (id,name,created_at,updated_at) VALUES ('p','project','now','now')",
    )
    .execute(pool.as_ref())
    .await
    .unwrap();
    enqueue(&pool, "a", "first", Some("p")).await;
    enqueue(&pool, "a", "second", Some("p")).await;
    enqueue(&pool, "b", "other", None).await;
    let graph = Arc::new(Graph::default());
    graph.fail_once.lock().unwrap().insert("first".into());
    let worker = start(&pool, &graph);
    wait_for(async || {
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM kg_ingestion_queue WHERE message_id='other'")
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        count == 0
    })
    .await;
    let state: (i64, i64) = sqlx::query_as(
        "SELECT attempts, retry_at > unixepoch() FROM kg_ingestion_queue WHERE message_id='first'",
    )
    .fetch_one(pool.as_ref())
    .await
    .unwrap();
    assert_eq!(state, (1, 1));
    assert_eq!(
        *graph.calls.lock().unwrap(),
        vec![
            (
                "first".into(),
                "text first".into(),
                Some(ProjectScope::Project("p".into()))
            ),
            (
                "other".into(),
                "text other".into(),
                Some(ProjectScope::Main)
            ),
        ]
    );
    stop(worker).await;
    sqlx::query("UPDATE kg_ingestion_queue SET retry_at=0 WHERE message_id='first'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let worker = start(&pool, &graph);
    wait_for(async || {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM kg_ingestion_queue")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        count == 0
    })
    .await;
    stop(worker).await;
    let calls = graph.calls.lock().unwrap();
    assert_eq!(
        calls.iter().map(|call| call.0.as_str()).collect::<Vec<_>>(),
        vec!["first", "other", "first", "second"]
    );
    assert_eq!(calls[3].2, Some(ProjectScope::Project("p".into())));
}

#[tokio::test]
async fn shutdown_preserves_inflight_work_for_restart_and_completed_work_is_not_replayed() {
    let pool = pool().await;
    enqueue(&pool, "a", "pending", None).await;
    let graph = Arc::new(Graph::default());
    graph.block.lock().unwrap().insert("pending".into());
    let worker = start(&pool, &graph);
    wait_for(async || !graph.calls.lock().unwrap().is_empty()).await;
    stop(worker).await;
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM kg_ingestion_queue")
        .fetch_one(pool.as_ref())
        .await
        .unwrap();
    assert_eq!(count, 1);
    graph.block.lock().unwrap().clear();
    let worker = start(&pool, &graph);
    wait_for(async || {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM kg_ingestion_queue")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        count == 0
    })
    .await;
    stop(worker).await;
    // A later item proves the restarted worker has scanned the queue.
    enqueue(&pool, "b", "barrier", None).await;
    let worker = start(&pool, &graph);
    wait_for(async || {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM kg_ingestion_queue")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
        count == 0
    })
    .await;
    stop(worker).await;
    let calls = graph.calls.lock().unwrap();
    assert_eq!(
        calls.iter().map(|call| call.0.as_str()).collect::<Vec<_>>(),
        vec!["pending", "pending", "barrier"]
    );
}

#[tokio::test]
async fn repeated_failure_quarantines_work_and_unblocks_its_conversation() {
    let pool = pool().await;
    enqueue(&pool, "a", "poison", None).await;
    enqueue(&pool, "a", "next", None).await;
    sqlx::query("UPDATE kg_ingestion_queue SET attempts=7 WHERE message_id='poison'")
        .execute(pool.as_ref())
        .await
        .unwrap();
    let graph = Arc::new(Graph::default());
    graph.fail_once.lock().unwrap().insert("poison".into());
    let worker = start(&pool, &graph);
    wait_for(async || {
        let count: i64 =
            sqlx::query_scalar("SELECT COUNT(*) FROM kg_ingestion_queue WHERE message_id='next'")
                .fetch_one(pool.as_ref())
                .await
                .unwrap();
        count == 0
    })
    .await;
    stop(worker).await;
    let attempts: i64 =
        sqlx::query_scalar("SELECT attempts FROM kg_ingestion_queue WHERE message_id='poison'")
            .fetch_one(pool.as_ref())
            .await
            .unwrap();
    assert_eq!(attempts, 8);
    assert_eq!(
        graph
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|call| call.0.as_str())
            .collect::<Vec<_>>(),
        vec!["poison", "next"]
    );
}
