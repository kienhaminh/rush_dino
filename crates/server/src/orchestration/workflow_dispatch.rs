//! The Workflow dispatcher loop: claims ready nodes and runs each attempt to a
//! committed result, a no-launch settlement, or a kill-switch abort.
use std::{
    collections::HashSet,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

use rushdino_agent::{
    background_model::BackgroundChoice,
    safety::ItemKind,
    tracing::{ModelIdentity, TraceContext},
    AgentEngine,
};
use rushdino_common::{AppError, Result};
use rushdino_providers::{types::ChatRequest, ProviderService};
use serde_json::Value;
use tokio::sync::{broadcast, Semaphore};

use super::{
    activation::DispatchOwnership,
    workflow_service::store_error,
    workflow_store::{
        graph::{GraphCandidate, GraphLaunch},
        StoreError, WorkflowStore,
    },
    workflow_trace::{self, AttemptEnd},
    OrchestrationService,
};
use crate::runtime_state::RuntimeState;

const MAX_CONCURRENT_ATTEMPTS: usize = 4;

struct GraphDispatcher {
    store: WorkflowStore,
    safety: Arc<rushdino_agent::safety::Safety>,
    preparing: Mutex<HashSet<String>>,
}

struct PreparingWorkflow {
    dispatcher: Arc<GraphDispatcher>,
    workflow_id: String,
}

impl Drop for PreparingWorkflow {
    fn drop(&mut self) {
        self.dispatcher
            .preparing
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.workflow_id);
    }
}

enum Tick {
    Stop,
    Wait(Duration),
    Launched,
}

enum Execution {
    Killed,
    Finished {
        result: std::result::Result<(String, Option<(u64, u64)>), String>,
        uncertain: bool,
        timed_out: bool,
    },
}

#[derive(Default)]
struct TraceSweeps {
    recovered: bool,
    last_sweep: Option<Instant>,
}

impl OrchestrationService {
    pub(crate) async fn start_graph_dispatch(
        self: &Arc<Self>,
        runtime: Weak<RuntimeState>,
        broadcast: broadcast::Sender<Value>,
    ) -> Result<()> {
        let _ = self.runtime.set(runtime.clone());
        let Some(ownership) = &self.graph_ownership else {
            return Ok(());
        };
        self.apply_kill_switch(self.safety.kill_switch.engaged())
            .await?;
        self.store.graph_recover().await.map_err(store_error)?;
        // Graph tasks must not keep the dispatcher lock after the application drops.
        let ownership = Arc::downgrade(ownership);
        let dispatcher = Arc::new(GraphDispatcher {
            store: self.store.clone(),
            safety: self.safety.clone(),
            preparing: Mutex::default(),
        });
        tokio::spawn(dispatcher.run(runtime, ownership, broadcast));
        Ok(())
    }
}

impl GraphDispatcher {
    async fn run(
        self: Arc<Self>,
        runtime: Weak<RuntimeState>,
        ownership: Weak<DispatchOwnership>,
        broadcast: broadcast::Sender<Value>,
    ) {
        let semaphore = Arc::new(Semaphore::new(MAX_CONCURRENT_ATTEMPTS));
        let mut sweeps = TraceSweeps::default();
        loop {
            match self
                .tick(&runtime, &ownership, &broadcast, &semaphore, &mut sweeps)
                .await
            {
                Tick::Stop => break,
                Tick::Wait(delay) => tokio::time::sleep(delay).await,
                Tick::Launched => {}
            }
        }
    }

    /// One pass: housekeeping, then at most one claimed launch.
    async fn tick(
        self: &Arc<Self>,
        runtime: &Weak<RuntimeState>,
        ownership: &Weak<DispatchOwnership>,
        broadcast: &broadcast::Sender<Value>,
        semaphore: &Arc<Semaphore>,
        sweeps: &mut TraceSweeps,
    ) -> Tick {
        if runtime.strong_count() == 0 {
            return Tick::Stop;
        }
        let Some(dispatch_guard) = ownership.upgrade() else {
            return Tick::Stop;
        };
        self.expire_and_publish(broadcast).await;
        let Some(state) = runtime.upgrade() else {
            return Tick::Stop;
        };
        let Ok(engine) = state.engine() else {
            return Tick::Wait(Duration::from_millis(500));
        };
        let choices = state.background_choices();
        drop(state);
        self.sweep_traces(&engine, sweeps).await;
        if self.safety.kill_switch.engaged() {
            return Tick::Wait(Duration::from_millis(250));
        }
        let Ok(permit) = semaphore.clone().try_acquire_owned() else {
            return Tick::Wait(Duration::from_millis(100));
        };
        let preparing = self
            .preparing
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        match self.store.graph_ready(&preparing).await {
            Ok(Some(candidate)) => {
                let workflow_id = candidate.launch.workflow_id.clone();
                self.preparing
                    .lock()
                    .unwrap_or_else(|error| error.into_inner())
                    .insert(workflow_id.clone());
                let dispatcher = self.clone();
                let runtime = Weak::clone(runtime);
                let preparing = PreparingWorkflow {
                    dispatcher: self.clone(),
                    workflow_id,
                };
                tokio::spawn(async move {
                    let _permit = permit;
                    let _ownership = dispatch_guard;
                    let selected = dispatcher
                        .claim(&engine, &choices, &runtime, candidate)
                        .await;
                    match selected {
                        Ok(Some((launch, choice))) => {
                            drop(preparing);
                            dispatcher.attempt(engine, launch, choice).await
                        }
                        Ok(None) => {}
                        Err(error) => {
                            tracing::warn!("workflow scheduler: {error}");
                            tokio::time::sleep(Duration::from_secs(1)).await;
                        }
                    }
                });
                Tick::Launched
            }
            Ok(None) => Tick::Wait(Duration::from_millis(250)),
            Err(error) => {
                tracing::warn!("workflow scheduler: {error}");
                Tick::Wait(Duration::from_secs(1))
            }
        }
    }

    async fn claim(
        &self,
        engine: &AgentEngine,
        choices: &crate::background_choice::BackgroundChoices,
        runtime: &Weak<RuntimeState>,
        mut candidate: GraphCandidate,
    ) -> std::result::Result<Option<(GraphLaunch, Option<BackgroundChoice>)>, StoreError> {
        let mut choice = match choices
            .resolve_pinned(
                &candidate.launch.provider_profile_id,
                &candidate.launch.model,
            )
            .await
        {
            Ok(choice) => Some(choice),
            Err(error) => {
                tracing::info!(workflow_id = %candidate.launch.workflow_id, %error, "pinned workflow provider unavailable");
                None
            }
        };
        if let Some(choice) = &mut choice {
            if let Some((model, effort)) = engine
                .route_model_effort_with_jev(&candidate.launch.node.instructions, &choice.provider)
                .await
            {
                choice.model = model;
                choice.effort = Some(effort);
            }
            candidate.launch.model = choice.model.clone();
        }
        if runtime.strong_count() == 0 {
            return Ok(None);
        }
        let provider = choice.as_ref().map(|choice| choice.provider.as_ref());
        Ok(self
            .store
            .graph_claim(candidate, provider)
            .await?
            .map(|launch| (launch, choice)))
    }

    async fn expire_and_publish(&self, broadcast: &broadcast::Sender<Value>) {
        if let Err(error) = self.store.graph_expire().await {
            tracing::warn!("workflow deadline enforcement: {error}");
        }
        match self.store.graph_publish().await {
            Ok(frames) => {
                for frame in frames {
                    let _ = broadcast.send(frame);
                }
            }
            Err(error) => tracing::warn!("workflow transcript delivery: {error}"),
        }
    }

    async fn sweep_traces(&self, engine: &AgentEngine, sweeps: &mut TraceSweeps) {
        if !sweeps.recovered {
            sweeps.recovered = true;
            workflow_trace::close_interrupted_attempts(self.store.pool(), engine.trace_store())
                .await;
        }
        if sweeps
            .last_sweep
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(1))
        {
            sweeps.last_sweep = Some(Instant::now());
            workflow_trace::close_settled_runs(self.store.pool(), engine.trace_store()).await;
        }
    }

    /// Runs one claimed attempt to its settlement and closes its span.
    async fn attempt(
        &self,
        engine: Arc<AgentEngine>,
        launch: GraphLaunch,
        choice: Option<BackgroundChoice>,
    ) {
        let pool = self.store.pool();
        let identity = choice.as_ref().map_or_else(
            || ModelIdentity {
                model: launch.model.clone(),
                ..Default::default()
            },
            BackgroundChoice::trace_identity,
        );
        let attempt = workflow_trace::open_attempt(pool, &engine, &launch, identity).await;
        let Some(choice) = choice else {
            self.no_launch(&launch, &attempt, "pinned_provider_unavailable")
                .await;
            return;
        };
        let agent = launch.node.agent_id.clone();
        if self.agent_paused(agent.as_deref()).await {
            self.no_launch(&launch, &attempt, rushdino_agent::safety::AGENT_PAUSED)
                .await;
            return;
        }
        let mut request = match self.prepare(&engine, &launch, &attempt).await {
            Ok(request) => request,
            Err(reason) => {
                self.no_launch(&launch, &attempt, &reason).await;
                return;
            }
        };
        request.model = Some(choice.model);
        if let Some(effort) = choice.effort {
            request.thinking_level = Some(effort);
        }
        let call =
            rushdino_agent::tracing::LlmCall::start(&request, workflow_trace::purpose(&launch));
        let (result, uncertain, timed_out) = match self
            .execute(&engine, &launch, request, &choice.provider, &attempt)
            .await
        {
            Execution::Killed => {
                if let Err(error) = self.store.graph_killed(&launch).await {
                    tracing::error!(workflow_id=%launch.workflow_id,"workflow kill commit failed: {error}");
                }
                workflow_trace::close_attempt(pool, &attempt, AttemptEnd::Killed).await;
                return;
            }
            Execution::Finished {
                result,
                uncertain,
                timed_out,
            } => (result, uncertain, timed_out),
        };
        let failure = result.as_ref().err().cloned();
        self.finish(&launch, agent.as_deref(), result, uncertain)
            .await;
        let end = match failure.as_deref() {
            Some(message) if timed_out => AttemptEnd::TimedOut(message, call),
            Some(message) => AttemptEnd::ProviderFailed(message),
            None => AttemptEnd::Returned,
        };
        workflow_trace::close_attempt(pool, &attempt, end).await;
    }

    async fn no_launch(&self, launch: &GraphLaunch, attempt: &Arc<TraceContext>, reason: &str) {
        if let Err(error) = self.store.graph_no_launch(launch, reason).await {
            tracing::error!("workflow no-launch settlement ({reason}): {error}");
        }
        workflow_trace::close_attempt(self.store.pool(), attempt, AttemptEnd::NoLaunch(reason))
            .await;
    }

    async fn agent_paused(&self, agent: Option<&str>) -> bool {
        let Some(agent) = agent else {
            return false;
        };
        self.safety
            .auto_pause
            .is_paused(ItemKind::Agent, agent)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(agent, %error, "agent pause lookup failed");
                false
            })
    }

    /// Builds the node request under the Run's Epoch; the error is the no-launch reason.
    async fn prepare(
        &self,
        engine: &AgentEngine,
        launch: &GraphLaunch,
        attempt: &rushdino_agent::tracing::TraceContext,
    ) -> std::result::Result<ChatRequest, String> {
        engine
            .workflow_run_epoch(&launch.workflow_id)
            .await
            .and_then(|epoch| {
                attempt.bind_epoch(&epoch.id);
                engine.prepare_workflow_node(
                    &epoch,
                    &launch.node,
                    &launch.objective,
                    &launch.criteria,
                    &launch.inputs,
                )
            })
            .map_err(|error| match error {
                AppError::Validation(reason) => reason,
                error => error.to_string(),
            })
    }

    /// Races the provider call against its node timeout and the kill switch.
    async fn execute(
        &self,
        engine: &AgentEngine,
        launch: &GraphLaunch,
        request: ChatRequest,
        provider: &ProviderService,
        attempt: &Arc<TraceContext>,
    ) -> Execution {
        let execution = tokio::time::timeout(
            Duration::from_secs(launch.node.timeout_seconds),
            rushdino_agent::tracing::purpose::within(
                workflow_trace::purpose(launch),
                engine.execute_prepared_workflow_node(request, provider, Some(attempt)),
            ),
        );
        let (result, uncertain, timed_out) = tokio::select! {
            biased;
            () = self.safety.kill_switch.until_engaged() => return Execution::Killed,
            outcome = execution => match outcome {
                Ok(Ok(value)) => (Ok(value), false, false),
                Ok(Err(error)) => {
                    let definite = matches!(&error, AppError::ProviderFailed(failure) if failure.kind.is_definite());
                    (Err(error.to_string()), !definite, false)
                }
                Err(_) => (
                    Err("provider deadline exceeded; request outcome is unknown".into()),
                    true,
                    true,
                ),
            },
        };
        Execution::Finished {
            result,
            uncertain,
            timed_out,
        }
    }

    /// Commits the result and counts it toward the node Agent's auto-pause.
    async fn finish(
        &self,
        launch: &GraphLaunch,
        agent: Option<&str>,
        result: std::result::Result<(String, Option<(u64, u64)>), String>,
        uncertain: bool,
    ) {
        match self.store.graph_finish(launch, result, uncertain).await {
            Ok(Some(status)) => {
                if let Some(agent) = agent {
                    self.safety
                        .record_agent(agent, &launch.attempt_id, status != "succeeded")
                        .await;
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::error!(workflow_id=%launch.workflow_id,"workflow result commit failed: {error}");
            }
        }
    }
}
