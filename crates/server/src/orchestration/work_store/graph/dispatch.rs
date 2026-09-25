use super::super::{
    budget_settlement, ledger, ReservationRequest, ReservationSettlement, WorkStore,
};
use super::*;
use serde_json::json;
use sqlx::Row;
use std::collections::{HashMap, HashSet};

impl WorkStore {
    pub(crate) async fn graph_expire(&self) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows:Vec<(String,String)>=sqlx::query_as("SELECT w.owner_id,w.work_id FROM orchestration_works w JOIN orchestration_graph_revisions g ON g.revision_id=w.revision_id WHERE w.state IN ('queued','executing','waiting_for_input') AND w.deadline_at<=? LIMIT 64").bind(stamp(now())).fetch_all(&mut *tx).await?;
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
        let changed=sqlx::query("UPDATE orchestration_graph_attempts SET status='failed',error=?,completed_at=? WHERE attempt_id=? AND owner_id=? AND status='running'").bind(reason).bind(stamp(now())).bind(&launch.attempt_id).bind(&launch.owner).execute(&mut *tx).await?;
        if changed.rows_affected() == 1 {
            budget_settlement::settle_tx(
                &mut tx,
                &launch.owner,
                &launch.work_id,
                &launch.attempt_id,
                ReservationSettlement::NoLaunch {
                    proof: super::super::NoLaunchProof::PreSpawnValidationProvedNoChild,
                },
            )
            .await?;
            let state: String =
                sqlx::query_scalar("SELECT state FROM orchestration_works WHERE work_id=?")
                    .bind(&launch.work_id)
                    .fetch_one(&mut *tx)
                    .await?;
            if state == "cancelling" {
                let pending:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_graph_attempts WHERE work_id=? AND status IN ('running','unknown'))").bind(&launch.work_id).fetch_one(&mut *tx).await?;
                if !pending {
                    set_state(
                        &mut tx,
                        &launch.owner,
                        &launch.work_id,
                        "cancelled",
                        "cancelled_by_operator",
                    )
                    .await?;
                }
            } else if matches!(state.as_str(), "executing" | "waiting_for_input") {
                set_state(&mut tx, &launch.owner, &launch.work_id, "failed", reason).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }
    /// Called only by the process holding workflow dispatch ownership. Reservation
    /// and launch intent commit together; no external call happens before commit.
    pub(crate) async fn graph_claim(&self) -> Result<Option<GraphLaunch>, StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let works=sqlx::query("SELECT w.* FROM orchestration_works w JOIN orchestration_graph_revisions g ON g.revision_id=w.revision_id WHERE w.state='executing' ORDER BY w.updated_at,w.work_id").fetch_all(&mut *tx).await?;
        for work in works {
            let owner: String = work.get("owner_id");
            let id: String = work.get("work_id");
            let revision: String = work.get("revision_id");
            if work.get::<String, _>("deadline_at") <= stamp(now()) {
                set_state(&mut tx, &owner, &id, "failed", "deadline_expired").await?;
                continue;
            }
            let graph = commands::load_graph(&mut tx, &revision).await?;
            let attempts=sqlx::query("SELECT node_id,status,output,output_digest,ordinal FROM orchestration_graph_attempts WHERE revision_id=? ORDER BY ordinal").bind(&revision).fetch_all(&mut *tx).await?;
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
            for a in &attempts {
                let node: String = a.get("node_id");
                counts.insert(node.clone(), a.get::<i64, _>("ordinal"));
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
                serde_json::from_value(json!({"id":"__verify","capability":"agent","instructions":"Evaluate every success criterion using only the supplied node outputs. Do not assert external actions occurred without evidence. Return ONLY JSON: {\"passed\":true|false,\"criteria\":[{\"criterion\":\"exact criterion text\",\"passed\":true|false,\"evidence\":[{\"nodeId\":\"source node ID\",\"quote\":\"exact nonempty excerpt of that node output\"}]}],\"summary\":\"result or missing evidence\"}.","dependsOn":[],"inputs":[],"outputs":[],"timeoutSeconds":120,"maxAttempts":2})).map_err(|_|StoreError::Corrupt("verification node"))?
            } else {
                continue;
            };
            let ordinal = counts.get(&node.id).copied().unwrap_or(0) + 1;
            if ordinal > i64::from(node.max_attempts) {
                set_state(&mut tx, &owner, &id, "failed", "node_attempt_limit_reached").await?;
                continue;
            }
            let inputs = if node.id == "__verify" {
                json!({"outputs":successes})
            } else {
                let mut outputs = serde_json::Map::new();
                for producer in &graph.nodes {
                    for output in &producer.outputs {
                        if node.inputs.contains(output) {
                            if let Some(value) = successes.get(&producer.id) {
                                outputs.insert(output.clone(), json!(value));
                            }
                        }
                    }
                }
                json!({"outputs":outputs})
            };
            if encode(&inputs)?.len() > 65_536 {
                set_state(&mut tx, &owner, &id, "failed", "node_input_too_large").await?;
                continue;
            }
            let attempt = uuid::Uuid::new_v4().to_string();
            let reservation = ReservationRequest {
                reservation_id: attempt.clone(),
                kind: "graph_node".into(),
                tokens: NODE_TOKEN_LIMIT,
                estimated_cost_usd: None,
                process_slots: 1,
                planning: false,
                deadline: now() + chrono::Duration::seconds(node.timeout_seconds as i64),
            };
            match ledger::reserve_tx(&mut tx, &owner, &id, &reservation).await {
                Ok(_) => {}
                Err(StoreError::BudgetExceeded(code)) => {
                    set_state(&mut tx, &owner, &id, "failed", code).await?;
                    continue;
                }
                Err(error) => return Err(error),
            }
            sqlx::query("INSERT INTO orchestration_graph_attempts (attempt_id,owner_id,work_id,revision_id,node_id,ordinal,status,input_json,started_at) VALUES (?,?,?,?,?,?,'running',?,?)")
                .bind(&attempt).bind(&owner).bind(&id).bind(&revision).bind(&node.id).bind(ordinal).bind(encode(&inputs)?).bind(stamp(now())).execute(&mut *tx).await?;
            events::bump_work(
                &mut tx,
                &owner,
                &id,
                "workflow_node_started",
                &json!({"nodeId":node.id,"attemptId":attempt}),
                &stamp(now()),
            )
            .await?;
            let policy: Value =
                serde_json::from_str(&work.get::<String, _>("policy_snapshot_json"))
                    .map_err(|_| StoreError::Corrupt("graph policy"))?;
            let launch = GraphLaunch {
                owner,
                work_id: id,
                revision_id: revision,
                attempt_id: attempt,
                node,
                objective: graph.objective,
                criteria: graph.criteria,
                inputs,
                provider_profile_id: policy["providerProfileId"]
                    .as_str()
                    .ok_or(StoreError::Corrupt("profile"))?
                    .into(),
                model: policy["model"]
                    .as_str()
                    .ok_or(StoreError::Corrupt("model"))?
                    .into(),
            };
            tx.commit().await?;
            return Ok(Some(launch));
        }
        tx.commit().await?;
        Ok(None)
    }

    pub(crate) async fn graph_finish(
        &self,
        launch: &GraphLaunch,
        result: Result<(String, Option<u64>), String>,
        uncertain: bool,
    ) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        let status:String=sqlx::query_scalar("SELECT status FROM orchestration_graph_attempts WHERE attempt_id=? AND owner_id=? AND revision_id=?").bind(&launch.attempt_id).bind(&launch.owner).bind(&launch.revision_id).fetch_one(&mut *tx).await?;
        if status != "running" {
            return Ok(());
        }
        let at = stamp(now());
        let (mut status, output, mut error, tokens) = match result {
            Ok((output, tokens)) if !output.trim().is_empty() && output.len() <= 65_536 => {
                ("succeeded", Some(output), None, tokens)
            }
            Ok((_, tokens)) => (
                "failed",
                None,
                Some("empty or oversized node output".to_owned()),
                tokens,
            ),
            Err(error) => (
                if uncertain { "unknown" } else { "failed" },
                None,
                Some(error),
                None,
            ),
        };
        if status == "succeeded"
            && launch.node.id == "__verify"
            && !output
                .as_deref()
                .is_some_and(|raw| verification_passed(raw, &launch.criteria, &launch.inputs))
        {
            status = "failed";
            error = Some("workflow criteria were not verified".into());
        }
        if tokens.is_some_and(|used| used > NODE_TOKEN_LIMIT) {
            status = "failed";
            error = Some("provider token usage exceeded the attempt reservation".into());
        }
        let digest = output
            .as_ref()
            .map(|s| rushdino_common::orchestration::command_digest("graph_output", s))
            .transpose()
            .map_err(|_| StoreError::invalid("output_digest"))?;
        sqlx::query("UPDATE orchestration_graph_attempts SET status=?,output=?,error=?,output_digest=?,completed_at=? WHERE attempt_id=?")
            .bind(status).bind(&output).bind(&error).bind(digest).bind(&at).bind(&launch.attempt_id).execute(&mut *tx).await?;
        budget_settlement::settle_tx(
            &mut tx,
            &launch.owner,
            &launch.work_id,
            &launch.attempt_id,
            if uncertain {
                ReservationSettlement::Unknown
            } else {
                ReservationSettlement::Finished {
                    actual_tokens: tokens,
                    actual_cost_usd: None,
                }
            },
        )
        .await?;
        events::bump_work(
            &mut tx,
            &launch.owner,
            &launch.work_id,
            "workflow_node_finished",
            &json!({"nodeId":launch.node.id,"attemptId":launch.attempt_id,"status":status}),
            &at,
        )
        .await?;
        let row = sqlx::query("SELECT state,deadline_at FROM orchestration_works WHERE work_id=?")
            .bind(&launch.work_id)
            .fetch_one(&mut *tx)
            .await?;
        let mut state: String = row.get("state");
        if matches!(state.as_str(), "executing" | "waiting_for_input")
            && row.get::<String, _>("deadline_at") <= at
        {
            set_state(
                &mut tx,
                &launch.owner,
                &launch.work_id,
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
                    &launch.work_id,
                    "unknown",
                    "node_outcome_unknown",
                )
                .await?;
            }
        } else if state == "cancelling" {
            let pending:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM orchestration_graph_attempts WHERE work_id=? AND status IN ('running','unknown'))").bind(&launch.work_id).fetch_one(&mut *tx).await?;
            if !pending {
                set_state(
                    &mut tx,
                    &launch.owner,
                    &launch.work_id,
                    "cancelled",
                    "cancelled_by_operator",
                )
                .await?;
            }
        } else if !matches!(state.as_str(), "executing" | "waiting_for_input") {
            // Settle the attempt but never revive a failed or terminal Work.
        } else if status == "failed" {
            set_state(
                &mut tx,
                &launch.owner,
                &launch.work_id,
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
                &launch.work_id,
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
        Ok(())
    }

    pub(crate) async fn graph_recover(&self) -> Result<(), StoreError> {
        let mut tx = self.pool.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("UPDATE orchestration_graph_deliveries SET status='unknown',error='server restarted before delivery acknowledgement' WHERE status='sending'").execute(&mut *tx).await?;
        let rows=sqlx::query("SELECT owner_id,work_id,attempt_id FROM orchestration_graph_attempts WHERE status='running'").fetch_all(&mut *tx).await?;
        for row in rows {
            let owner: String = row.get("owner_id");
            let work: String = row.get("work_id");
            let attempt: String = row.get("attempt_id");
            sqlx::query("UPDATE orchestration_graph_attempts SET status='unknown',error='server restarted before result commit' WHERE attempt_id=?").bind(&attempt).execute(&mut *tx).await?;
            budget_settlement::settle_tx(
                &mut tx,
                &owner,
                &work,
                &attempt,
                ReservationSettlement::Unknown,
            )
            .await?;
            let state: String =
                sqlx::query_scalar("SELECT state FROM orchestration_works WHERE work_id=?")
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
                && criteria.iter().all(|criterion| {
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
                                            let Some(quote) = source["quote"]
                                                .as_str()
                                                .filter(|s| !s.trim().is_empty())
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
                })
        })
}
