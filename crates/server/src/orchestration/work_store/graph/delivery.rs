use super::super::WorkStore;
use super::*;
use serde_json::json;
use sqlx::Row;

impl WorkStore {
    /// Persist each meaningful lifecycle event once in its source transcript.
    pub(crate) async fn graph_publish(&self) -> Result<Vec<Value>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows=sqlx::query("SELECT e.work_id,e.cursor,e.payload_json,w.conversation_id,g.revision_id,json_extract(g.graph_json,'$.objective') AS objective FROM orchestration_events e JOIN orchestration_works w ON w.work_id=e.work_id JOIN conversations c ON c.id=w.conversation_id JOIN orchestration_graph_revisions g ON g.revision_id=json_extract(e.payload_json,'$.revisionId') WHERE e.event_type='workflow_state' AND json_extract(e.payload_json,'$.state') IN ('completed','failed','cancelled','unknown','waiting_for_input') AND NOT EXISTS (SELECT 1 FROM orchestration_graph_deliveries d WHERE d.work_id=e.work_id AND d.event_cursor=e.cursor) ORDER BY e.created_at,e.cursor LIMIT 100").fetch_all(&mut *tx).await?;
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
            let message = format!("workflow-result-{work}-{cursor}");
            let at = stamp(now());
            let mut content = format!(
                "[Workflow: {}](rushdino://workflows/{work})\nStatus: {state} — {}",
                row.get::<Option<String>, _>("objective")
                    .unwrap_or_default(),
                payload["reason"].as_str().unwrap_or("")
            );
            if state == "completed" {
                let output:Option<String>=sqlx::query_scalar("SELECT output FROM orchestration_graph_attempts WHERE work_id=? AND revision_id=? AND node_id='__verify' AND status='succeeded' ORDER BY ordinal DESC LIMIT 1").bind(&work).bind(row.get::<String,_>("revision_id")).fetch_optional(&mut *tx).await?.flatten();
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
            let gateway=sqlx::query("SELECT channel_id,sender_id,external_thread_id FROM gateway_sessions WHERE conversation_id=? ORDER BY last_active DESC LIMIT 1").bind(&conversation).fetch_optional(&mut *tx).await?;
            let channel = gateway.as_ref().map(|r| r.get::<String, _>("channel_id"));
            let recipient = gateway.as_ref().map(|r| r.get::<String, _>("sender_id"));
            let thread = gateway
                .as_ref()
                .map(|r| r.get::<String, _>("external_thread_id"));
            sqlx::query("INSERT INTO orchestration_graph_deliveries (work_id,event_cursor,conversation_id,message_id,channel_id,recipient,thread_id,status,created_at) VALUES (?,?,?,?,?,?,?,?,?)").bind(&work).bind(cursor).bind(&conversation).bind(&message).bind(&channel).bind(recipient).bind(thread).bind(if channel.is_some(){"pending"}else{"delivered"}).bind(&at).execute(&mut *tx).await?;
            frames.push(json!({"type":"assistant_message","message_id":message,"run_id":message,"conversation_id":conversation,"content":content,"work_id":work}));
        }
        tx.commit().await?;
        Ok(frames)
    }

    pub(crate) async fn graph_claim_delivery(&self) -> Result<Option<Value>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row=sqlx::query("SELECT d.*,m.content FROM orchestration_graph_deliveries d JOIN messages m ON m.id=d.message_id WHERE d.status='pending' AND (d.next_attempt_at IS NULL OR d.next_attempt_at<=?) ORDER BY d.created_at LIMIT 1").bind(stamp(now())).fetch_optional(&mut *tx).await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let message: String = row.get("message_id");
        sqlx::query("UPDATE orchestration_graph_deliveries SET status='sending',attempts=attempts+1 WHERE message_id=? AND status='pending'").bind(&message).execute(&mut *tx).await?;
        let result = json!({"workId":row.get::<String,_>("work_id"),"conversationId":row.get::<String,_>("conversation_id"),"messageId":message,"channel":row.get::<String,_>("channel_id"),"recipient":row.get::<String,_>("recipient"),"threadId":row.get::<Option<String>,_>("thread_id"),"content":row.get::<String,_>("content")});
        tx.commit().await?;
        Ok(Some(result))
    }

    pub(crate) async fn graph_retry_delivery(
        &self,
        id: &str,
        error: &str,
    ) -> Result<(), StoreError> {
        sqlx::query("UPDATE orchestration_graph_deliveries SET status='pending',error=?,next_attempt_at=? WHERE message_id=? AND status='sending'")
            .bind(error).bind(stamp(now()+chrono::Duration::seconds(30))).bind(id).execute(&self.pool).await?;
        Ok(())
    }

    pub(crate) async fn graph_finish_delivery(
        &self,
        id: &str,
        error: Option<&str>,
    ) -> Result<(), StoreError> {
        sqlx::query("UPDATE orchestration_graph_deliveries SET status=?,error=? WHERE message_id=? AND status='sending'").bind(if error.is_some(){"unknown"}else{"delivered"}).bind(error).bind(id).execute(&self.pool).await?;
        Ok(())
    }
}
