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
            if uses_model_tokens(&launch.node) {
                if let Some(spend) = &self.spend {
                    spend
                        .settle_tx(&mut tx, &launch.attempt_id, Settlement::NoLaunch)
                        .await?;
                }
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
        self.graph_ready_filtered(preparing, None).await
    }

    /// Select only version 4 script work for the no-engine script dispatcher.
    pub(crate) async fn graph_ready_scripts(
        &self,
        preparing: &HashSet<String>,
    ) -> Result<Option<GraphCandidate>, StoreError> {
        self.graph_ready_filtered(preparing, Some(4)).await
    }

    async fn graph_ready_filtered(
        &self,
        preparing: &HashSet<String>,
        schema_version: Option<u32>,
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
            if schema_version.is_some_and(|expected| graph.schema_version != expected) {
                continue;
            }
            let attempts=sqlx::query("SELECT node_id,status,output,output_digest,node_validation_json,ordinal,error FROM workflow_attempts WHERE revision_id=? ORDER BY ordinal").bind(&revision).fetch_all(&mut *tx).await?;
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
                        if graph.schema_version == 4 && node != "__verify" {
                            let contract = graph
                                .nodes
                                .iter()
                                .find(|candidate| candidate.id == node)
                                .ok_or(StoreError::Corrupt("script graph node"))?;
                            let validator = contract
                                .validator
                                .as_ref()
                                .ok_or(StoreError::Corrupt("script node validator"))?;
                            let candidate_inputs = json!({"outputs": {node.clone(): output}});
                            let report: Option<String> = a.get("node_validation_json");
                            if rushdino_common::orchestration::validate_workflow_node_output(
                                contract, &output,
                            )
                            .is_err()
                                || !report.as_deref().is_some_and(|raw| {
                                    validator_passed(raw, &validator.criteria, &candidate_inputs)
                                })
                            {
                                return Err(StoreError::Corrupt("script node validation"));
                            }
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
                if graph.schema_version == 4 {
                    let validator = graph
                        .validator
                        .as_ref()
                        .ok_or(StoreError::Corrupt("workflow validator"))?;
                    rushdino_common::orchestration::WorkflowNode {
                        id: "__verify".into(),
                        capability: rushdino_common::orchestration::WorkflowGraphCapability::Script,
                        agent_id: None,
                        instructions: String::new(),
                        depends_on: Vec::new(),
                        inputs: Vec::new(),
                        outputs: Vec::new(),
                        timeout_seconds: 120,
                        max_attempts: 2,
                        covers: Vec::new(),
                        function: None,
                        script: Some(rushdino_common::orchestration::WorkflowScript {
                            source: validator.source.clone(),
                        }),
                        validator: None,
                        input_schema: Some(json!({"type":"object"})),
                        output_schema: Some(json!({"type":"object"})),
                        arguments: json!({}),
                    }
                } else {
                    serde_json::from_value(json!({"id":"__verify","capability":"agent","instructions":"Evaluate every success criterion using only the supplied node outputs. Do not assert external actions occurred without evidence. Mark a criterion passed:false when no output shows it; never quote the criterion text itself. Judge only the listed criteria, not the wider Task; the top-level passed is true exactly when every listed criterion passed. For each evidence quote copy a short contiguous substring from the source output text exactly, without adding wrapping quotation marks, ellipses or punctuation. The server validates every quote as an exact substring; one supporting quote per criterion is sufficient. Return ONLY JSON: {\"passed\":true|false,\"criteria\":[{\"criterion\":\"exact criterion text\",\"passed\":true|false,\"evidence\":[{\"nodeId\":\"source node ID\",\"quote\":\"exact nonempty excerpt of that node output\"}]}],\"summary\":\"result or missing evidence\"}.","dependsOn":[],"inputs":[],"outputs":[],"timeoutSeconds":120,"maxAttempts":2})).map_err(|_|StoreError::Corrupt("verification node"))?
                }
            } else {
                continue;
            };
            let ordinal = counts.get(&node.id).copied().unwrap_or(0) + 1;
            if ordinal - killed.get(&node.id).copied().unwrap_or(0) > i64::from(node.max_attempts) {
                set_state(&mut tx, &owner, &id, "failed", "node_attempt_limit_reached").await?;
                continue;
            }
            let inputs = if node.id == "__verify" {
                if graph.schema_version == 4 {
                    let mut outputs = prior_task_batch_outputs(&mut tx, &id).await?;
                    for (node_id, output) in &successes {
                        if node_id != "__verify" {
                            outputs.insert(node_id.clone(), output.clone());
                        }
                    }
                    json!({"outputs":outputs})
                } else {
                    json!({"outputs":successes})
                }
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
            let criteria = if node.id == "__verify" && graph.schema_version == 4 {
                graph
                    .validator
                    .as_ref()
                    .ok_or(StoreError::Corrupt("workflow validator"))?
                    .criteria
                    .clone()
            } else if node.id == "__verify" {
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
        let parent_stopped:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM task_phases p LEFT JOIN task_script_batches b ON b.phase_id=p.phase_id JOIN tasks t ON t.owner_id=p.owner_id AND t.task_id=p.task_id WHERE p.owner_id=? AND COALESCE(b.workflow_id,p.workflow_id)=? AND t.state NOT IN ('running','needs_attention'))").bind(&launch.owner).bind(&launch.workflow_id).fetch_one(&mut *tx).await?;
        if parent_stopped {
            tx.commit().await?;
            return Ok(None);
        }
        // Sessions meter each provider call; a single Agent call is reserved here.
        let single_call = launch.node.capability
            == rushdino_common::orchestration::WorkflowGraphCapability::Agent;
        let spend_reserved = single_call && self.spend.is_some() && provider.is_some();
        let provider = provider.filter(|_| single_call);
        if let (Some(spend), Some(provider)) = (&self.spend, provider) {
            let request = SpendRequest {
                reservation_id: launch.attempt_id.clone(),
                origin: Origin::WorkflowNode,
                source_id: Some(launch.workflow_id.clone()),
                provider: rushdino_agent::spend::provider_label(provider).to_owned(),
                model: launch.model.clone(),
                subscription: provider.subscription_auth(),
                prompt_tokens: node_token_limit(&launch.node)
                    .saturating_sub(NODE_COMPLETION_ESTIMATE),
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
            estimated_cost_usd: (!uses_model_tokens(&launch.node)).then_some(0.0),
            process_slots: 1,
            planning: false,
            deadline: chrono::Utc::now()
                + chrono::Duration::seconds(launch.node.timeout_seconds as i64),
        };
        match ledger::reserve_tx(&mut tx, &launch.owner, &launch.workflow_id, &reservation).await {
            Ok(_) => {}
            Err(StoreError::BudgetExceeded(code)) => {
                if spend_reserved {
                    let spend = self.spend.as_ref().expect("reserved spend ledger");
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

    /// Store a script validator report and its exact candidate before the
    /// script attempt can become a successful graph output.
    pub(crate) async fn graph_record_validation(
        &self,
        launch: &GraphLaunch,
        candidate: &str,
        report: &str,
    ) -> Result<bool, StoreError> {
        if launch.node.capability != rushdino_common::orchestration::WorkflowGraphCapability::Script
            || launch.node.id == "__verify"
        {
            return Err(StoreError::invalid("script_node_required"));
        }
        if candidate.trim().is_empty() || candidate.len() > 65_536 || report.len() > 65_536 {
            return Err(StoreError::invalid("script_validation_size"));
        }
        let validator = launch
            .node
            .validator
            .as_ref()
            .ok_or(StoreError::Corrupt("script node validator"))?;
        let report_value = match serde_json::from_str::<Value>(report) {
            Ok(value @ Value::Object(_)) => value,
            Ok(value) => json!({
                "passed": false,
                "summary": "validator report must be an object",
                "report": value,
            }),
            Err(_) => json!({
                "passed": false,
                "summary": "validator report is not valid JSON",
                "raw": report,
            }),
        };
        let report_json = serde_json::to_string(&report_value)
            .map_err(|_| StoreError::invalid("script_validation_report"))?;
        let digest = rushdino_common::orchestration::command_digest("graph_output", candidate)
            .map_err(|_| StoreError::invalid("output_digest"))?;
        let candidate_inputs = json!({"outputs": {launch.node.id.clone(): candidate}});
        let output_valid =
            rushdino_common::orchestration::validate_workflow_node_output(&launch.node, candidate)
                .is_ok();
        let passed =
            output_valid && validator_passed(&report_json, &validator.criteria, &candidate_inputs);

        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT status,output,output_digest,node_validation_json FROM workflow_attempts WHERE attempt_id=? AND owner_id=? AND work_id=? AND revision_id=? AND node_id=?")
            .bind(&launch.attempt_id)
            .bind(&launch.owner)
            .bind(&launch.workflow_id)
            .bind(&launch.revision_id)
            .bind(&launch.node.id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NotFound)?;
        if row.get::<String, _>("status") != "running" {
            return Err(StoreError::invalid("script_validation_attempt_not_running"));
        }
        let existing_candidate: Option<String> = row.get("output");
        let existing_digest: Option<String> = row.get("output_digest");
        let existing_report: Option<String> = row.get("node_validation_json");
        if existing_candidate.is_some() || existing_digest.is_some() || existing_report.is_some() {
            let same_report = existing_report
                .as_deref()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                == Some(report_value.clone());
            if existing_candidate.as_deref() == Some(candidate)
                && existing_digest.as_deref() == Some(digest.as_str())
                && same_report
            {
                tx.commit().await?;
                return Ok(passed);
            }
            return Err(StoreError::invalid(
                "script_validation_attempt_already_recorded",
            ));
        }
        sqlx::query("UPDATE workflow_attempts SET output=?,output_digest=?,node_validation_json=? WHERE attempt_id=? AND status='running' AND node_validation_json IS NULL")
            .bind(candidate)
            .bind(digest)
            .bind(report_json)
            .bind(&launch.attempt_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(passed)
    }

    pub(crate) async fn graph_finish(
        &self,
        launch: &GraphLaunch,
        result: Result<(String, Option<(u64, u64)>), String>,
        uncertain: bool,
    ) -> Result<Option<&'static str>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let attempt = sqlx::query("SELECT status,output,node_validation_json,output_digest FROM workflow_attempts WHERE attempt_id=? AND owner_id=? AND revision_id=?")
            .bind(&launch.attempt_id)
            .bind(&launch.owner)
            .bind(&launch.revision_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(StoreError::NotFound)?;
        let status: String = attempt.get("status");
        if status != "running" {
            return Ok(None);
        }
        let persisted_candidate: Option<String> = attempt.get("output");
        let persisted_validation: Option<String> = attempt.get("node_validation_json");
        let persisted_digest: Option<String> = attempt.get("output_digest");
        let at = now_rfc3339_millis();
        let (mut status, mut output, mut error, usage) = match result {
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
        if status == "succeeded"
            && launch.node.capability
                == rushdino_common::orchestration::WorkflowGraphCapability::Script
            && launch.node.id != "__verify"
        {
            let validator = launch
                .node
                .validator
                .as_ref()
                .ok_or(StoreError::Corrupt("script node validator"))?;
            let candidate = output.as_deref().unwrap_or_default();
            let candidate_inputs = json!({"outputs": {launch.node.id.clone(): candidate}});
            let digest = rushdino_common::orchestration::command_digest("graph_output", candidate)
                .map_err(|_| StoreError::invalid("output_digest"))?;
            let unchanged_candidate = persisted_candidate.as_deref() == Some(candidate)
                && persisted_digest.as_deref() == Some(digest.as_str());
            let passed = persisted_validation.as_deref().is_some_and(|report| {
                validator_passed(report, &validator.criteria, &candidate_inputs)
            });
            if !unchanged_candidate || !passed {
                status = "failed";
                error = Some("script node validation was missing, rejected, or changed".into());
            }
        }
        if launch.node.capability == rushdino_common::orchestration::WorkflowGraphCapability::Script
            && launch.node.id != "__verify"
            && persisted_candidate.is_some()
        {
            output = persisted_candidate.clone();
        }
        let tokens = usage.map(|(prompt, completion)| prompt.saturating_add(completion));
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
                    actual_cost_usd: (!uses_model_tokens(&launch.node)).then_some(0.0),
                }
            },
        )
        .await?;
        if uses_model_tokens(&launch.node) {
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
            let node_id: String = row.get("node_id");
            let capability = graph
                .nodes
                .iter()
                .find(|node| node.id == node_id)
                .map(|node| node.capability)
                .or_else(|| {
                    (node_id == "__verify" && graph.schema_version == 4)
                        .then_some(rushdino_common::orchestration::WorkflowGraphCapability::Script)
                });
            let effectful = matches!(
                capability,
                Some(
                    rushdino_common::orchestration::WorkflowGraphCapability::AgentSession
                        | rushdino_common::orchestration::WorkflowGraphCapability::Script
                )
            );
            if !effectful && row.get::<String, _>("reason") == PauseReason::KillSwitch.as_str() {
                super::kill_switch::close_killed_tx(
                    &mut tx,
                    self.spend.as_deref(),
                    &owner,
                    &work,
                    &attempt,
                    &row.get::<String, _>("node_id"),
                    capability.is_some_and(|capability| {
                        matches!(
                            capability,
                            rushdino_common::orchestration::WorkflowGraphCapability::Agent
                                | rushdino_common::orchestration::WorkflowGraphCapability::AgentSession
                        )
                    }),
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
            if capability.is_some_and(|capability| {
                matches!(
                    capability,
                    rushdino_common::orchestration::WorkflowGraphCapability::Agent
                        | rushdino_common::orchestration::WorkflowGraphCapability::AgentSession
                )
            }) {
                if let Some(spend) = &self.spend {
                    spend
                        .settle_tx(&mut tx, &attempt, Settlement::Unknown)
                        .await?;
                }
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

async fn prior_task_batch_outputs(
    tx: &mut Transaction<'_, Sqlite>,
    workflow_id: &str,
) -> Result<HashMap<String, String>, StoreError> {
    let rows = sqlx::query(
        "SELECT b.ordinal,b.graph_json,a.node_id,a.output,a.output_digest,a.node_validation_json \
         FROM task_script_batches current \
         JOIN task_script_batches b ON b.phase_id=current.phase_id AND b.ordinal<current.ordinal \
         JOIN workflow_attempts a ON a.work_id=b.workflow_id AND a.owner_id=b.owner_id \
         WHERE current.workflow_id=? AND a.status='succeeded' AND a.node_id<>'__verify' \
         ORDER BY b.ordinal,a.ordinal",
    )
    .bind(workflow_id)
    .fetch_all(&mut **tx)
    .await?;
    let mut outputs = HashMap::new();
    for row in rows {
        let ordinal: i64 = row.get("ordinal");
        let graph_json: String = row.get("graph_json");
        let graph: WorkflowGraph = serde_json::from_str(&graph_json)
            .map_err(|_| StoreError::Corrupt("task script batch graph"))?;
        if graph.schema_version != 4 {
            continue;
        }
        let node_id: String = row.get("node_id");
        let Some(node) = graph.nodes.iter().find(|node| node.id == node_id) else {
            continue;
        };
        let Some(validator) = node.validator.as_ref() else {
            continue;
        };
        let Some(output) = row.get::<Option<String>, _>("output") else {
            continue;
        };
        let digest = rushdino_common::orchestration::command_digest("graph_output", &output)
            .map_err(|_| StoreError::Corrupt("task script batch output"))?;
        if row.get::<Option<String>, _>("output_digest").as_deref() != Some(digest.as_str())
            || rushdino_common::orchestration::validate_workflow_node_output(node, &output).is_err()
        {
            continue;
        }
        let candidate_inputs = json!({"outputs": {node_id.clone(): output}});
        let report: Option<String> = row.get("node_validation_json");
        if !report
            .as_deref()
            .is_some_and(|raw| validator_passed(raw, &validator.criteria, &candidate_inputs))
        {
            continue;
        }
        outputs.insert(format!("batch{ordinal}_{node_id}"), output);
    }
    Ok(outputs)
}

const NODE_COMPLETION_ESTIMATE: u64 = 8_192;

pub(super) fn uses_model_tokens(node: &rushdino_common::orchestration::WorkflowNode) -> bool {
    matches!(
        node.capability,
        rushdino_common::orchestration::WorkflowGraphCapability::Agent
            | rushdino_common::orchestration::WorkflowGraphCapability::AgentSession
    )
}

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
// The per-criterion verdicts decide: models often set the overall flag from the
// whole Task rather than this Workflow's criteria, contradicting their own items.
pub(super) fn verification_passed(raw: &str, criteria: &[String], inputs: &Value) -> bool {
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    !criteria.is_empty()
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
                                .is_some_and(|output| quote_found(output, quote))
                        })
                })
        })
        .count()
        == 1
}

/// Whether `quote` appears in a node output, ignoring case and whitespace runs. A JSON output
/// is also searched through its decoded string values, so quotes need not repeat its escapes.
pub(crate) fn quote_found(output: &str, quote: &str) -> bool {
    fn normalize(text: &str) -> String {
        text.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }
    fn strings(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => out.push(text.clone()),
            Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
            Value::Object(fields) => fields.values().for_each(|field| strings(field, out)),
            _ => {}
        }
    }
    let quote = normalize(quote);
    if quote.is_empty() {
        return false;
    }
    if normalize(output).contains(&quote) {
        return true;
    }
    serde_json::from_str::<Value>(output).is_ok_and(|value| {
        let mut values = Vec::new();
        strings(&value, &mut values);
        values.iter().any(|text| normalize(text).contains(&quote))
    })
}
