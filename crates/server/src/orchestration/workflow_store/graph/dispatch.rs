use super::super::{
    budget_settlement, ledger, ReservationRequest, ReservationSettlement, WorkflowStore,
};
use super::*;
use rushdino_agent::spend::{Decision, Origin, Settlement, SpendRequest};
use serde_json::json;
use sqlx::Row;
use std::collections::{HashMap, HashSet};

impl WorkflowStore {
    pub(crate) async fn graph_expire(&self) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows:Vec<(String,String)>=sqlx::query_as("SELECT w.owner_id,w.work_id FROM works w JOIN workflow_revisions g ON g.revision_id=w.revision_id WHERE w.state IN ('queued','executing','waiting_for_input') AND w.paused_at IS NULL AND w.deadline_at<=? LIMIT 64").bind(now_rfc3339_millis()).fetch_all(&mut *tx).await?;
        for (owner, work) in rows {
            set_state(&mut tx, &owner, &work, "failed", "deadline_expired").await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub(crate) async fn graph_no_launch(
        &self,
        launch: &GraphLaunch,
        reason: &str,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let changed=sqlx::query("UPDATE workflow_attempts SET status='failed',error=?,completed_at=? WHERE attempt_id=? AND owner_id=? AND status='running'").bind(reason).bind(now_rfc3339_millis()).bind(&launch.attempt_id).bind(&launch.owner).execute(&mut *tx).await?;
        if changed.rows_affected() == 1 {
            budget_settlement::settle_tx(
                &mut tx,
                &launch.owner,
                &launch.workflow_id,
                &launch.attempt_id,
                ReservationSettlement::NoLaunch {
                    proof: super::super::NoLaunchProof::PreSpawnValidationProvedNoChild,
                },
            )
            .await?;
            if let Some(spend) = &self.spend {
                spend
                    .settle_tx(&mut tx, &launch.attempt_id, Settlement::NoLaunch)
                    .await?;
            }
            let state: String = sqlx::query_scalar("SELECT state FROM works WHERE work_id=?")
                .bind(&launch.workflow_id)
                .fetch_one(&mut *tx)
                .await?;
            if state == "cancelling" {
                let pending:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_attempts WHERE work_id=? AND status IN ('running','unknown'))").bind(&launch.workflow_id).fetch_one(&mut *tx).await?;
                if !pending {
                    set_state(
                        &mut tx,
                        &launch.owner,
                        &launch.workflow_id,
                        "cancelled",
                        "cancelled_by_operator",
                    )
                    .await?;
                }
            } else if matches!(state.as_str(), "executing" | "waiting_for_input") {
                set_state(
                    &mut tx,
                    &launch.owner,
                    &launch.workflow_id,
                    "failed",
                    reason,
                )
                .await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn graph_ready(
        &self,
        preparing: &HashSet<String>,
    ) -> Result<Option<GraphCandidate>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let works=sqlx::query("SELECT w.* FROM works w JOIN workflow_revisions g ON g.revision_id=w.revision_id WHERE w.state='executing' ORDER BY w.updated_at,w.work_id").fetch_all(&mut *tx).await?;
        for work in works {
            let owner: String = work.get("owner_id");
            let id: String = work.get("work_id");
            if preparing.contains(&id) {
                continue;
            }
            let revision: String = work.get("revision_id");
            if work.get::<String, _>("deadline_at") <= now_rfc3339_millis() {
                set_state(&mut tx, &owner, &id, "failed", "deadline_expired").await?;
                continue;
            }
            let graph = commands::load_graph(&mut tx, &revision).await?;
            let attempts=sqlx::query("SELECT node_id,status,output,output_digest,ordinal,error FROM workflow_attempts WHERE revision_id=? ORDER BY ordinal").bind(&revision).fetch_all(&mut *tx).await?;
            let active = attempts
                .iter()
                .filter(|r| r.get::<String, _>("status") == "running")
                .count();
            if active >= graph.max_concurrency as usize {
                continue;
            }
            let mut successes = HashMap::new();
            let mut counts = HashMap::new();
            let mut unavailable = HashSet::new();
            let mut killed: HashMap<String, i64> = HashMap::new();
            for a in &attempts {
                let node: String = a.get("node_id");
                counts.insert(node.clone(), a.get::<i64, _>("ordinal"));
                if a.get::<Option<String>, _>("error").as_deref() == Some(KILLED) {
                    *killed.entry(node.clone()).or_default() += 1;
                }
                match a.get::<String, _>("status").as_str() {
                    "succeeded" => {
                        let output: String = a.get("output");
                        let digest =
                            rushdino_common::orchestration::command_digest("graph_output", &output)
                                .map_err(|_| StoreError::Corrupt("graph output"))?;
                        if a.get::<Option<String>, _>("output_digest").as_deref()
                            != Some(digest.as_str())
                        {
                            return Err(StoreError::Corrupt("graph output digest"));
                        }
                        successes.insert(node, output);
                    }
                    "running" | "unknown" => {
                        unavailable.insert(node);
                    }
                    _ => {}
                }
            }
            let ready = graph.nodes.iter().find(|n| {
                !successes.contains_key(&n.id)
                    && !unavailable.contains(&n.id)
                    && n.depends_on.iter().all(|d| successes.contains_key(d))
            });
            let all_done = graph.nodes.iter().all(|n| successes.contains_key(&n.id));
            let node = if let Some(node) = ready {
                node.clone()
            } else if all_done
                && !unavailable.contains("__verify")
                && !successes.contains_key("__verify")
            {
                serde_json::from_value(json!({"id":"__verify","capability":"agent","instructions":"Evaluate every success criterion using only the supplied node outputs. Do not assert external actions occurred without evidence. For each evidence quote copy a short contiguous substring from the source output text exactly, without adding wrapping quotation marks, ellipses or punctuation. The server validates every quote as an exact substring; one supporting quote per criterion is sufficient. Return ONLY JSON: {\"passed\":true|false,\"criteria\":[{\"criterion\":\"exact criterion text\",\"passed\":true|false,\"evidence\":[{\"nodeId\":\"source node ID\",\"quote\":\"exact nonempty excerpt of that node output\"}]}],\"summary\":\"result or missing evidence\"}.","dependsOn":[],"inputs":[],"outputs":[],"timeoutSeconds":120,"maxAttempts":2})).map_err(|_|StoreError::Corrupt("verification node"))?
            } else {
                continue;
            };
            let ordinal = counts.get(&node.id).copied().unwrap_or(0) + 1;
            if ordinal - killed.get(&node.id).copied().unwrap_or(0) > i64::from(node.max_attempts) {
                set_state(&mut tx, &owner, &id, "failed", "node_attempt_limit_reached").await?;
                continue;
            }
            let inputs = if node.id == "__verify" {
                json!({"outputs":successes})
            } else {
                match rushdino_common::orchestration::build_workflow_node_inputs(
                    &graph, &node, &successes,
                ) {
                    Ok(inputs) => inputs,
                    Err(diagnostics) => {
                        events::bump_workflow(
                            &mut tx,
                            &owner,
                            &id,
                            "workflow_input_invalid",
                            &json!({"nodeId":node.id,"diagnostics":diagnostics}),
                            &now_rfc3339_millis(),
                        )
                        .await?;
                        set_state(&mut tx, &owner, &id, "failed", "node_input_invalid").await?;
                        continue;
                    }
                }
            };
            if encode(&inputs)?.len() > 65_536 {
                set_state(&mut tx, &owner, &id, "failed", "node_input_too_large").await?;
                continue;
            }
            let attempt = uuid::Uuid::new_v4().to_string();
            let policy: Value = serde_json::from_str(&work.get::<String, _>("admission_json"))
                .map_err(|_| StoreError::Corrupt("graph policy"))?;
            let model = policy["model"]
                .as_str()
                .ok_or(StoreError::Corrupt("model"))?
                .to_owned();
            let criteria = if node.id == "__verify" {
                crate::orchestration::workflow_specs::verifier_criteria(&mut tx, &id, &graph)
                    .await
                    .map_err(|_| StoreError::Corrupt("workflow spec criteria"))?
            } else {
                graph.criteria.clone()
            };
            let launch = GraphLaunch {
                owner,
                workflow_id: id,
                revision_id: revision,
                attempt_id: attempt,
                node,
                objective: graph.objective,
                criteria,
                inputs,
                provider_profile_id: policy["providerProfileId"]
                    .as_str()
                    .ok_or(StoreError::Corrupt("profile"))?
                    .into(),
                model,
            };
            let candidate = GraphCandidate {
                launch,
                work_version: work.get("work_version"),
                ordinal,
            };
            tx.commit().await?;
            return Ok(Some(candidate));
        }
        tx.commit().await?;
        Ok(None)
    }

    /// Reservation and launch intent commit together after selection is revalidated.
    pub(crate) async fn graph_claim(
        &self,
        candidate: GraphCandidate,
        provider: Option<&rushdino_providers::Provider>,
    ) -> Result<Option<GraphLaunch>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let launch = candidate.launch;
        let current: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM works WHERE owner_id=? AND work_id=? \
             AND state='executing' AND work_version=? AND revision_id=? AND deadline_at>?)",
        )
        .bind(&launch.owner)
        .bind(&launch.workflow_id)
        .bind(candidate.work_version)
        .bind(&launch.revision_id)
        .bind(now_rfc3339_millis())
        .fetch_one(&mut *tx)
        .await?;
        if !current {
            tx.commit().await?;
            return Ok(None);
        }
        let provider = provider.filter(|_| {
            launch.node.capability
                != rushdino_common::orchestration::WorkflowGraphCapability::Function
        });
        if let (Some(spend), Some(provider)) = (&self.spend, provider) {
            let request = SpendRequest {
                reservation_id: launch.attempt_id.clone(),
                origin: Origin::WorkflowNode,
                source_id: Some(launch.workflow_id.clone()),
                provider: rushdino_agent::spend::provider_label(provider).to_owned(),
                model: launch.model.clone(),
                subscription: provider.subscription_auth(),
                prompt_tokens: node_token_limit(&launch.node) - NODE_COMPLETION_ESTIMATE,
                completion_tokens: NODE_COMPLETION_ESTIMATE,
            };
            if spend.reserve_tx(&mut tx, &request).await? == Decision::Deny {
                system_pause(
                    &mut tx,
                    &launch.owner,
                    &launch.workflow_id,
                    PauseReason::BudgetExhausted,
                )
                .await?;
                tx.commit().await?;
                return Ok(None);
            }
        }
        let reservation = ReservationRequest {
            reservation_id: launch.attempt_id.clone(),
            kind: "graph_node".into(),
            tokens: node_token_limit(&launch.node),
            estimated_cost_usd: (launch.node.capability
                == rushdino_common::orchestration::WorkflowGraphCapability::Function)
                .then_some(0.0),
            process_slots: 1,
            planning: false,
            deadline: chrono::Utc::now()
                + chrono::Duration::seconds(launch.node.timeout_seconds as i64),
        };
        match ledger::reserve_tx(&mut tx, &launch.owner, &launch.workflow_id, &reservation).await {
            Ok(_) => {}
            Err(StoreError::BudgetExceeded(code)) => {
                if let Some(spend) = &self.spend {
                    spend
                        .settle_tx(&mut tx, &launch.attempt_id, Settlement::NoLaunch)
                        .await?;
                }
                set_state(&mut tx, &launch.owner, &launch.workflow_id, "failed", code).await?;
                tx.commit().await?;
                return Ok(None);
            }
            Err(error) => return Err(error),
        }
        sqlx::query("INSERT INTO workflow_attempts (attempt_id,owner_id,work_id,revision_id,node_id,ordinal,status,input_json,started_at) VALUES (?,?,?,?,?,?,'running',?,?)")
            .bind(&launch.attempt_id).bind(&launch.owner).bind(&launch.workflow_id).bind(&launch.revision_id).bind(&launch.node.id).bind(candidate.ordinal).bind(encode(&launch.inputs)?).bind(now_rfc3339_millis()).execute(&mut *tx).await?;
        events::bump_workflow(
            &mut tx,
            &launch.owner,
            &launch.workflow_id,
            "workflow_node_started",
            &json!({"nodeId":launch.node.id,"attemptId":launch.attempt_id}),
            &now_rfc3339_millis(),
        )
        .await?;
        tx.commit().await?;
        Ok(Some(launch))
    }

    pub(crate) async fn graph_finish(
        &self,
        launch: &GraphLaunch,
        result: Result<(String, Option<(u64, u64)>), String>,
        uncertain: bool,
    ) -> Result<Option<&'static str>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let status:String=sqlx::query_scalar("SELECT status FROM workflow_attempts WHERE attempt_id=? AND owner_id=? AND revision_id=?").bind(&launch.attempt_id).bind(&launch.owner).bind(&launch.revision_id).fetch_one(&mut *tx).await?;
        if status != "running" {
            return Ok(None);
        }
        let at = now_rfc3339_millis();
        let (mut status, output, mut error, usage) = match result {
            Ok((output, usage)) if !output.trim().is_empty() && output.len() <= 65_536 => {
                ("succeeded", Some(output), None, usage)
            }
            Ok((_, usage)) => (
                "failed",
                None,
                Some("empty or oversized node output".to_owned()),
                usage,
            ),
            Err(error) => (
                if uncertain { "unknown" } else { "failed" },
                None,
                Some(error),
                None,
            ),
        };
        if status == "succeeded" && launch.node.id != "__verify" {
            if let Err(diagnostics) = rushdino_common::orchestration::validate_workflow_node_output(
                &launch.node,
                output.as_deref().unwrap_or_default(),
            ) {
                status = "failed";
                error = Some(format!(
                    "node_output_invalid: {}",
                    serde_json::to_string(&diagnostics).unwrap_or_default()
                ));
            }
        }
        if status == "succeeded"
            && launch.node.id == "__verify"
            && !output
                .as_deref()
                .is_some_and(|raw| verification_passed(raw, &launch.criteria, &launch.inputs))
        {
            status = "failed";
            error = Some("workflow criteria were not verified".into());
            let raw = output.as_deref().unwrap_or_default();
            let failed = unverified_criteria(raw, &launch.criteria, &launch.inputs);
            crate::orchestration::workflow_specs::record_drift(
                &mut tx,
                &launch.workflow_id,
                &failed,
                raw,
            )
            .await
            .map_err(|_| StoreError::Corrupt("spec drift"))?;
        }
        let tokens = usage.map(|(prompt, completion)| prompt.saturating_add(completion));
        if tokens.is_some_and(|used| used > node_token_limit(&launch.node)) {
            status = "failed";
            error = Some("provider token usage exceeded the attempt reservation".into());
        }
        let digest = output
            .as_ref()
            .map(|s| rushdino_common::orchestration::command_digest("graph_output", s))
            .transpose()
            .map_err(|_| StoreError::invalid("output_digest"))?;
        sqlx::query("UPDATE workflow_attempts SET status=?,output=?,error=?,output_digest=?,completed_at=? WHERE attempt_id=?")
            .bind(status).bind(&output).bind(&error).bind(digest).bind(&at).bind(&launch.attempt_id).execute(&mut *tx).await?;
        budget_settlement::settle_tx(
            &mut tx,
            &launch.owner,
            &launch.workflow_id,
            &launch.attempt_id,
            if uncertain {
                ReservationSettlement::Unknown
            } else {
                ReservationSettlement::Finished {
                    actual_tokens: tokens,
                    actual_cost_usd: (launch.node.capability
                        == rushdino_common::orchestration::WorkflowGraphCapability::Function)
                        .then_some(0.0),
                }
            },
        )
        .await?;
        if let Some(spend) = &self.spend {
            spend
                .settle_tx(
                    &mut tx,
                    &launch.attempt_id,
                    if uncertain {
                        Settlement::Unknown
                    } else {
                        Settlement::Finished { usage }
                    },
                )
                .await?;
        }
        events::bump_workflow(
            &mut tx,
            &launch.owner,
            &launch.workflow_id,
            "workflow_node_finished",
            &json!({"nodeId":launch.node.id,"attemptId":launch.attempt_id,"status":status}),
            &at,
        )
        .await?;
        let row = sqlx::query("SELECT state,deadline_at,paused_at FROM works WHERE work_id=?")
            .bind(&launch.workflow_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut state: String = row.get("state");
        if matches!(state.as_str(), "executing" | "waiting_for_input")
            && row.get::<Option<String>, _>("paused_at").is_none()
            && row.get::<String, _>("deadline_at") <= at
        {
            set_state(
                &mut tx,
                &launch.owner,
                &launch.workflow_id,
                "failed",
                "deadline_expired",
            )
            .await?;
            state = "failed".into();
        }
        if uncertain {
            if !matches!(
                state.as_str(),
                "failed" | "cancelled" | "completed" | "unknown"
            ) {
                set_state(
                    &mut tx,
                    &launch.owner,
                    &launch.workflow_id,
                    "unknown",
                    "node_outcome_unknown",
                )
                .await?;
            }
        } else if state == "cancelling" {
            let pending:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM workflow_attempts WHERE work_id=? AND status IN ('running','unknown'))").bind(&launch.workflow_id).fetch_one(&mut *tx).await?;
            if !pending {
                set_state(
                    &mut tx,
                    &launch.owner,
                    &launch.workflow_id,
                    "cancelled",
                    "cancelled_by_operator",
                )
                .await?;
            }
        } else if !matches!(state.as_str(), "executing" | "waiting_for_input") {
            // Settle the attempt but never revive a failed or terminal Workflow.
        } else if status == "failed" {
            set_state(
                &mut tx,
                &launch.owner,
                &launch.workflow_id,
                "failed",
                "node_failed",
            )
            .await?;
        } else if launch.node.id == "__verify" {
            let verified = output
                .as_deref()
                .is_some_and(|raw| verification_passed(raw, &launch.criteria, &launch.inputs));

            set_state(
                &mut tx,
                &launch.owner,
                &launch.workflow_id,
                if verified { "completed" } else { "failed" },
                if verified {
                    "criteria_verified"
                } else {
                    "verification_failed"
                },
            )
            .await?;
        }
        tx.commit().await?;
        Ok(Some(status))
    }

    pub(crate) async fn graph_recover(&self) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query(
            "SELECT a.owner_id,a.work_id,a.attempt_id,a.node_id,a.revision_id,w.reason FROM workflow_attempts a JOIN works w ON w.work_id=a.work_id WHERE a.status='running'",
        )
        .fetch_all(&mut *tx)
        .await?;
        for row in rows {
            let owner: String = row.get("owner_id");
            let work: String = row.get("work_id");
            let attempt: String = row.get("attempt_id");
            let graph = commands::load_graph(&mut tx, &row.get::<String, _>("revision_id")).await?;
            let effectful = graph.nodes.iter().any(|node| {
                node.id == row.get::<String, _>("node_id")
                    && node.capability
                        == rushdino_common::orchestration::WorkflowGraphCapability::AgentSession
            });
            if !effectful && row.get::<String, _>("reason") == PauseReason::KillSwitch.as_str() {
                super::kill_switch::close_killed_tx(
                    &mut tx,
                    self.spend.as_deref(),
                    &owner,
                    &work,
                    &attempt,
                    &row.get::<String, _>("node_id"),
                )
                .await?;
                continue;
            }
            sqlx::query("UPDATE workflow_attempts SET status='unknown',error='server restarted before result commit' WHERE attempt_id=?").bind(&attempt).execute(&mut *tx).await?;
            budget_settlement::settle_tx(
                &mut tx,
                &owner,
                &work,
                &attempt,
                ReservationSettlement::Unknown,
            )
            .await?;
            if let Some(spend) = &self.spend {
                spend
                    .settle_tx(&mut tx, &attempt, Settlement::Unknown)
                    .await?;
            }
            let state: String = sqlx::query_scalar("SELECT state FROM works WHERE work_id=?")
                .bind(&work)
                .fetch_one(&mut *tx)
                .await?;
            if !matches!(
                state.as_str(),
                "failed" | "cancelled" | "completed" | "unknown"
            ) {
                set_state(&mut tx, &owner, &work, "unknown", "interrupted_node").await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }
}

const NODE_COMPLETION_ESTIMATE: u64 = 8_192;

/// Error of an attempt aborted by the kill switch; it does not count toward `maxAttempts`.
pub(super) const KILLED: &str = rushdino_agent::safety::KILL_SWITCH;

/// Pauses through a receipted graph command so the pause is replay-safe and
/// audited like an operator command.
pub(super) async fn system_pause(
    tx: &mut Transaction<'_, Sqlite>,
    owner: &str,
    workflow: &str,
    reason: PauseReason,
) -> Result<(), StoreError> {
    let version: i64 =
        sqlx::query_scalar("SELECT work_version FROM works WHERE owner_id=? AND work_id=?")
            .bind(owner)
            .bind(workflow)
            .fetch_one(&mut **tx)
            .await?;
    let command = GraphCommand {
        action: GraphAction::Pause,
        command_id: format!("system:{}:{workflow}:{version}", reason.as_str()),
        expected_version: version as u64,
        graph: None,
        reason: Some(reason),
    };
    commands::command_tx(tx, owner, workflow, &command, None).await?;
    Ok(())
}

// Semantic quality remains model-assessed. Every cited excerpt must nevertheless
// be traceable to the immutable output supplied to this verification attempt.
pub(super) fn verification_passed(raw: &str, criteria: &[String], inputs: &Value) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    !criteria.is_empty()
        && value["passed"] == true
        && value["summary"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        && value["criteria"].as_array().is_some_and(|items| {
            items.len() == criteria.len()
                && criteria
                    .iter()
                    .all(|criterion| criterion_verified(items, criterion, inputs))
        })
}

/// The criteria a verification output does not show as passed with evidence.
pub(super) fn unverified_criteria<'a>(
    raw: &str,
    criteria: &'a [String],
    inputs: &Value,
) -> Vec<&'a String> {
    let items = serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|value| value["criteria"].as_array().cloned())
        .unwrap_or_default();
    criteria
        .iter()
        .filter(|criterion| !criterion_verified(&items, criterion, inputs))
        .collect()
}

fn criterion_verified(items: &[Value], criterion: &str, inputs: &Value) -> bool {
    items
        .iter()
        .filter(|item| {
            item["criterion"].as_str() == Some(criterion)
                && item["passed"] == true
                && item["evidence"].as_array().is_some_and(|evidence| {
                    !evidence.is_empty()
                        && evidence.len() <= 16
                        && evidence.iter().all(|source| {
                            let Some(node) = source["nodeId"].as_str() else {
                                return false;
                            };
                            let Some(quote) =
                                source["quote"].as_str().filter(|s| !s.trim().is_empty())
                            else {
                                return false;
                            };
                            inputs["outputs"][node]
                                .as_str()
                                .is_some_and(|output| output.contains(quote))
                        })
                })
        })
        .count()
        == 1
}
