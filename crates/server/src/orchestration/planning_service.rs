//! Planner dispatch driven by durable state: the oldest queued Work without a revision
//! launches one fixture planning attempt on exactly the binding its resume validated.
use super::{
    cancel_service::barrier,
    connection_context as context,
    invocation::{self, PlannerOutcome, StopSignal},
    launch_window::LaunchWindow,
    result_archive::{ProcessIdentity, ResultArchive},
    work_store::{PlannerUsage, PlanningLaunch, PlanningVerdict, StoreError},
    NoLaunchProof, OrchestrationService, PilotApiError,
};
use chrono::{DateTime, Utc};
use rushdino_common::{
    orchestration::{parse_plan, plan_digest, validate_plan, FakeProbeConfig, PlanContext},
    PilotBudget, PilotWorkspace,
};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};

/// Immutable admission inputs a proposal is validated against.
struct PlanningPolicy {
    workspace: PilotWorkspace,
    budget: PilotBudget,
    has_objective: bool,
    criteria_count: usize,
    deadline: DateTime<Utc>,
}

struct Dispatch {
    owner: String,
    work: String,
    launch: PlanningLaunch,
    config: FakeProbeConfig,
    policy: PlanningPolicy,
}

impl OrchestrationService {
    /// Schedule dispatch after a committed resume or startup recovery. Never blocks the caller.
    pub(crate) fn start_planning_dispatch(self: &Arc<Self>) {
        if self.execution_enabled {
            tokio::spawn(self.clone().dispatch_planning());
        }
    }

    async fn dispatch_planning(self: Arc<Self>) {
        loop {
            // Background task: wait for any in-flight launch window instead of abandoning queued Work.
            let window = LaunchWindow::open(&self.launch_gate).await;
            let dispatch = match self.next_dispatch().await {
                Ok(Some(dispatch)) => dispatch,
                Ok(None) => return,
                Err(_) => {
                    tracing::error!("Planning dispatch stopped: persistence unavailable");
                    return;
                }
            };
            let stop = self.register_launch(&dispatch.launch.attempt_id, &dispatch.work);
            window.close();
            self.run_planning(dispatch, stop).await;
            self.start_coding_dispatch();
        }
    }

    /// Admit the next launch. Any per-Work obstacle holds that Work with a typed reason
    /// and moves on; only unavailable persistence stops the dispatcher.
    async fn next_dispatch(&self) -> Result<Option<Dispatch>, PilotApiError> {
        while let Some((owner, work, binding)) = self.store.next_planning_candidate().await? {
            let hold = |state: &'static str, reason: &'static str| {
                self.store.hold_planning(&owner, &work, state, reason)
            };
            let waiting = "waiting_for_connection";
            let Some(binding) = binding else {
                // Queued without a durable binding: a fresh resume must rebind it.
                hold(waiting, "connection_binding_missing").await?;
                continue;
            };
            let Ok(profile) = self.connection(&binding.connection_id).cloned() else {
                hold(waiting, "connection_policy_revoked").await?;
                continue;
            };
            let test_mode = self.pilot.as_ref().is_some_and(|p| p.test_mode);
            // Only an explicitly configured fixture may plan; live execution stays disabled.
            let Some(config) = context::fixture(&profile).filter(|_| test_mode).cloned() else {
                hold(waiting, "adapter_unqualified").await?;
                continue;
            };
            let snapshot = match self.store.get_work(&owner, &work).await {
                Ok(Some(snapshot)) => snapshot,
                Err(StoreError::Unavailable(error)) => {
                    return Err(StoreError::Unavailable(error).into())
                }
                _ => {
                    hold("waiting_for_input", "work_record_invalid").await?;
                    continue;
                }
            };
            if let Err(PilotApiError::Setup { body, .. }) =
                self.probe_policy(&snapshot, &binding.connection_id, None)
            {
                let code = match body["error"].as_str() {
                    Some("connection_decision_required") => "connection_decision_required",
                    Some("scope_policy_changed") => "scope_policy_changed",
                    _ => "connection_policy_revoked",
                };
                hold(waiting, code).await?;
                continue;
            }
            let unchanged = context::inspect(&profile)
                .await
                .is_ok_and(|ctx| ctx.fingerprint == binding.context_fingerprint);
            if !unchanged {
                hold(waiting, "connection_context_changed").await?;
                continue;
            }
            let Some(policy) = planning_policy(&snapshot) else {
                hold("waiting_for_input", "work_record_invalid").await?;
                continue;
            };
            match self
                .store
                .admit_planning(&owner, &work, &binding, config.timeout_ms)
                .await
            {
                Ok(launch) => {
                    return Ok(Some(Dispatch {
                        owner: owner.clone(),
                        work: work.clone(),
                        launch,
                        config,
                        policy,
                    }))
                }
                // An unresolved launch anywhere keeps the pilot-wide slot reserved.
                Err(StoreError::Conflict("invocation_unresolved")) => return Ok(None),
                Err(StoreError::Conflict("connection_evidence_stale")) => {
                    hold(waiting, "connection_evidence_stale").await?
                }
                Err(StoreError::BudgetExceeded(_)) => {
                    hold("waiting_for_input", "budget_exhausted").await?
                }
                Err(StoreError::Unavailable(error)) => {
                    return Err(StoreError::Unavailable(error).into())
                }
                // A Work no longer queued is simply not a candidate; anything else is held.
                Err(error) => hold("waiting_for_input", error.code()).await?,
            }
        }
        Ok(None)
    }

    async fn run_planning(&self, dispatch: Dispatch, mut stop: StopSignal) {
        let Dispatch {
            owner,
            work,
            mut launch,
            config,
            policy,
        } = dispatch;
        let barriers = self.barrier_dir();
        let output_limit =
            usize::try_from(config.max_output_bytes.min(policy.budget.max_output_bytes))
                .unwrap_or(usize::MAX);
        loop {
            barrier(barriers.as_deref(), "planning-before-launch").await;
            let window = LaunchWindow::open(&self.launch_gate).await;
            // The durable fence is read inside the window: a committed cancel is never launched.
            let fenced = self
                .store
                .invocation_fenced(&launch.attempt_id)
                .await
                .unwrap_or(true);
            // Recheck binary/context after committed intent; a change is positive no-launch evidence.
            let unchanged = match self.connection(&launch.connection_id) {
                Ok(profile) => context::inspect(profile)
                    .await
                    .is_ok_and(|ctx| ctx.fingerprint == launch.context_fingerprint),
                Err(_) => false,
            };
            let timeout = (launch.deadline - Utc::now())
                .to_std()
                .unwrap_or(Duration::ZERO);
            let (result, verdict, identity) = if fenced || !unchanged || timeout.is_zero() {
                let code = if fenced {
                    "work_cancelled"
                } else if unchanged {
                    "deadline_expired"
                } else {
                    "connection_context_changed"
                };
                (
                    json!({"code": code, "processStopped": true, "effectsKnown": true, "synthetic": true}),
                    PlanningVerdict::NoLaunch {
                        code: code.to_owned(),
                        proof: NoLaunchProof::PreSpawnValidationProvedNoChild,
                    },
                    None,
                )
            } else {
                let record_id = launch.attempt_id.clone();
                let store = self.store.clone();
                let recorded = window.clone();
                let hold = barriers.clone();
                let outcome = invocation::invoke_planner(
                    &config,
                    launch.input.clone(),
                    timeout,
                    output_limit,
                    stop.clone(),
                    move |identity| async move {
                        barrier(hold.as_deref(), "planning-after-spawn").await;
                        store
                            .record_process(
                                &record_id,
                                identity.pid,
                                &identity.invocation_token,
                                identity.start_marker.as_deref(),
                            )
                            .await?;
                        recorded.close();
                        Ok::<_, StoreError>(())
                    },
                )
                .await;
                let identity = outcome.identity.as_ref().map(|identity| ProcessIdentity {
                    pid: identity.pid,
                    invocation_token: identity.invocation_token.clone(),
                    start_marker: identity.start_marker.clone(),
                });
                let (result, verdict) = evaluate(outcome, &launch, &policy);
                (result, verdict, identity)
            };
            // An outcome without durable identity is persisted before the window closes;
            // a repair intent is admitted under the gate like every other admission.
            let _window = if window.is_open() {
                window
            } else {
                LaunchWindow::open(&self.launch_gate).await
            };
            let finished = async {
                let archive = ResultArchive::planning(
                    launch.attempt_id.clone(),
                    owner.clone(),
                    work.clone(),
                    identity,
                    result,
                    &verdict,
                    config.timeout_ms,
                )?;
                self.publish_result_archive(&archive).await?;
                self.store.finish_planning_archive(&archive, false).await
            }
            .await;
            self.release_launch(&launch.attempt_id);
            match finished {
                Ok(Some(next)) => {
                    // Registered inside the window that admitted the repair intent.
                    stop = self.register_launch(&next.attempt_id, &work);
                    launch = next;
                }
                Ok(None) => return,
                Err(_) => {
                    tracing::error!(
                        "Planning result persistence failed; durable intent remains unresolved"
                    );
                    return;
                }
            }
        }
    }
}

fn planning_policy(snapshot: &Value) -> Option<PlanningPolicy> {
    let policy = &snapshot["policySnapshot"];
    Some(PlanningPolicy {
        workspace: serde_json::from_value(policy["workspace"].clone()).ok()?,
        budget: serde_json::from_value(policy["budget"].clone()).ok()?,
        has_objective: snapshot["objective"].is_string(),
        criteria_count: snapshot["criteria"].as_array()?.len(),
        deadline: DateTime::parse_from_rfc3339(snapshot["deadline"].as_str()?)
            .ok()?
            .with_timezone(&Utc),
    })
}

/// Classify a finished invocation. Only a known, reaped, well-formed and fully
/// valid proposal becomes admissible; every other known outcome is a counted rejection.
fn evaluate(
    outcome: PlannerOutcome,
    launch: &PlanningLaunch,
    policy: &PlanningPolicy,
) -> (Value, PlanningVerdict) {
    let known = outcome.process_stopped && outcome.effects_known;
    let reply = outcome.reply.as_ref();
    let usage = PlannerUsage {
        tokens: reply.and_then(|r| r.actual_tokens),
        cost_usd: reply.and_then(|r| r.actual_cost_usd),
    };
    let effective_model = reply
        .and_then(|r| r.effective_model)
        .map(|_| rushdino_common::orchestration::FIXTURE_MODEL.to_owned());
    let verdict = if outcome.code == invocation::STOP_REQUESTED && outcome.process_stopped {
        PlanningVerdict::Stopped {
            code: outcome.code.to_owned(),
        }
    } else if !known {
        PlanningVerdict::Unknown {
            code: outcome.code.to_owned(),
        }
    } else if outcome.identity.is_none() {
        PlanningVerdict::NoLaunch {
            code: outcome.code.to_owned(),
            proof: NoLaunchProof::SpawnFailureProvedNoChild,
        }
    } else {
        classify_reply(
            outcome.code,
            reply,
            launch,
            policy,
            usage,
            effective_model.clone(),
        )
    };
    let code = match &verdict {
        PlanningVerdict::NoLaunch { code, .. }
        | PlanningVerdict::Unknown { code }
        | PlanningVerdict::Stopped { code }
        | PlanningVerdict::Rejected { code, .. } => code.as_str(),
        PlanningVerdict::Valid { .. } => "plan_valid",
    };
    let result = json!({
        "code": code,
        "processStopped": outcome.process_stopped,
        "effectsKnown": outcome.effects_known,
        "actualTokens": usage.tokens,
        "actualCostUsd": usage.cost_usd,
        "effectiveModel": effective_model,
        "synthetic": true,
    });
    (result, verdict)
}

fn classify_reply(
    code: &'static str,
    reply: Option<&rushdino_common::orchestration::PlannerReply>,
    launch: &PlanningLaunch,
    policy: &PlanningPolicy,
    usage: PlannerUsage,
    effective_model: Option<String>,
) -> PlanningVerdict {
    let rejected =
        |code: &str, plan_invalid, diagnostics, proposal_digest| PlanningVerdict::Rejected {
            code: code.to_owned(),
            plan_invalid,
            diagnostics,
            usage,
            effective_model: effective_model.clone(),
            proposal_digest,
        };
    let Some(reply) = reply else {
        return rejected(code, false, Vec::new(), None);
    };
    if usage
        .tokens
        .is_some_and(|tokens| tokens > launch.token_limit)
    {
        return rejected("planner_usage_exceeded", false, Vec::new(), None);
    }
    let plan = match parse_plan(&reply.plan) {
        Ok(plan) => plan,
        Err(diagnostics) => return rejected("plan_invalid", true, diagnostics, None),
    };
    let Ok(digest) = plan_digest(&plan) else {
        return rejected("plan_invalid", true, Vec::new(), None);
    };
    let remaining = (policy.deadline - Utc::now()).num_seconds().max(0) as u64;
    let diagnostics = validate_plan(
        &plan,
        &PlanContext {
            has_objective: policy.has_objective,
            criteria_count: policy.criteria_count,
            approved_tests: &policy
                .workspace
                .tests
                .iter()
                .map(|t| t.id.clone())
                .collect::<Vec<_>>(),
            editable_paths: &policy.workspace.editable_paths,
            required_inputs: &policy.workspace.required_inputs,
            max_plan_nodes: policy.budget.max_plan_nodes,
            max_attempts: policy.budget.max_attempts,
            max_planning_attempts: policy.budget.max_planning_attempts,
            remaining_seconds: remaining,
        },
    );
    if !diagnostics.is_empty() {
        return rejected("plan_invalid", true, diagnostics, Some(digest));
    }
    PlanningVerdict::Valid {
        plan: Box::new(plan),
        digest,
        usage,
        effective_model,
        validated_remaining_seconds: remaining,
    }
}
