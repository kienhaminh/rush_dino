use crate::{
    inbox_dispatcher::InboxTask, knowledge_graph::KnowledgeGraphAccess, project_scope::ProjectScope,
};
use sqlx::Row;
use std::{sync::Arc, time::Duration};
use tokio::sync::{watch, Notify};

pub(crate) fn start(
    pool: Arc<sqlx::SqlitePool>,
    graph: Arc<dyn KnowledgeGraphAccess>,
    notify: Arc<Notify>,
    tracer: Arc<crate::tracing::TraceStore>,
    identity: crate::tracing::ModelIdentity,
) -> InboxTask {
    let (stop, mut stopped) = watch::channel(false);
    let task = tokio::spawn(async move {
        loop {
            if *stopped.borrow() {
                break;
            }
            let row = sqlx::query("SELECT q.id, m.id AS message_id, m.content, q.project_id, q.origin_trace_id, m.conversation_id FROM kg_ingestion_queue q JOIN messages m ON m.id=q.message_id WHERE q.attempts < 8 AND q.retry_at <= unixepoch() AND NOT EXISTS (SELECT 1 FROM kg_ingestion_queue earlier JOIN messages em ON em.id=earlier.message_id WHERE em.conversation_id=m.conversation_id AND earlier.id<q.id AND earlier.attempts<8) ORDER BY q.id LIMIT 1")
                .fetch_optional(pool.as_ref()).await;
            match row {
                Ok(Some(row)) => {
                    let id: i64 = row.get("id");
                    let message_id: String = row.get("message_id");
                    let content: String = row.get("content");
                    let project_id: Option<String> = row.get("project_id");
                    let origin_trace_id: String = row.get("origin_trace_id");
                    let conversation_id: String = row.get("conversation_id");
                    let trace = crate::tracing::TraceContext::root(
                        tracer.clone(),
                        uuid::Uuid::new_v4().to_string(),
                        identity.clone(),
                        crate::tracing::SpanStart {
                            attributes: Some(
                                serde_json::json!({"origin_trace_id": origin_trace_id, "message_id": message_id}),
                            ),
                            attribution: crate::tracing::Attribution {
                                conversation_id: Some(conversation_id),
                                project_id: project_id.clone(),
                                ..Default::default()
                            },
                            ..crate::tracing::SpanStart::new(
                                crate::tracing::SpanKind::Request,
                                "knowledge_ingestion",
                            )
                        },
                    );
                    let scope = project_id
                        .map(ProjectScope::Project)
                        .unwrap_or(ProjectScope::Main);
                    let result = tokio::select! {
                        _ = stopped.changed() => { trace.finish_error(Some("server stopping")); break; },
                        result = crate::tracing::scope::within(Some(&trace), graph.ingest_text_retryable("conversation_message", &message_id, &content, Some(&scope))) => result,
                    };
                    match &result {
                        Ok(()) => trace.finish_ok(None),
                        Err(error) => trace.finish_error(Some(&error.to_string())),
                    };
                    let result = match result {
                        Ok(()) => sqlx::query("DELETE FROM kg_ingestion_queue WHERE id=?")
                            .bind(id)
                            .execute(pool.as_ref())
                            .await
                            .map(|_| ()),
                        Err(error) => {
                            tracing::warn!(%error, %message_id, "knowledge ingestion failed; retrying");
                            // Persist the delay so a restart cannot cause a retry storm.
                            let updated = sqlx::query_scalar::<_, i64>("UPDATE kg_ingestion_queue SET retry_at=unixepoch()+MIN(5 * (1 << MIN(attempts, 6)), 300), attempts=attempts+1 WHERE id=? RETURNING attempts")
                                .bind(id).fetch_optional(pool.as_ref()).await;
                            if matches!(&updated, Ok(Some(attempts)) if *attempts >= 8) {
                                tracing::error!(%message_id, "knowledge ingestion quarantined after repeated failures");
                            }
                            updated.map(|_| ())
                        }
                    };
                    if let Err(error) = result {
                        tracing::warn!(%error, "knowledge ingestion queue update failed");
                        tokio::select! { _ = stopped.changed() => break, _ = tokio::time::sleep(Duration::from_secs(5)) => {} }
                    }
                }
                Ok(None) => {
                    tokio::select! { _ = stopped.changed() => break, _ = notify.notified() => {}, _ = tokio::time::sleep(Duration::from_secs(5)) => {} }
                }
                Err(error) => {
                    tracing::warn!(%error, "knowledge ingestion queue read failed");
                    tokio::select! { _ = stopped.changed() => break, _ = tokio::time::sleep(Duration::from_secs(5)) => {} }
                }
            }
        }
    });
    InboxTask { task, stop }
}

#[cfg(test)]
#[path = "engine_kg_ingestion_tests.rs"]
mod tests;
