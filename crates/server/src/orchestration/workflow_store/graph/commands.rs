use super::super::WorkflowStore;
use super::*;
use rushdino_common::orchestration::{
    command_digest, validate_workflow_graph, workflow_graph_digest,
};
use serde_json::json;
use sqlx::Row;

impl WorkflowStore {
    /// Applies one graph command; a Start that admits the Run binds `epoch` to it.
    pub(crate) async fn graph_command(
        &self,
        owner: &str,
        work: &str,
        command: &GraphCommand,
        admission: Option<GraphAdmission<'_>>,
        epoch: Option<&str>,
    ) -> Result<Value, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let response = command_tx(&mut tx, owner, work, command, admission).await?;
        if let Some(epoch) = epoch.filter(|_| {
            command.action == GraphAction::Start && response["replayed"] == json!(false)
        }) {
            sqlx::query(
                "INSERT OR IGNORE INTO workflow_run_epochs (workflow_id, epoch_id, bound_at) VALUES (?, ?, ?)",
            )
            .bind(work)
            .bind(epoch)
            .bind(chrono::Utc::now().to_rfc3339())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(response)
    }
}

/// Validates, applies and receipts one graph command inside the caller's transaction.
pub(super) async fn command_tx(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
    command: &GraphCommand,
    admission: Option<GraphAdmission<'_>>,
) -> Result<Value, StoreError> {
    {
        if command.command_id.is_empty() || command.command_id.len() > 256 {
            return Err(StoreError::invalid("invalid_command_id"));
        }
        if command.budget_usd.is_some_and(|usd| {
            command.action != GraphAction::Create || !usd.is_finite() || usd <= 0.0
        }) {
            return Err(StoreError::invalid("invalid_budget_usd"));
        }
        if let Some(graph) = &command.graph {
            validate_workflow_graph(graph)
                .map_err(|_| StoreError::invalid("invalid_workflow_graph"))?;
            crate::orchestration::workflow_functions::validate(graph)
                .map_err(|_| StoreError::invalid("function_unknown"))?;
        }
        let digest = if admission.as_ref().is_some_and(|a| a.project_id.is_some()) {
            command_digest(
                "work_graph_project",
                &(
                    command,
                    admission
                        .as_ref()
                        .map(|a| (a.conversation_id, a.project_id, a.project_agent_id)),
                ),
            )
        } else {
            command_digest(
                "work_graph",
                &(command, admission.as_ref().map(|a| a.conversation_id)),
            )
        }
        .map_err(|_| StoreError::invalid("invalid_graph_command"))?;
        if command.reason.is_some() && command.action != GraphAction::Pause {
            return Err(StoreError::invalid("unexpected_reason"));
        }
        if let Some(row) = sqlx::query("SELECT r.payload_digest,r.response_json FROM work_command_receipts r JOIN works w ON w.owner_id=r.owner_id AND w.work_id=r.work_id WHERE r.owner_id=? AND r.work_id=? AND r.command_id=? AND w.reason <> 'deleted'")
            .bind(owner).bind(work).bind(&command.command_id).fetch_optional(&mut **tx).await? {
            if row.get::<String,_>("payload_digest") != digest {
                // Receipts written before atomic Project admission used the unbound digest.
                let legacy = command_digest("work_graph", &(command, admission.as_ref().map(|a| a.conversation_id)))
                    .map_err(|_| StoreError::invalid("invalid_graph_command"))?;
                if admission.as_ref().is_none_or(|a| a.project_id.is_none()) || row.get::<String,_>("payload_digest") != legacy {
                    return Err(StoreError::conflict("command_content_conflict"));
                }
            }
            if let Some(a) = admission.as_ref().filter(|a| a.project_id.is_some()) {
                bind_project(tx, work, a, &now_rfc3339_millis()).await?;
            }
            let mut response: Value=serde_json::from_str(&row.get::<String,_>("response_json")).map_err(|_| StoreError::Corrupt("graph receipt"))?;
            let object=response.as_object_mut().ok_or(StoreError::Corrupt("graph receipt"))?;
            for (stored, current) in [("workId","workflowId"),("workVersion","workflowVersion")] {
                if let Some(value)=object.remove(stored) {object.insert(current.into(),value);}
            }
            object.insert("uiTarget".into(),json!(format!("rushdino://workflows/{work}")));
            response["replayed"]=json!(true);
            return Ok(response);
        }
        let task_parent: Option<(String, String, String)> = sqlx::query_as(
            "SELECT t.state,COALESCE(b.graph_json,p.graph_json),t.project_id FROM task_phases p LEFT JOIN task_script_batches b ON b.phase_id=p.phase_id JOIN tasks t ON t.task_id=p.task_id AND t.owner_id=p.owner_id WHERE p.owner_id=? AND COALESCE(b.workflow_id,p.workflow_id)=?",
        ).bind(owner).bind(work).fetch_optional(&mut **tx).await?;
        if let Some((state, frozen_graph, project)) = task_parent {
            if matches!(
                command.action,
                GraphAction::Start | GraphAction::Resume | GraphAction::Retry
            ) {
                let consumed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM task_phases p LEFT JOIN task_script_batches b ON b.phase_id=p.phase_id WHERE p.owner_id=? AND COALESCE(b.workflow_id,p.workflow_id)=? AND (EXISTS(SELECT 1 FROM task_script_batches newer WHERE newer.phase_id=b.phase_id AND newer.ordinal>b.ordinal) OR EXISTS(SELECT 1 FROM task_script_plans c WHERE c.phase_id=b.phase_id AND json_extract(c.request_json,'$.batchOrdinal')>b.ordinal) OR EXISTS(SELECT 1 FROM task_phases newer WHERE newer.task_id=p.task_id AND newer.ordinal>p.ordinal) OR EXISTS(SELECT 1 FROM task_planner_calls c WHERE c.phase_id=p.phase_id AND c.stage='outcome')))")
                    .bind(owner).bind(work).fetch_one(&mut **tx).await?;
                if consumed {
                    return Err(StoreError::conflict("task_phase_outcome_frozen"));
                }
            }
            if command.action == GraphAction::Create {
                let frozen: WorkflowGraph = serde_json::from_str(&frozen_graph)
                    .map_err(|_| StoreError::Corrupt("Task phase graph"))?;
                if command.graph.as_ref() != Some(&frozen)
                    || admission.as_ref().and_then(|a| a.project_id) != Some(project.as_str())
                {
                    return Err(StoreError::conflict("task_phase_plan_immutable"));
                }
            }
            if command.action == GraphAction::Cancel && state != "cancelling" {
                return Err(StoreError::conflict("cancel_parent_task_required"));
            }
            if command.action == GraphAction::Revise {
                return Err(StoreError::conflict("task_phase_plan_immutable"));
            }
            if matches!(command.action, GraphAction::Create | GraphAction::Start)
                && state != "running"
            {
                return Err(StoreError::conflict("task_not_running"));
            }
            if matches!(command.action, GraphAction::Resume | GraphAction::Retry)
                && !matches!(state.as_str(), "running" | "needs_attention")
            {
                return Err(StoreError::conflict("task_not_running"));
            }
        }
        if matches!(
            command.action,
            GraphAction::Start | GraphAction::Resume | GraphAction::Retry
        ) && rushdino_agent::safety::KillSwitch::engaged_tx(tx).await?
        {
            return Err(StoreError::conflict("kill_switch_engaged"));
        }
        let at = now_rfc3339_millis();
        if command.action == GraphAction::Create {
            if command.expected_version != 0 {
                return Err(StoreError::conflict("version_conflict"));
            }
            let admission = admission.ok_or(StoreError::invalid("missing_admission"))?;
            let graph = command
                .graph
                .as_ref()
                .ok_or(StoreError::invalid("graph_required"))?;
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM works WHERE work_id=?)")
                    .bind(work)
                    .fetch_one(&mut **tx)
                    .await?;
            if exists {
                return Err(StoreError::conflict("workflow_id_exists"));
            }
            let revision = uuid::Uuid::new_v4().to_string();
            let deadline = stamp(
                chrono::Utc::now()
                    + chrono::Duration::seconds(budget(None).max_wall_time_seconds as i64),
            );
            sqlx::query("INSERT INTO works (work_id,owner_id,command_id,request,objective,criteria_json,conversation_id,admission_json,budget_limits_json,deadline_at,state,reason,work_version,event_cursor,revision_id,created_at,updated_at) VALUES (?,?,?,?,?,?,?,?,?,?,'queued','draft',1,1,?,?,?)")
                .bind(work).bind(owner).bind(&command.command_id).bind(&graph.objective).bind(&graph.objective).bind(encode(&graph.criteria)?)
                .bind(admission.conversation_id).bind(encode(&json!({"kind":"workflow_graph","providerProfileId":admission.provider_profile_id,"model":admission.model,"sourceRunId":admission.source_run_id,"capabilities":graph.nodes.iter().map(|node| node.capability).collect::<std::collections::HashSet<_>>()}))?).bind(encode(&budget(command.budget_usd))?).bind(deadline).bind(&revision).bind(&at).bind(&at).execute(&mut **tx).await?;
            bind_project(tx, work, &admission, &at).await?;
            insert_revision(tx, owner, work, &revision, graph).await?;
            events::append_tx(
                tx,
                owner,
                work,
                1,
                "workflow_created",
                &json!({"revisionId":revision,"state":"queued","reason":"draft"}),
                &at,
            )
            .await?;
        } else {
            let row=sqlx::query("SELECT w.state,w.reason,w.work_version,w.revision_id FROM works w JOIN workflow_revisions g ON g.revision_id=w.revision_id WHERE w.owner_id=? AND w.work_id=? AND w.reason <> 'deleted'")
                .bind(owner).bind(work).fetch_optional(&mut **tx).await?.ok_or(StoreError::NotFound)?;
            if row.get::<i64, _>("work_version") as u64 != command.expected_version {
                return Err(StoreError::conflict("version_conflict"));
            }
            let state: String = row.get("state");
            let reason: String = row.get("reason");
            let revision: String = row.get("revision_id");
            let pending:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_attempts WHERE work_id=? AND status IN ('running','unknown'))").bind(work).fetch_one(&mut **tx).await?;
            if command.action != GraphAction::Revise && command.graph.is_some() {
                return Err(StoreError::invalid("unexpected_graph"));
            }
            let (next, reason) = match command.action {
                GraphAction::Start if state == "queued" && reason == "draft" => {
                    ("executing", "running")
                }
                GraphAction::Pause if state == "executing" => (
                    "waiting_for_input",
                    command.reason.map_or("paused", PauseReason::as_str),
                ),
                GraphAction::Resume
                    if state == "waiting_for_input" && is_paused_reason(&reason) =>
                {
                    ("executing", "running")
                }
                GraphAction::Cancel
                    if !matches!(state.as_str(), "completed" | "cancelled" | "unknown") =>
                {
                    if pending {
                        ("cancelling", "waiting_for_attempts")
                    } else {
                        ("cancelled", "cancelled_by_operator")
                    }
                }
                GraphAction::Reconcile
                    if matches!(state.as_str(), "unknown" | "failed" | "cancelling") =>
                {
                    let running:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_attempts WHERE work_id=? AND status='running')").bind(work).fetch_one(&mut **tx).await?;
                    if running {
                        return Err(StoreError::conflict("attempts_still_running"));
                    }
                    let attempts:Vec<String>=sqlx::query_scalar("SELECT attempt_id FROM workflow_attempts WHERE owner_id=? AND work_id=? AND status='unknown'").bind(owner).bind(work).fetch_all(&mut **tx).await?;
                    if attempts.is_empty() {
                        return Err(StoreError::conflict("no_unknown_attempts"));
                    }
                    // Reconciliation explicitly acknowledges unknown effects before any retry.
                    // Unknown billing remains fully held.
                    for attempt in attempts {
                        super::super::budget_settlement::settle_tx(
                            tx,
                            owner,
                            work,
                            &attempt,
                            super::super::ReservationSettlement::Finished {
                                actual_tokens: None,
                                actual_cost_usd: None,
                            },
                        )
                        .await?;
                        sqlx::query("UPDATE workflow_attempts SET status='failed',error='operator reconciled unknown attempt effects and discarded unavailable output; usage unknown',completed_at=? WHERE attempt_id=? AND status='unknown'").bind(&at).bind(&attempt).execute(&mut **tx).await?;
                    }
                    ("failed", "provider_result_discarded")
                }
                GraphAction::Retry if state == "failed" && !pending => {
                    let graph = load_graph(tx, &revision).await?;
                    let verifier_attempts:i64=sqlx::query_scalar("SELECT COUNT(*) FROM workflow_attempts WHERE revision_id=? AND node_id='__verify'").bind(&revision).fetch_one(&mut **tx).await?;
                    if verifier_attempts >= 2 {
                        return Err(StoreError::conflict("verification_attempt_limit_reached"));
                    }
                    for node in &graph.nodes {
                        let (count,success):(i64,i64)=sqlx::query_as("SELECT COALESCE(SUM(COALESCE(error,'')!=?),0),COALESCE(MAX(status='succeeded'),0) FROM workflow_attempts WHERE revision_id=? AND node_id=?").bind(super::dispatch::KILLED).bind(&revision).bind(&node.id).fetch_one(&mut **tx).await?;
                        if success == 0 && count >= i64::from(node.max_attempts) {
                            return Err(StoreError::conflict("node_attempt_limit_reached"));
                        }
                    }
                    ("executing", "running")
                }
                GraphAction::Revise
                    if !pending
                        && (state == "queued"
                            || (state == "waiting_for_input" && is_paused_reason(&reason))
                            || state == "failed") =>
                {
                    let graph = command
                        .graph
                        .as_ref()
                        .ok_or(StoreError::invalid("graph_required"))?;
                    let revision = uuid::Uuid::new_v4().to_string();
                    insert_revision(tx, owner, work, &revision, graph).await?;
                    sqlx::query("UPDATE works SET revision_id=? WHERE owner_id=? AND work_id=?")
                        .bind(&revision)
                        .bind(owner)
                        .bind(work)
                        .execute(&mut **tx)
                        .await?;
                    ("queued", "draft")
                }
                _ => return Err(StoreError::conflict("invalid_workflow_transition")),
            };
            set_state(tx, owner, work, next, reason).await?;
            if command.action == GraphAction::Pause {
                crate::orchestration::workflow_trace::record_pause_tx(tx, work, reason).await?;
            }
        }
        let row=sqlx::query("SELECT state,reason,work_version,event_cursor,revision_id FROM works WHERE work_id=? AND owner_id=?").bind(work).bind(owner).fetch_one(&mut **tx).await?;
        let receipt = uuid::Uuid::new_v4().to_string();
        let response = json!({"workflowId":work,"state":row.get::<String,_>("state"),"reason":row.get::<String,_>("reason"),"workflowVersion":row.get::<i64,_>("work_version"),"eventCursor":row.get::<i64,_>("event_cursor"),"revisionId":row.get::<String,_>("revision_id"),"receipt":{"receiptId":receipt,"commandId":command.command_id,"committedAt":at},"replayed":false,"uiTarget":format!("rushdino://workflows/{work}")});
        sqlx::query("INSERT INTO work_command_receipts (receipt_id,owner_id,work_id,command_id,operation,payload_digest,verdict,response_json,committed_at) VALUES (?,?,?,?,'work_graph',?,'accepted',?,?)")
            .bind(receipt).bind(owner).bind(work).bind(&command.command_id).bind(digest).bind(encode(&response)?).bind(at).execute(&mut **tx).await?;
        Ok(response)
    }
}

async fn insert_revision(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    work: &str,
    id: &str,
    graph: &WorkflowGraph,
) -> Result<(), StoreError> {
    let ordinal: i64 = sqlx::query_scalar(
        "SELECT COALESCE(MAX(ordinal),0)+1 FROM workflow_revisions WHERE work_id=?",
    )
    .bind(work)
    .fetch_one(&mut **tx)
    .await?;
    sqlx::query("INSERT INTO workflow_revisions (revision_id,owner_id,work_id,ordinal,graph_json,graph_digest,created_at) VALUES (?,?,?,?,?,?,?)").bind(id).bind(owner).bind(work).bind(ordinal).bind(encode(graph)?).bind(workflow_graph_digest(graph).map_err(|_|StoreError::invalid("invalid_graph"))?).bind(now_rfc3339_millis()).execute(&mut **tx).await?;
    Ok(())
}

pub(super) async fn load_graph(
    tx: &mut Transaction<'_, Sqlite>,
    revision: &str,
) -> Result<WorkflowGraph, StoreError> {
    let row =
        sqlx::query("SELECT graph_json,graph_digest FROM workflow_revisions WHERE revision_id=?")
            .bind(revision)
            .fetch_one(&mut **tx)
            .await?;
    let graph: WorkflowGraph = serde_json::from_str(&row.get::<String, _>("graph_json"))
        .map_err(|_| StoreError::Corrupt("graph"))?;
    if workflow_graph_digest(&graph).map_err(|_| StoreError::Corrupt("graph"))?
        != row.get::<String, _>("graph_digest")
    {
        return Err(StoreError::Corrupt("graph digest"));
    }
    Ok(graph)
}

// Binding and command receipt commit together, including recovery of legacy creates.
async fn bind_project(
    tx: &mut Transaction<'_, Sqlite>,
    work: &str,
    admission: &GraphAdmission<'_>,
    at: &str,
) -> Result<(), StoreError> {
    if let Some(project) = admission.project_id {
        sqlx::query("INSERT INTO work_project_context (work_id,project_id,agent_id) VALUES (?,?,?) ON CONFLICT(work_id) DO NOTHING")
            .bind(work).bind(project).bind(admission.project_agent_id).execute(&mut **tx).await?;
        let row =
            sqlx::query("SELECT project_id,agent_id FROM work_project_context WHERE work_id=?")
                .bind(work)
                .fetch_one(&mut **tx)
                .await?;
        if row.get::<String, _>("project_id") != project
            || row.get::<Option<String>, _>("agent_id").as_deref() != admission.project_agent_id
        {
            return Err(StoreError::conflict("command_content_conflict"));
        }
        sqlx::query("INSERT OR IGNORE INTO project_workflows (project_id,work_id,created_at) VALUES (?,?,?)")
            .bind(project).bind(work).bind(at).execute(&mut **tx).await?;
    }
    Ok(())
}
