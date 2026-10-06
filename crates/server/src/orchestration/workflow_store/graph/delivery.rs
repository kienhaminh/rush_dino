use super::super::WorkflowStore;
use super::*;
use serde_json::json;
use sqlx::Row;

impl WorkflowStore {
    /// Persist each meaningful lifecycle event once in its source transcript.
    pub(crate) async fn graph_publish(&self) -> Result<Vec<Value>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows=sqlx::query("SELECT e.work_id,e.cursor,e.payload_json,w.conversation_id,g.revision_id,json_extract(g.graph_json,'$.objective') AS objective FROM work_events e JOIN works w ON w.work_id=e.work_id JOIN conversations c ON c.id=w.conversation_id JOIN workflow_revisions g ON g.revision_id=json_extract(e.payload_json,'$.revisionId') WHERE e.event_type='workflow_state' AND json_extract(e.payload_json,'$.state') IN ('completed','failed','cancelled','unknown','waiting_for_input') AND NOT EXISTS (SELECT 1 FROM workflow_result_messages d WHERE d.work_id=e.work_id AND d.event_cursor=e.cursor) ORDER BY e.created_at,e.cursor LIMIT 100").fetch_all(&mut *tx).await?;
        let mut frames = Vec::new();
        for row in rows {
            let payload: Value = serde_json::from_str(&row.get::<String, _>("payload_json"))
                .map_err(|_| StoreError::Corrupt("workflow event"))?;
            let state = payload["state"].as_str().unwrap_or("");
            if !matches!(
                state,
                "completed" | "failed" | "cancelled" | "unknown" | "waiting_for_input"
            ) {
                continue;
            }
            let work: String = row.get("work_id");
            let cursor: i64 = row.get("cursor");
            let conversation: String = row.get("conversation_id");
            // This deterministic message ID is persisted and deduplicates replayed delivery.
            let message = format!("plan-result-{work}-{cursor}");
            let at = now_rfc3339_millis();
            let mut content = format!(
                "[Workflow: {}](rushdino://workflows/{work})\nStatus: {state} — {}",
                row.get::<Option<String>, _>("objective")
                    .unwrap_or_default(),
                payload["reason"].as_str().unwrap_or("")
            );
            if state == "completed" {
                let output:Option<String>=sqlx::query_scalar("SELECT output FROM workflow_attempts WHERE work_id=? AND revision_id=? AND node_id='__verify' AND status='succeeded' ORDER BY ordinal DESC LIMIT 1").bind(&work).bind(row.get::<String,_>("revision_id")).fetch_optional(&mut *tx).await?.flatten();
                if let Some(output) = output {
                    if let Ok(value) = serde_json::from_str::<Value>(&output) {
                        if let Some(summary) = value["summary"].as_str() {
                            content.push_str("\n\n");
                            content.extend(summary.chars().take(8000));
                        }
                    }
                }
            }
            sqlx::query("INSERT INTO messages (id,conversation_id,role,content,created_at) VALUES (?,?,'assistant',?,?)").bind(&message).bind(&conversation).bind(&content).bind(&at).execute(&mut *tx).await?;
            sqlx::query("UPDATE conversations SET updated_at=? WHERE id=?")
                .bind(&at)
                .bind(&conversation)
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO workflow_result_messages (work_id,event_cursor,conversation_id,message_id,created_at) VALUES (?,?,?,?,?)").bind(&work).bind(cursor).bind(&conversation).bind(&message).bind(&at).execute(&mut *tx).await?;
            frames.push(json!({"type":"assistant_message","message_id":message,"run_id":message,"conversation_id":conversation,"content":content,"workflow_id":work}));
        }
        tx.commit().await?;
        Ok(frames)
    }
}
