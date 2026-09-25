use super::super::WorkStore;
use super::*;
use serde_json::json;
use sqlx::Row;

impl WorkStore {
    pub(crate) async fn is_graph_work(&self, owner: &str, work: &str) -> Result<bool, StoreError> {
        Ok(sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_graph_revisions WHERE owner_id=? AND work_id=?)").bind(owner).bind(work).fetch_one(&self.pool).await?)
    }

    pub(crate) async fn graph_list(
        &self,
        owner: &str,
        conversation: Option<&str>,
    ) -> Result<Value, StoreError> {
        let rows=sqlx::query("SELECT w.work_id,w.conversation_id,w.state,w.reason,w.work_version,w.revision_id,w.created_at,w.updated_at,g.graph_json FROM orchestration_works w JOIN orchestration_graph_revisions g ON g.revision_id=w.revision_id WHERE w.owner_id=? AND (? IS NULL OR w.conversation_id=?) ORDER BY w.created_at DESC,w.work_id LIMIT 200")
            .bind(owner).bind(conversation).bind(conversation).fetch_all(&self.pool).await?;
        let items=rows.into_iter().map(|row| {
            let graph:WorkflowGraph=serde_json::from_str(&row.get::<String,_>("graph_json")).map_err(|_|StoreError::Corrupt("graph"))?;
            Ok(json!({"workId":row.get::<String,_>("work_id"),"objective":graph.objective,"state":row.get::<String,_>("state"),"reason":row.get::<String,_>("reason"),"workVersion":row.get::<i64,_>("work_version"),"revisionId":row.get::<String,_>("revision_id"),"conversationId":row.get::<Option<String>,_>("conversation_id"),"createdAt":row.get::<String,_>("created_at"),"updatedAt":row.get::<String,_>("updated_at")}))
        }).collect::<Result<Vec<_>,StoreError>>()?;
        Ok(json!({"items":items}))
    }

    pub(crate) async fn graph_get(&self, owner: &str, work: &str) -> Result<Value, StoreError> {
        let mut tx = self.pool.begin().await?;
        let row=sqlx::query("SELECT w.* FROM orchestration_works w JOIN orchestration_graph_revisions g ON g.revision_id=w.revision_id WHERE w.owner_id=? AND w.work_id=?").bind(owner).bind(work).fetch_optional(&mut *tx).await?.ok_or(StoreError::NotFound)?;
        let revision: String = row.get("revision_id");
        let graph = commands::load_graph(&mut tx, &revision).await?;
        let rows=sqlx::query("SELECT * FROM orchestration_graph_attempts WHERE owner_id=? AND work_id=? ORDER BY started_at,attempt_id").bind(owner).bind(work).fetch_all(&mut *tx).await?;
        let pending = rows
            .iter()
            .any(|r| matches!(r.get::<String, _>("status").as_str(), "running" | "unknown"));
        let state: String = row.get("state");
        let reason: String = row.get("reason");
        let mut actions = Vec::new();
        if matches!(state.as_str(), "unknown" | "failed" | "cancelling")
            && rows
                .iter()
                .any(|r| r.get::<String, _>("status") == "unknown")
            && !rows
                .iter()
                .any(|r| r.get::<String, _>("status") == "running")
        {
            actions.push("reconcile");
        }
        match (state.as_str(), reason.as_str()) {
            ("queued", "draft") => actions.extend(["start", "revise", "cancel"]),
            ("executing", _) => actions.extend(["pause", "cancel"]),
            ("waiting_for_input", "paused") => {
                actions.extend(["resume", "cancel"]);
                if !pending {
                    actions.push("revise");
                }
            }
            ("failed", _) if !pending => {
                actions.extend(["revise", "cancel"]);
                let retryable = graph.nodes.iter().all(|node| {
                    let attempts: Vec<_> = rows
                        .iter()
                        .filter(|r| {
                            r.get::<String, _>("revision_id") == revision
                                && r.get::<String, _>("node_id") == node.id
                        })
                        .collect();
                    attempts
                        .iter()
                        .any(|r| r.get::<String, _>("status") == "succeeded")
                        || attempts.len() < (node.max_attempts as usize)
                });
                let verification_attempts = rows
                    .iter()
                    .filter(|r| {
                        r.get::<String, _>("revision_id") == revision
                            && r.get::<String, _>("node_id") == "__verify"
                    })
                    .count();
                if retryable && verification_attempts < 2 {
                    actions.push("retry");
                }
            }
            _ => {}
        }
        let attempts:Vec<Value>=rows.iter().map(|r|json!({"attemptId":r.get::<String,_>("attempt_id"),"revisionId":r.get::<String,_>("revision_id"),"nodeId":r.get::<String,_>("node_id"),"ordinal":r.get::<i64,_>("ordinal"),"status":r.get::<String,_>("status"),"output":r.get::<Option<String>,_>("output"),"error":r.get::<Option<String>,_>("error"),"outputDigest":r.get::<Option<String>,_>("output_digest"),"startedAt":r.get::<String,_>("started_at"),"completedAt":r.get::<Option<String>,_>("completed_at")})).collect();
        let deliveries:Vec<Value>=sqlx::query("SELECT message_id,channel_id,status,error,created_at FROM orchestration_graph_deliveries WHERE work_id=? ORDER BY event_cursor").bind(work).fetch_all(&mut *tx).await?.iter().map(|r|json!({"messageId":r.get::<String,_>("message_id"),"channel":r.get::<Option<String>,_>("channel_id"),"status":r.get::<String,_>("status"),"error":r.get::<Option<String>,_>("error"),"createdAt":r.get::<String,_>("created_at")})).collect();
        let result = json!({"workId":work,"objective":graph.objective,"state":state,"reason":reason,"workVersion":row.get::<i64,_>("work_version"),"eventCursor":row.get::<i64,_>("event_cursor"),"revisionId":revision,"conversationId":row.get::<Option<String>,_>("conversation_id"),"createdAt":row.get::<String,_>("created_at"),"updatedAt":row.get::<String,_>("updated_at"),"graph":graph,"verificationMethod":"model_assessed_with_source_quotes","deliveries":deliveries,"attempts":attempts,"availableActions":actions,"uiTarget":format!("rushdino://workflows/{work}")});
        tx.commit().await?;
        Ok(result)
    }
}
