use super::super::WorkflowStore;
use super::*;
use serde_json::json;
use sqlx::Row;

impl WorkflowStore {
    pub(crate) async fn graph_list(
        &self,
        owner: &str,
        conversation: Option<&str>,
    ) -> Result<Value, StoreError> {
        self.graph_list_filtered(owner, conversation, None, None)
            .await
    }

    pub(crate) async fn graph_list_filtered(
        &self,
        owner: &str,
        conversation: Option<&str>,
        project: Option<&str>,
        agent: Option<&str>,
    ) -> Result<Value, StoreError> {
        let rows = sqlx::query("SELECT w.work_id,w.conversation_id,w.state,w.reason,w.work_version,w.revision_id,w.created_at,w.updated_at,g.graph_json,p.project_id FROM works w JOIN workflow_revisions g ON g.revision_id=w.revision_id LEFT JOIN work_project_context p ON p.work_id=w.work_id WHERE w.owner_id=? AND w.reason <> 'deleted' AND (? IS NULL OR w.conversation_id=?) AND (? IS NULL OR p.project_id=?) AND (? IS NULL OR EXISTS(SELECT 1 FROM json_each(g.graph_json, '$.nodes') n WHERE json_extract(n.value, '$.agentId')=?)) ORDER BY w.created_at DESC,w.work_id LIMIT 200")
            .bind(owner).bind(conversation).bind(conversation).bind(project).bind(project).bind(agent).bind(agent).fetch_all(&self.pool).await?;
        let items=rows.into_iter().map(|row| {
            let graph:WorkflowGraph=serde_json::from_str(&row.get::<String,_>("graph_json")).map_err(|_|StoreError::Corrupt("graph"))?;
            let agents: std::collections::BTreeSet<_> = graph.nodes.iter().filter_map(|node| node.agent_id.as_deref()).collect();
            Ok(json!({"projectId":row.get::<Option<String>,_>("project_id"),"agentIds":agents,"nodeCount":graph.nodes.len(),"taskEditable":row.get::<Option<String>,_>("project_id").is_some() && graph.schema_version == 3 && graph.nodes.len() == 1 && graph.nodes[0].capability == rushdino_common::orchestration::WorkflowGraphCapability::AgentSession,"workflowId":row.get::<String,_>("work_id"),"objective":graph.objective,"state":row.get::<String,_>("state"),"reason":row.get::<String,_>("reason"),"workflowVersion":row.get::<i64,_>("work_version"),"revisionId":row.get::<String,_>("revision_id"),"conversationId":row.get::<Option<String>,_>("conversation_id"),"createdAt":row.get::<String,_>("created_at"),"updatedAt":row.get::<String,_>("updated_at")}))
        }).collect::<Result<Vec<_>,StoreError>>()?;
        Ok(json!({"items":items}))
    }

    pub(crate) async fn graph_get(&self, owner: &str, work: &str) -> Result<Value, StoreError> {
        let trace_id = crate::orchestration::workflow_trace::trace_id(work);
        let mut tx = self.pool.begin().await?;
        let row=sqlx::query("SELECT w.* FROM works w JOIN workflow_revisions g ON g.revision_id=w.revision_id WHERE w.owner_id=? AND w.work_id=? AND w.reason <> 'deleted'").bind(owner).bind(work).fetch_optional(&mut *tx).await?.ok_or(StoreError::NotFound)?;
        let revision: String = row.get("revision_id");
        let graph = commands::load_graph(&mut tx, &revision).await?;
        let rows=sqlx::query("SELECT * FROM workflow_attempts WHERE owner_id=? AND work_id=? ORDER BY started_at,attempt_id").bind(owner).bind(work).fetch_all(&mut *tx).await?;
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
            ("waiting_for_input", reason) if is_paused_reason(reason) => {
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
        let active_attempt: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM workflow_attempts \
             WHERE owner_id=? AND work_id=? AND status IN ('running','unknown'))",
        )
        .bind(owner)
        .bind(work)
        .fetch_one(&mut *tx)
        .await?;
        if !pending
            && !active_attempt
            && ((state == "queued" && reason == "draft")
                || matches!(state.as_str(), "completed" | "failed" | "cancelled"))
        {
            actions.push("delete");
        }
        let task_context = sqlx::query(
            "SELECT t.state,p.task_id,p.phase_id,p.ordinal,b.ordinal AS batch_ordinal \
             FROM task_phases p JOIN tasks t ON t.owner_id=p.owner_id AND t.task_id=p.task_id \
             LEFT JOIN task_script_batches b ON b.phase_id=p.phase_id AND b.workflow_id=? \
             WHERE p.owner_id=? AND (p.workflow_id=? OR b.workflow_id=?) LIMIT 1",
        )
        .bind(work)
        .bind(owner)
        .bind(work)
        .bind(work)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(task_context) = task_context {
            let task_state: String = task_context.get("state");
            let task_id: String = task_context.get("task_id");
            let phase_id: String = task_context.get("phase_id");
            let phase_ordinal: i64 = task_context.get("ordinal");
            let batch_ordinal: Option<i64> = task_context.get("batch_ordinal");
            let consumed: bool = if let Some(batch_ordinal) = batch_ordinal {
                sqlx::query_scalar(
                    "SELECT EXISTS( \
                       SELECT 1 FROM task_script_batches newer \
                       WHERE newer.phase_id=? AND newer.ordinal>? \
                     ) OR EXISTS( \
                       SELECT 1 FROM task_phases newer \
                       WHERE newer.task_id=? AND newer.ordinal>? \
                     ) OR EXISTS( \
                       SELECT 1 FROM task_planner_calls c \
                       WHERE c.phase_id=? AND c.stage='outcome' \
                     )",
                )
                .bind(&phase_id)
                .bind(batch_ordinal)
                .bind(&task_id)
                .bind(phase_ordinal)
                .bind(&phase_id)
                .fetch_one(&mut *tx)
                .await?
            } else {
                sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM task_phases newer WHERE newer.task_id=? AND newer.ordinal>?) \
                     OR EXISTS(SELECT 1 FROM task_planner_calls c WHERE c.phase_id=? AND c.stage='outcome')",
                )
                .bind(&task_id)
                .bind(phase_ordinal)
                .bind(&phase_id)
                .fetch_one(&mut *tx)
                .await?
            };
            let planning_consumed: bool = if let Some(ordinal) = batch_ordinal {
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM task_script_plans WHERE phase_id=? AND json_extract(request_json,'$.batchOrdinal')>?)").bind(&phase_id).bind(ordinal).fetch_one(&mut *tx).await?
            } else {
                false
            };
            let consumed = consumed || planning_consumed;
            let latest_failed_batch_recovery = batch_ordinal.is_some()
                && task_state == "needs_attention"
                && state == "failed"
                && !consumed;
            let legacy_failed_phase_recovery = batch_ordinal.is_none()
                && task_state == "needs_attention"
                && state == "failed"
                && !consumed;
            actions.retain(|action| {
                !matches!(*action, "revise" | "delete")
                    && (*action != "cancel" || task_state == "cancelling")
                    && match *action {
                        "start" | "resume" => {
                            !consumed && matches!(task_state.as_str(), "planning" | "running")
                        }
                        "retry" => {
                            !consumed
                                && (matches!(task_state.as_str(), "planning" | "running")
                                    || latest_failed_batch_recovery
                                    || legacy_failed_phase_recovery)
                        }
                        _ => true,
                    }
            });
        }
        let attempts:Vec<Value>=rows.iter().map(|r|json!({"attemptId":r.get::<String,_>("attempt_id"),"revisionId":r.get::<String,_>("revision_id"),"nodeId":r.get::<String,_>("node_id"),"ordinal":r.get::<i64,_>("ordinal"),"status":r.get::<String,_>("status"),"input":serde_json::from_str::<Value>(&r.get::<String,_>("input_json")).unwrap_or(Value::Null),"output":r.get::<Option<String>,_>("output"),"error":r.get::<Option<String>,_>("error"),"outputDigest":r.get::<Option<String>,_>("output_digest"),"nodeValidation":r.get::<Option<String>,_>("node_validation_json").and_then(|raw| serde_json::from_str::<Value>(&raw).ok()),"startedAt":r.get::<String,_>("started_at"),"completedAt":r.get::<Option<String>,_>("completed_at"),"traceId":trace_id})).collect();
        let project: Option<String> =
            sqlx::query_scalar("SELECT project_id FROM work_project_context WHERE work_id=?")
                .bind(work)
                .fetch_optional(&mut *tx)
                .await?;
        // Estimated cost of the Workflow's retained llm_call spans.
        let spent_micros: i64 = sqlx::query_scalar(
            "SELECT COALESCE(SUM(cost_micro_usd),0) FROM trace_spans WHERE workflow_id=?",
        )
        .bind(work)
        .fetch_one(&mut *tx)
        .await?;
        let result = json!({"projectId":project,"workflowId":work,"objective":graph.objective,"state":state,"reason":reason,"workflowVersion":row.get::<i64,_>("work_version"),"eventCursor":row.get::<i64,_>("event_cursor"),"revisionId":revision,"conversationId":row.get::<Option<String>,_>("conversation_id"),"createdAt":row.get::<String,_>("created_at"),"updatedAt":row.get::<String,_>("updated_at"),"deadlineAt":row.get::<String,_>("deadline_at"),"spentUsd":spent_micros as f64 / 1_000_000.0,"pausedAt":row.get::<Option<String>,_>("paused_at"),"graph":graph,"verificationMethod":if graph.schema_version==4 {"script_validated_with_source_quotes"} else {"model_assessed_with_source_quotes"},"attempts":attempts,"traceId":(!rows.is_empty()).then_some(&trace_id),"availableActions":actions,"uiTarget":format!("rushdino://workflows/{work}")});
        tx.commit().await?;
        Ok(result)
    }

    /// Per-node status on the current revision. A node is `succeeded` once any
    /// attempt on this revision succeeded; otherwise the latest active or
    /// terminal attempt decides between `running`, `unknown`, `failed` and
    /// `pending`. Output blobs stay with `graph_get` and `graph_node_attempts`.
    pub(crate) async fn graph_nodes(&self, owner: &str, work: &str) -> Result<Value, StoreError> {
        let trace_id = crate::orchestration::workflow_trace::trace_id(work);
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "SELECT revision_id FROM works WHERE owner_id=? AND work_id=? AND reason <> 'deleted'",
        )
        .bind(owner)
        .bind(work)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(StoreError::NotFound)?;
        let revision: Option<String> = row.get("revision_id");
        let revision = revision.ok_or(StoreError::NotFound)?;
        let graph = commands::load_graph(&mut tx, &revision).await?;
        let attempts = sqlx::query(
            "SELECT node_id,status,error FROM workflow_attempts WHERE owner_id=? AND work_id=? AND revision_id=? ORDER BY ordinal",
        )
        .bind(owner)
        .bind(work)
        .bind(&revision)
        .fetch_all(&mut *tx)
        .await?;
        let items = graph
            .nodes
            .iter()
            .map(|node| {
                let node_attempts = attempts
                    .iter()
                    .filter(|row| row.get::<String, _>("node_id") == node.id)
                    .collect::<Vec<_>>();
                let status = |value: &str| {
                    node_attempts
                        .iter()
                        .any(|row| row.get::<String, _>("status") == value)
                };
                let status = if status("succeeded") {
                    "succeeded"
                } else if status("running") {
                    "running"
                } else if status("unknown") {
                    "unknown"
                } else if status("failed") {
                    "failed"
                } else {
                    "pending"
                };
                let last_error = node_attempts
                    .iter()
                    .rev()
                    .find_map(|row| row.get::<Option<String>, _>("error"));
                json!({"nodeId":node.id,"capability":node.capability,"agentId":node.agent_id,"dependsOn":node.depends_on,"inputs":node.inputs,"outputs":node.outputs,"status":status,"attempts":node_attempts.len(),"lastError":last_error,"traceId":(!node_attempts.is_empty()).then_some(&trace_id)})
            })
            .collect::<Vec<_>>();
        tx.commit().await?;
        Ok(json!({"workflowId":work,"revisionId":revision,"nodes":items}))
    }

    /// Attempt history for one node, newest first. Unknown node IDs report an
    /// empty list; attempt rows are durable and never rewritten.
    pub(crate) async fn graph_node_attempts(
        &self,
        owner: &str,
        work: &str,
        node: &str,
        limit: u64,
    ) -> Result<Value, StoreError> {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM works WHERE owner_id=? AND work_id=? AND reason <> 'deleted')")
                .bind(owner)
                .bind(work)
                .fetch_one(&self.pool)
                .await?;
        if !exists {
            return Err(StoreError::NotFound);
        }
        let limit = i64::try_from(limit.clamp(1, 100))
            .map_err(|_| StoreError::invalid("node_attempt_limit_overflow"))?;
        let rows = sqlx::query(
            "SELECT attempt_id,revision_id,node_id,ordinal,status,input_json,output,error,output_digest,node_validation_json,started_at,completed_at FROM workflow_attempts WHERE owner_id=? AND work_id=? AND node_id=? ORDER BY ordinal DESC LIMIT ?",
        )
        .bind(owner)
        .bind(work)
        .bind(node)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        let trace_id = crate::orchestration::workflow_trace::trace_id(work);
        let items = rows
            .iter()
            .map(|row| json!({"attemptId":row.get::<String,_>("attempt_id"),"revisionId":row.get::<String,_>("revision_id"),"nodeId":row.get::<String,_>("node_id"),"ordinal":row.get::<i64,_>("ordinal"),"status":row.get::<String,_>("status"),"input":serde_json::from_str::<Value>(&row.get::<String,_>("input_json")).unwrap_or(Value::Null),"output":row.get::<Option<String>,_>("output"),"error":row.get::<Option<String>,_>("error"),"outputDigest":row.get::<Option<String>,_>("output_digest"),"nodeValidation":row.get::<Option<String>,_>("node_validation_json").and_then(|raw| serde_json::from_str::<Value>(&raw).ok()),"startedAt":row.get::<String,_>("started_at"),"completedAt":row.get::<Option<String>,_>("completed_at"),"traceId":trace_id}))
            .collect::<Vec<_>>();
        Ok(json!({"workflowId":work,"nodeId":node,"attempts":items}))
    }

    /// Cursor-paged workflow events, oldest first. `after` is exclusive;
    /// `nextCursor` echoes `after` when no newer event exists.
    pub(crate) async fn graph_events(
        &self,
        owner: &str,
        work: &str,
        after: u64,
        limit: u64,
    ) -> Result<Value, StoreError> {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM works WHERE owner_id=? AND work_id=? AND reason <> 'deleted')")
                .bind(owner)
                .bind(work)
                .fetch_one(&self.pool)
                .await?;
        if !exists {
            return Err(StoreError::NotFound);
        }
        let after =
            i64::try_from(after).map_err(|_| StoreError::invalid("event_cursor_overflow"))?;
        let limit = i64::try_from(limit.clamp(1, 100))
            .map_err(|_| StoreError::invalid("event_limit_overflow"))?;
        let rows = sqlx::query(
            "SELECT cursor,event_type,payload_json,created_at FROM work_events WHERE owner_id=? AND work_id=? AND cursor>? ORDER BY cursor ASC LIMIT ?",
        )
        .bind(owner)
        .bind(work)
        .bind(after)
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;
        let mut next_cursor = after;
        let items = rows
            .iter()
            .map(|row| {
                let cursor: i64 = row.get("cursor");
                next_cursor = cursor;
                json!({"cursor":cursor,"eventType":row.get::<String,_>("event_type"),"payload":serde_json::from_str::<Value>(&row.get::<String,_>("payload_json")).unwrap_or(Value::Null),"createdAt":row.get::<String,_>("created_at")})
            })
            .collect::<Vec<_>>();
        Ok(json!({"workflowId":work,"afterCursor":after,"nextCursor":next_cursor,"events":items}))
    }
}
