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
use rushdino_common::{orchestration::WorkflowGraphCapability, AppError, Result};
use rushdino_providers::{types::ChatRequest, ProviderService};
use serde_json::Value;
use tokio::sync::{broadcast, Semaphore};

use super::{
    activation::DispatchOwnership,
    workflow_service::store_error,
    workflow_store::{
        graph::{GraphCandidate, GraphLaunch, ReportRequest},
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
    home: std::path::PathBuf,
    commands: Option<Arc<crate::commands::CommandService>>,
    environments: Option<Arc<crate::environments::EnvironmentService>>,
    script_traces: Arc<rushdino_agent::tracing::TraceStore>,
    reports: Arc<super::workflow_reports::ReportSlots>,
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
        result: std::result::Result<String, String>,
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
        self.start_task_dispatch().await?;
        // Graph tasks must not keep the dispatcher lock after the application drops.
        let ownership = Arc::downgrade(ownership);
        let dispatcher = Arc::new(GraphDispatcher {
            store: self.store.clone(),
            safety: self.safety.clone(),
            preparing: Mutex::default(),
            home: self.home.clone(),
            commands: self.commands.get().cloned(),
            environments: self.environments.get().cloned(),
            script_traces: rushdino_agent::tracing::TraceStore::new(
                Arc::new(self.store.pool().clone()),
                Vec::new(),
                0,
                128,
            ),
            reports: Arc::default(),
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
        let Some(state) = runtime.upgrade() else {
            return Tick::Stop;
        };
        let engine = state.engine_opt();
        self.expire_and_publish(broadcast, engine.as_ref()).await;
        let choices = state.background_choices();
        drop(state);
        let traces = engine
            .as_ref()
            .map(|e| e.trace_store())
            .unwrap_or(&self.script_traces);
        self.sweep_traces(traces, sweeps).await;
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
        let ready = if engine.is_some() {
            self.store.graph_ready(&preparing).await
        } else {
            self.store.graph_ready_scripts(&preparing).await
        };
        match ready {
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
                        .claim(engine.as_deref(), &choices, &runtime, candidate)
                        .await;
                    match selected {
                        Ok(Some((launch, choice))) => {
                            drop(preparing);
                            if launch.node.capability == WorkflowGraphCapability::Script {
                                dispatcher.script_attempt(launch, engine.as_deref()).await;
                            } else if let Some(engine) = engine {
                                Box::pin(dispatcher.attempt(engine, launch, choice)).await;
                            }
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
        engine: Option<&AgentEngine>,
        choices: &crate::background_choice::BackgroundChoices,
        runtime: &Weak<RuntimeState>,
        mut candidate: GraphCandidate,
    ) -> std::result::Result<Option<(GraphLaunch, Option<BackgroundChoice>)>, StoreError> {
        if matches!(
            candidate.launch.node.capability,
            WorkflowGraphCapability::Function | WorkflowGraphCapability::Script
        ) {
            return Ok(self
                .store
                .graph_claim(candidate)
                .await?
                .map(|launch| (launch, None)));
        }
        let Some(engine) = engine else {
            return Ok(None);
        };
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
                .route_workflow_node(
                    &candidate.launch.node.instructions,
                    &choice.provider,
                    &choice.model,
                )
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
        Ok(self
            .store
            .graph_claim(candidate)
            .await?
            .map(|launch| (launch, choice)))
    }

    async fn expire_and_publish(
        &self,
        broadcast: &broadcast::Sender<Value>,
        engine: Option<&Arc<AgentEngine>>,
    ) {
        if let Err(error) = self.store.graph_expire().await {
            tracing::warn!("workflow deadline enforcement: {error}");
        }
        let reports = engine.map(|_| self.reports.snapshot(Instant::now()));
        match self.store.graph_publish_with(reports.as_ref()).await {
            Ok((frames, requests)) => {
                for frame in frames {
                    if let Some(key) = frame["message_id"].as_str() {
                        self.reports.delivered(key);
                    }
                    let _ = broadcast.send(frame);
                }
                if let Some(engine) = engine {
                    for request in requests {
                        self.write_report(engine.clone(), request);
                    }
                }
            }
            Err(error) => tracing::warn!("workflow transcript delivery: {error}"),
        }
    }

    /// Has Dino write a short report of a Workflow outcome in the background;
    /// delivery posts the plain template if it fails or takes too long.
    fn write_report(&self, engine: Arc<AgentEngine>, request: ReportRequest) {
        self.reports.start(&request.key, Instant::now());
        if self.safety.kill_switch.engaged() {
            self.reports.finish(&request.key, None);
            return;
        }
        let reports = self.reports.clone();
        tokio::spawn(async move {
            let report = tokio::time::timeout(
                super::workflow_reports::REPORT_LIMIT,
                engine.report_workflow(
                    request.outcome,
                    &request.objective,
                    &request.draft,
                    request.user_text.as_deref(),
                ),
            )
            .await;
            let report = match report {
                Ok(Ok(report)) => Some(report),
                Ok(Err(error)) => {
                    tracing::warn!(key = %request.key, "workflow report: {error}");
                    None
                }
                Err(_) => None,
            };
            reports.finish(&request.key, report);
        });
    }

    async fn sweep_traces(
        &self,
        store: &Arc<rushdino_agent::tracing::TraceStore>,
        sweeps: &mut TraceSweeps,
    ) {
        if !sweeps.recovered {
            sweeps.recovered = true;
            workflow_trace::close_interrupted_attempts(self.store.pool(), store).await;
        }
        if sweeps
            .last_sweep
            .is_none_or(|last| last.elapsed() >= Duration::from_secs(1))
        {
            sweeps.last_sweep = Some(Instant::now());
            workflow_trace::close_settled_runs(self.store.pool(), store).await;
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
        if launch.node.capability == WorkflowGraphCapability::Function {
            self.function_attempt(&launch, &attempt).await;
            return;
        }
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
        if launch.node.capability == WorkflowGraphCapability::AgentSession {
            Box::pin(self.session_attempt(&engine, &launch, &choice, &attempt)).await;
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

    async fn script_attempt(&self, launch: GraphLaunch, engine: Option<&AgentEngine>) {
        let traces = engine
            .map(|e| e.trace_store().clone())
            .unwrap_or_else(|| self.script_traces.clone());
        let attempt = workflow_trace::open_attempt_with_store(
            self.store.pool(),
            traces,
            &launch,
            ModelIdentity::default(),
        )
        .await;
        let run = async {
            let commands = self
                .commands
                .as_ref()
                .ok_or_else(|| AppError::Validation("Script runtime is unavailable.".into()))?;
            let project = self.bound_project(&launch).await?.ok_or_else(|| {
                AppError::Validation("Script requires a Project workspace.".into())
            })?;
            let source = launch
                .node
                .script
                .as_ref()
                .ok_or_else(|| AppError::Validation("Script source is missing.".into()))?;
            let verify = launch.node.id == "__verify";
            let input = if verify {
                serde_json::json!({"criteria":launch.criteria,"inputs":launch.inputs})
            } else {
                launch.inputs.clone()
            };
            let output = commands
                .run_workflow_script(crate::commands::WorkflowScriptRequest {
                    owner: &launch.owner,
                    workflow_id: &launch.workflow_id,
                    attempt_id: &launch.attempt_id,
                    project_id: &project,
                    stage: if verify { "verify" } else { "execute" },
                    source: &source.source,
                    input,
                    timeout: Duration::from_secs(launch.node.timeout_seconds),
                })
                .await?;
            script_outcome(&output)?;
            let candidate = serde_json::to_string(&output["value"])
                .map_err(|e| AppError::Validation(e.to_string()))?;
            if !verify {
                rushdino_common::orchestration::validate_workflow_node_output(
                    &launch.node,
                    &candidate,
                )
                .map_err(|_| {
                    AppError::Validation("Script output does not match the node schema.".into())
                })?;
                let validator = launch
                    .node
                    .validator
                    .as_ref()
                    .ok_or_else(|| AppError::Validation("Node validator is missing.".into()))?;
                let input = serde_json::json!({"criteria":validator.criteria,"inputs":{"outputs":{launch.node.id.clone():candidate}},"value":output["value"],"input":launch.inputs});
                let report = commands
                    .run_workflow_script(crate::commands::WorkflowScriptRequest {
                        owner: &launch.owner,
                        workflow_id: &launch.workflow_id,
                        attempt_id: &launch.attempt_id,
                        project_id: &project,
                        stage: "validate",
                        source: &validator.source,
                        input,
                        timeout: Duration::from_secs(launch.node.timeout_seconds),
                    })
                    .await?;
                script_outcome(&report)?;
                let report = serde_json::to_string(&report["value"])
                    .map_err(|e| AppError::Validation(e.to_string()))?;
                self.store
                    .graph_record_validation(&launch, &candidate, &report)
                    .await
                    .map_err(store_error)?;
            }
            Ok(candidate)
        };
        let execution = self.execute_effectful(&launch, run).await;
        self.settle_effectful(&launch, &attempt, execution).await;
    }

    async fn bound_project(&self, launch: &GraphLaunch) -> Result<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT project_id FROM work_project_context WHERE work_id=?")
                .bind(&launch.workflow_id)
                .fetch_optional(self.store.pool())
                .await?,
        )
    }

    async fn function_attempt(&self, launch: &GraphLaunch, attempt: &Arc<TraceContext>) {
        let project = match self.bound_project(launch).await {
            Ok(project) => project,
            Err(error) => {
                self.no_launch(launch, attempt, &error.to_string()).await;
                return;
            }
        };
        let run = async {
            let function = launch.node.function.as_deref().unwrap_or_default();
            let value = if environment_function(launch) {
                super::workflow_environment_functions::execute(
                    self.environments.as_deref(),
                    self.store.pool(),
                    &super::workflow_environment_functions::Caller {
                        workflow_id: &launch.workflow_id,
                        node_id: &launch.node.id,
                        project: project.as_deref(),
                    },
                    function,
                    &launch.inputs,
                )
                .await?
            } else {
                super::workflow_functions::execute(
                    self.store.pool(),
                    &self.home,
                    project.as_deref(),
                    function,
                    &launch.inputs,
                )
                .await?
            };
            serde_json::to_string(&value).map_err(|e| AppError::Validation(e.to_string()))
        };
        let execution = self.execute_effectful(launch, run).await;
        self.settle_effectful(launch, attempt, execution).await;
    }

    async fn session_attempt(
        &self,
        engine: &AgentEngine,
        launch: &GraphLaunch,
        choice: &BackgroundChoice,
        attempt: &Arc<TraceContext>,
    ) {
        let project = match self.bound_project(launch).await {
            Ok(project) => project,
            Err(error) => {
                self.no_launch(launch, attempt, &error.to_string()).await;
                return;
            }
        };
        let workspace = match super::workflow_environment_functions::session_workspace(
            self.environments.as_deref(),
            self.store.pool(),
            &super::workflow_environment_functions::Caller {
                workflow_id: &launch.workflow_id,
                node_id: &launch.node.id,
                project: project.as_deref(),
            },
            &launch.inputs,
        )
        .await
        {
            Ok(workspace) => workspace,
            Err(error) => {
                self.no_launch(launch, attempt, &error.to_string()).await;
                return;
            }
        };
        let run = async {
            let output = Box::pin(
                engine.execute_workflow_session(rushdino_agent::WorkflowSessionRequest {
                    workflow_id: &launch.workflow_id,
                    attempt_id: &launch.attempt_id,
                    node: &launch.node,
                    inputs: &launch.inputs,
                    objective: &launch.objective,
                    criteria: &launch.criteria,
                    provider: choice.provider.clone(),
                    model: choice.model.clone(),
                    effort: choice
                        .effort
                        .as_ref()
                        .map(|effort| effort.as_str().to_owned()),
                    project_id: project.as_deref(),
                    environment_workspace: workspace.as_deref(),
                    trace: Some(attempt),
                }),
            )
            .await?;
            Ok(output.content)
        };
        let execution = self.execute_effectful(launch, run).await;
        self.settle_effectful(launch, attempt, execution).await;
    }

    async fn execute_effectful<F>(&self, launch: &GraphLaunch, run: F) -> Execution
    where
        F: std::future::Future<Output = Result<String>>,
    {
        let execution = tokio::time::timeout(Duration::from_secs(launch.node.timeout_seconds), run);
        tokio::pin!(execution);
        let effects = effectful(launch);
        let mut changes = tokio::time::interval(Duration::from_millis(250));
        loop {
            tokio::select! {
                biased;
                () = self.safety.kill_switch.until_engaged() => return Execution::Killed,
                outcome = &mut execution => {
                    return match outcome {
                        Ok(Ok(value)) => Execution::Finished { result:Ok(value), uncertain:false, timed_out:false },
                        Ok(Err(error)) => Execution::Finished { result:Err(error.to_string()), uncertain:effects && !matches!(error,AppError::Validation(_)), timed_out:false },
                        Err(_) => Execution::Finished { result:Err("node deadline exceeded; inspect interrupted session before retry".into()), uncertain:effects, timed_out:true },
                    };
                }
                _ = changes.tick() => {
                    let state = sqlx::query_scalar::<_,String>("SELECT state FROM works WHERE work_id=?")
                        .bind(&launch.workflow_id).fetch_optional(self.store.pool()).await;
                    match state {
                        Ok(Some(state)) if matches!(state.as_str(), "cancelling" | "cancelled" | "failed" | "unknown") => {
                            return Execution::Finished {result:Err("workflow stopped; inspect any completed tool effects before retry".into()),uncertain:effects,timed_out:false};
                        }
                        Ok(None) | Err(_) => return Execution::Finished {result:Err("workflow state unavailable".into()),uncertain:effects,timed_out:false},
                        _ => {}
                    }
                }
            }
        }
    }

    async fn settle_effectful(
        &self,
        launch: &GraphLaunch,
        attempt: &Arc<TraceContext>,
        execution: Execution,
    ) {
        match execution {
            Execution::Killed => {
                if effectful(launch) {
                    self.finish(
                        launch,
                        launch.node.agent_id.as_deref(),
                        Err(
                            "kill_switch: interrupted agent session; inspect effects before retry"
                                .into(),
                        ),
                        true,
                    )
                    .await;
                } else if let Err(error) = self.store.graph_killed(launch).await {
                    tracing::error!(workflow_id=%launch.workflow_id, "workflow function kill commit failed: {error}");
                }
                workflow_trace::close_attempt(self.store.pool(), attempt, AttemptEnd::Killed).await;
            }
            Execution::Finished {
                result, uncertain, ..
            } => {
                let failure = result.as_ref().err().cloned();
                self.finish(launch, launch.node.agent_id.as_deref(), result, uncertain)
                    .await;
                let end = failure
                    .as_deref()
                    .map_or(AttemptEnd::Returned, AttemptEnd::ProviderFailed);
                workflow_trace::close_attempt(self.store.pool(), attempt, end).await;
            }
        }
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

    /// Builds the node request under the Run's Epoch with the current pins of its Project;
    /// the error is the no-launch reason.
    async fn prepare(
        &self,
        engine: &AgentEngine,
        launch: &GraphLaunch,
        attempt: &rushdino_agent::tracing::TraceContext,
    ) -> std::result::Result<ChatRequest, String> {
        let project = self
            .bound_project(launch)
            .await
            .map_err(|error| error.to_string())?;
        let mut request = engine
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
            })?;
        engine
            .add_workflow_pins(&mut request, project.as_deref())
            .await;
        Ok(request)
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
        result: std::result::Result<String, String>,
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

/// Why a script failed, from its command error: the child's reason, or the
/// command's own `code: message` when it never ran (such as an unavailable
/// sandbox), so the node error names the cause instead of pointing at an audit.
fn script_failure_cause(error: &Value) -> Option<String> {
    match error {
        Value::String(error) => error
            .strip_prefix("script or a required child did not succeed: ")
            .map(str::to_owned),
        Value::Object(error) => {
            let message = error.get("message").and_then(Value::as_str)?;
            let reason = error
                .get("details")
                .and_then(|details| details.get("reason"))
                .and_then(Value::as_str);
            let code = error
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("failed");
            Some(match reason {
                Some(reason) => format!("{code}: {message} ({reason})"),
                None => format!("{code}: {message}"),
            })
        }
        _ => None,
    }
}

fn script_outcome(outcome: &Value) -> Result<()> {
    match outcome["status"].as_str() {
        Some("succeeded") => Ok(()),
        Some("failed" | "cancelled") => Err(AppError::Validation(
            match script_failure_cause(&outcome["error"]) {
                Some(cause) => format!("Script or a required child failed: {cause}"),
                None => "Script or a required child failed. Inspect the execution audit.".into(),
            },
        )),
        _ => Err(AppError::Conflict(
            "Script effects are uncertain. Reconcile the execution before retrying.".into(),
        )),
    }
}

/// Whether the node runs an `environment.*` function.
fn environment_function(launch: &GraphLaunch) -> bool {
    launch.node.capability == WorkflowGraphCapability::Function
        && launch
            .node
            .function
            .as_deref()
            .is_some_and(super::workflow_environment_functions::is_environment_function)
}

/// Whether an interrupted attempt may have left effects: sessions and scripts run tools, and
/// `environment.*` functions start processes and write worktrees.
fn effectful(launch: &GraphLaunch) -> bool {
    matches!(
        launch.node.capability,
        WorkflowGraphCapability::AgentSession | WorkflowGraphCapability::Script
    ) || environment_function(launch)
}

#[cfg(test)]
#[path = "workflow_dispatch_tests.rs"]
mod tests;
