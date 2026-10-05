//! The Plan dispatcher loop: claims ready nodes and runs each attempt to a
//! committed result, a no-launch settlement, or a kill-switch abort.
use std::{
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

use rushdino_agent::{safety::ItemKind, tracing::TraceContext, AgentEngine};
use rushdino_common::{AppError, Result};
use rushdino_providers::{types::ChatRequest, ProviderService};
use serde_json::Value;
use tokio::sync::{broadcast, Semaphore};

use super::{
    activation::DispatchOwnership,
    plan_service::store_error,
    plan_store::{graph::GraphLaunch, PlanStore},
    plan_trace::{self, AttemptEnd},
    OrchestrationService,
};
use crate::runtime_state::RuntimeState;

const MAX_CONCURRENT_ATTEMPTS: usize = 4;

struct GraphDispatcher {
    store: PlanStore,
    safety: Arc<rushdino_agent::safety::Safety>,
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
        let Some(runtime) = runtime.upgrade() else {
            return Tick::Stop;
        };
        let Ok(engine) = runtime.engine() else {
            return Tick::Wait(Duration::from_millis(500));
        };
        let choices = runtime.background_choices();
        drop(runtime);
        self.sweep_traces(&engine, sweeps).await;
        if self.safety.kill_switch.engaged() {
            return Tick::Wait(Duration::from_millis(250));
        }
        let Ok(permit) = semaphore.clone().try_acquire_owned() else {
            return Tick::Wait(Duration::from_millis(100));
        };
        match self
            .store
            .graph_claim(engine.plan_provider(), engine.plan_subscription())
            .await
        {
            Ok(Some(launch)) => {
                let dispatcher = self.clone();
                tokio::spawn(async move {
                    let _permit = permit;
                    let _ownership = dispatch_guard;
                    dispatcher.attempt(engine, launch, choices).await;
                });
                Tick::Launched
            }
            Ok(None) => Tick::Wait(Duration::from_millis(250)),
            Err(error) => {
                tracing::warn!("plan scheduler: {error}");
                Tick::Wait(Duration::from_secs(1))
            }
        }
    }

    async fn expire_and_publish(&self, broadcast: &broadcast::Sender<Value>) {
        if let Err(error) = self.store.graph_expire().await {
            tracing::warn!("plan deadline enforcement: {error}");
        }
        match self.store.graph_publish().await {
            Ok(frames) => {
                for frame in frames {
                    let _ = broadcast.send(frame);
                }
            }
            Err(error) => tracing::warn!("plan transcript delivery: {error}"),
        }
    }

    async fn sweep_traces(&self, engine: &AgentEngine, sweeps: &mut TraceSweeps) {
        if !sweeps.recovered {
            sweeps.recovered = true;
            plan_trace::close_interrupted_attempts(self.store.pool(), engine.trace_store()).await;
        }
        if sweeps
            .last_sweep
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(1))
        {
            sweeps.last_sweep = Some(Instant::now());
            plan_trace::close_settled_runs(self.store.pool(), engine.trace_store()).await;
        }
    }

    /// Runs one claimed attempt to its settlement and closes its span.
    async fn attempt(
        &self,
        engine: Arc<AgentEngine>,
        launch: GraphLaunch,
        choices: crate::background_choice::BackgroundChoices,
    ) {
        let pool = self.store.pool();
        let attempt = plan_trace::open_attempt(pool, &engine, &launch).await;
        let provider = match choices
            .resolve_pinned(&launch.provider_profile_id, &launch.model)
            .await
            .and_then(|resolved| ProviderService::from_config(&resolved.provider_config))
        {
            Ok(provider) => provider,
            Err(error) => {
                tracing::info!(plan_id = %launch.plan_id, %error, "pinned plan provider unavailable");
                self.no_launch(&launch, &attempt, "pinned_provider_unavailable")
                    .await;
                return;
            }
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
        if let Some((model, effort)) = engine
            .route_model_effort_with_jev(&launch.node.instructions, &provider)
            .await
        {
            request.model = Some(model);
            request.thinking_level = Some(effort);
        }
        let call = rushdino_agent::tracing::LlmCall::start(&request, plan_trace::purpose(&launch));
        let (result, uncertain, timed_out) = match self
            .execute(&engine, &launch, request, &provider, &attempt)
            .await
        {
            Execution::Killed => {
                if let Err(error) = self.store.graph_killed(&launch).await {
                    tracing::error!(plan_id=%launch.plan_id,"plan kill commit failed: {error}");
                }
                plan_trace::close_attempt(pool, &attempt, AttemptEnd::Killed).await;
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
        plan_trace::close_attempt(pool, &attempt, end).await;
    }

    async fn no_launch(&self, launch: &GraphLaunch, attempt: &Arc<TraceContext>, reason: &str) {
        if let Err(error) = self.store.graph_no_launch(launch, reason).await {
            tracing::error!("plan no-launch settlement ({reason}): {error}");
        }
        plan_trace::close_attempt(self.store.pool(), attempt, AttemptEnd::NoLaunch(reason)).await;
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
            .plan_run_epoch(&launch.plan_id)
            .await
            .and_then(|epoch| {
                attempt.bind_epoch(&epoch.id);
                engine.prepare_plan_node(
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
                plan_trace::purpose(launch),
                engine.execute_prepared_plan_node(request, provider, Some(attempt)),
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
                tracing::error!(plan_id=%launch.plan_id,"plan result commit failed: {error}");
            }
        }
    }
}
