//! Running an input with each of an Experiment's models as Trials (ADR 0007).
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::StreamExt;
use rushdino_common::{config::ExperimentsConfig, AppError, Result};
use rushdino_providers::Provider;

use crate::{
    engine::AgentConfig,
    engine_bootstrap::user_message,
    epoch::PromptVariant,
    experiments::{
        trial_tools::{trial_tools, ConfinedShell, TrialEnv, WebCache},
        workspace_limits, ExperimentModel, Trial, TrialDir, TrialHome, TrialInput, TrialStore,
    },
    react_loop::run_react_loop,
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
    tracing::{Attribution, ModelIdentity, SpanKind, SpanStart, TraceContext, TrialIds},
    workspace_fork::{self, Limits, Snapshot},
    TRIAL_STOPPED,
};

/// A queued Trial with the provider for its model.
pub struct TrialRun {
    pub trial: Trial,
    pub provider: Arc<Provider>,
}

impl crate::engine::AgentEngine {
    pub fn trials(&self) -> &TrialStore {
        &self.trials
    }

    /// Queues `repeats` Trials of `input` for each model, all bound to the current Epoch.
    pub async fn queue_trials(
        &self,
        input: &TrialInput,
        models: &[ExperimentModel],
        repeats: u32,
    ) -> Result<Vec<Trial>> {
        let snapshot = self.current_epoch_snapshot(PromptVariant::Operator).await?;
        let epoch = self.epochs.capture(snapshot).await?;
        let mut trials = Vec::new();
        for model in models {
            for repeat in 0..repeats {
                trials.push(
                    self.trials
                        .create_trial(input, model, &epoch.id, repeat)
                        .await?,
                );
            }
        }
        Ok(trials)
    }

    /// Runs the queued Trials, up to `max_parallel` at once. Once a cap or the
    /// kill switch stops one, the rest stop before they start; `stop` ends
    /// running ones too.
    pub async fn run_trials(
        &self,
        input: TrialInput,
        workspace: Option<PathBuf>,
        runs: Vec<TrialRun>,
        settings: ExperimentsConfig,
        stop: tokio::sync::watch::Receiver<Option<&'static str>>,
    ) {
        let cache = Arc::new(WebCache::new(self.trials.clone(), input.id.clone()));
        let halts = Halts {
            reason: Mutex::new(None),
            signal: stop,
        };
        let limits = workspace_limits(&settings);
        futures::stream::iter(runs)
            .map(|run| self.run_trial(&input, workspace.as_deref(), limits, run, &cache, &halts))
            .buffer_unordered(settings.max_parallel.max(1))
            .for_each(|_| async {})
            .await;
    }

    async fn run_trial(
        &self,
        input: &TrialInput,
        workspace: Option<&Path>,
        limits: Limits,
        run: TrialRun,
        cache: &Arc<WebCache>,
        halts: &Halts,
    ) {
        let trace = TraceContext::root(
            self.tracer.clone(),
            run.trial.trace_id.clone(),
            ModelIdentity {
                provider: run.provider.label().to_owned(),
                model: run.trial.model.model.clone(),
                auth_method: if run.provider.subscription_auth() {
                    "oauth"
                } else {
                    "apikey"
                }
                .to_owned(),
            },
            SpanStart {
                input_excerpt: Some(&input.input),
                attribution: Attribution {
                    conversation_id: Some(run.trial.conversation_id.clone()),
                    epoch_id: Some(run.trial.epoch_id.clone()),
                    trial: Some(TrialIds {
                        experiment_id: run.trial.experiment_id.clone(),
                        trial_id: run.trial.id.clone(),
                    }),
                    ..Default::default()
                },
                ..SpanStart::new(SpanKind::Request, "trial")
            },
        );
        let prior = *halts.reason.lock().unwrap_or_else(|e| e.into_inner());
        let mut stop = halts.signal.clone();
        let halted = *stop.borrow();
        let outcome = match prior {
            Some(reason) => Err(Stop(reason)),
            None if halted.is_some() => Err(Stop(halted.unwrap_or(TRIAL_STOPPED))),
            None => match self.stop_reason() {
                Some(reason) => Err(Stop(reason)),
                None => {
                    let result = tokio::select! {
                        result = self.execute_trial(input, workspace, limits, &run, cache, &trace) => Ok(result),
                        Ok(reason) = stop.wait_for(Option::is_some) => Err(reason.unwrap_or(TRIAL_STOPPED)),
                    };
                    match result {
                        Err(reason) => {
                            TrialDir::new(&self.trials_dir, &run.trial.id).remove_scratch();
                            Err(Stop(reason))
                        }
                        Ok(Ok(output)) => Ok(output),
                        Ok(Err(AppError::Halted(..))) => Err(Stop(
                            self.stop_reason().unwrap_or(crate::safety::KILL_SWITCH),
                        )),
                        Ok(Err(error)) => Err(Fail(error.to_string())),
                    }
                }
            },
        };
        let (status, output, error) = match outcome {
            Ok(output) => {
                trace.finish_ok(Some(&output));
                ("completed", Some(output), None)
            }
            Err(Stop(reason)) => {
                halts
                    .reason
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_or_insert(reason);
                trace.record_control("trial_stopped", reason, serde_json::json!({}));
                trace.finish_error(Some(reason));
                ("stopped", None, Some(reason.to_owned()))
            }
            Err(Fail(error)) => {
                trace.finish_error(Some(&error));
                ("failed", None, Some(error))
            }
        };
        if let Err(error) = self
            .trials
            .finish(&run.trial.id, status, output.as_deref(), error.as_deref())
            .await
        {
            tracing::warn!(trial_id = %run.trial.id, %error, "trial finish failed");
        }
    }

    /// The kill switch, when engaged.
    pub(crate) fn stop_reason(&self) -> Option<&'static str> {
        self.safety
            .kill_switch
            .engaged()
            .then_some(crate::safety::KILL_SWITCH)
    }

    /// Forks the workspace and a Trial home, runs the Trial in them, then
    /// stores the diff artifact and removes both.
    async fn execute_trial(
        &self,
        input: &TrialInput,
        workspace: Option<&Path>,
        limits: Limits,
        run: &TrialRun,
        cache: &Arc<WebCache>,
        trace: &Arc<TraceContext>,
    ) -> Result<String> {
        let dir = TrialDir::new(&self.trials_dir, &run.trial.id);
        let (copy, source) = (dir.copy(), workspace.map(Path::to_path_buf));
        let forked = workspace_fork::blocking(move || {
            workspace_fork::fork(source.as_deref(), &copy, limits)
        })
        .await;
        let (fork, base) = match forked {
            Ok(forked) => forked,
            Err(error) => {
                dir.remove_all();
                return Err(error);
            }
        };
        let outcome = async {
            dir.save_fork(&fork)?;
            let home = TrialHome::seed(
                self.memory.root(),
                self.trials.pool(),
                &dir.home(),
                &input.cli,
            )
            .await?;
            let outcome = self
                .run_in_copy(input, run, cache, trace, &fork.copy, &home)
                .await;
            home.close().await;
            let recorded = match home.cli.record() {
                Ok(record) => self.trials.record_cli(&run.trial.id, &record).await,
                Err(error) => Err(error),
            };
            if let Err(error) = recorded {
                tracing::warn!(trial_id = %run.trial.id, %error, "trial CLI calls not recorded");
            }
            outcome
        }
        .await;
        let captured = self.capture(&dir, workspace, base).await;
        dir.remove_scratch();
        let output = outcome?;
        captured?;
        Ok(output)
    }

    async fn capture(&self, dir: &TrialDir, source: Option<&Path>, base: Snapshot) -> Result<()> {
        let (copy, blobs) = (dir.copy(), dir.blobs());
        let source = source.map(Path::to_path_buf);
        let diff = workspace_fork::blocking(move || {
            workspace_fork::capture(&copy, source.as_deref(), &base, &blobs)
        })
        .await?;
        dir.save_diff(&diff)
    }

    async fn run_in_copy(
        &self,
        input: &TrialInput,
        run: &TrialRun,
        cache: &Arc<WebCache>,
        trace: &Arc<TraceContext>,
        copy: &Path,
        home: &TrialHome,
    ) -> Result<String> {
        let TrialRun { trial, provider } = run;
        self.trials
            .start(&trial.id, &copy.display().to_string())
            .await?;

        let conversation_id = &trial.conversation_id;
        self.conversation
            .create_agent_conversation_with_id(
                conversation_id,
                &format!("Trial: {}", trial.model.model),
            )
            .await?;
        self.epochs
            .bind_conversation(conversation_id, &trial.epoch_id, PromptVariant::Operator)
            .await?;
        let epoch = self.epochs.epoch(&trial.epoch_id).await?;
        let user = user_message(&input.input);
        self.conversation
            .save_message(conversation_id, &user)
            .await?;
        let user_id = user.id.clone();

        let mut live = self.tool_registry.all_tools();
        live.extend(self.tool_registry.external_tools());
        let env = TrialEnv {
            copy,
            shell: ConfinedShell::new(
                copy,
                &home.root,
                self.memory.root(),
                &home.cli,
                Duration::from_secs(self.config.tool_timeout_secs),
            )?,
            fixtures: &input.fixtures,
            cache,
            cli: home.cli.clone(),
        };
        let tools: Vec<String> = self
            .main_tooling()
            .active_definitions()
            .into_iter()
            .map(|tool| tool.name)
            .collect();
        let (registry, session) = trial_tools(&live, &tools, &env);
        let session = Arc::new(
            crate::tool_registry::SessionToolContext::new(session.pool_tools().to_vec())
                .inherit_tool_metrics(&self.session_ctx),
        );
        let config = AgentConfig {
            model_override: Some(trial.model.model.clone()),
            thinking_level: self.effective_thinking_level(),
            ..self.config.clone()
        };
        let context = ToolExecutionContext {
            actor_id: "main".to_owned(),
            session_id: None,
            conversation_id: Some(conversation_id.clone()),
            run_id: None,
            delegation_depth: 0,
            turn: crate::caller::Turn::Agent,
            permission_policy: crate::caller::PermissionPolicy::default(),
            permission_task: None,
            workspace_override: Some(copy.to_path_buf()),
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ws_event_tx: None,
        };
        let (response, messages, _) = crate::safety::guarded::killable(
            self.safety.kill_switch.clone(),
            with_tool_execution_context(
                context,
                Box::pin(run_react_loop(
                    provider.clone(),
                    registry,
                    session,
                    vec![epoch.system_message(), user],
                    &config,
                    None,
                    None,
                    Some(trace),
                )),
            ),
        )
        .await?;
        let start = messages
            .iter()
            .position(|m| m.id == user_id)
            .map_or(messages.len(), |i| i + 1);
        for message in &messages[start..] {
            self.conversation
                .save_message(conversation_id, message)
                .await?;
        }
        Ok(response.content)
    }
}

/// Why a batch's remaining Trials stop, and the operator's stop signal.
struct Halts {
    reason: Mutex<Option<&'static str>>,
    signal: tokio::sync::watch::Receiver<Option<&'static str>>,
}

enum Halt {
    Stop(&'static str),
    Fail(String),
}
use Halt::{Fail, Stop};
