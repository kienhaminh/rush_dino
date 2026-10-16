//! Running an input against an Experiment's Variants as Trials (ADR 0007).
use std::{
    collections::HashMap,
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
        workspace_limits, Trial, TrialDir, TrialHome, TrialInput, TrialStore, VariantView,
    },
    react_loop::run_react_loop,
    spend::{Origin, SpendScope},
    tool_registry::Tool,
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
    tools::{
        agent_turn::AgentTurnCtx,
        cron_tools::{cron_list_tool, cron_manage_tool},
        memory_search::MemorySearchTool,
        memory_write::MemoryWriteTool,
        session_tools::SessionManageTool,
    },
    tracing::{Attribution, ModelIdentity, SpanKind, SpanStart, TraceContext, TrialIds},
    workspace_fork::{self, Limits, Snapshot},
    TRIAL_STOPPED,
};

/// A queued Trial with the Variant it runs and the provider for its model.
pub struct TrialRun {
    pub trial: Trial,
    pub variant: VariantView,
    pub provider: Arc<Provider>,
}

impl crate::engine::AgentEngine {
    pub fn trials(&self) -> &TrialStore {
        &self.trials
    }

    /// Queues `repeats` Trials of `input` for each Variant.
    pub async fn queue_trials(
        &self,
        input: &TrialInput,
        variants: &[VariantView],
        repeats: u32,
    ) -> Result<Vec<Trial>> {
        let mut trials = Vec::new();
        for variant in variants {
            for repeat in 0..repeats {
                trials.push(self.trials.create_trial(input, &variant.id, repeat).await?);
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
                provider: crate::spend::provider_label(&run.provider).to_owned(),
                model: run.variant.spec.model.model.clone(),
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
                    epoch_id: Some(run.variant.epoch_id.clone()),
                    trial: Some(TrialIds {
                        experiment_id: run.trial.experiment_id.clone(),
                        variant_id: run.variant.id.clone(),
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
            None => match self.stop_reason(&run.provider).await {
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
                        Ok(Err(AppError::BudgetExceeded(_) | AppError::Halted(..))) => Err(Stop(
                            self.stop_reason(&run.provider)
                                .await
                                .unwrap_or(crate::spend::BUDGET_EXCEEDED),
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

    /// The kill switch, or the cap an `experiment` call on `provider` would hit.
    pub(crate) async fn stop_reason(&self, provider: &Provider) -> Option<&'static str> {
        if self.safety.kill_switch.engaged() {
            return Some("kill_switch");
        }
        let metering = self.spend.metering(
            crate::spend::provider_label(provider),
            provider.model(),
            provider.subscription_auth(),
        );
        self.spend
            .experiment_block(metering)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "experiment cap check failed");
                None
            })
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
        self.mark_variant_used(&run.variant.id).await?;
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
            let home = TrialHome::seed(self.memory.root(), self.trials.pool(), &dir.home()).await?;
            let outcome = self
                .run_in_copy(input, run, cache, trace, &fork.copy, &home)
                .await;
            home.close().await;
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
        let TrialRun {
            trial,
            variant,
            provider,
        } = run;
        let spec = &variant.spec;
        self.trials
            .start(&trial.id, &copy.display().to_string())
            .await?;

        let conversation_id = &trial.conversation_id;
        self.conversation
            .create_agent_conversation_with_id(conversation_id, &format!("Trial: {}", variant.name))
            .await?;
        self.epochs
            .bind_conversation(conversation_id, &variant.epoch_id, PromptVariant::Operator)
            .await?;
        let epoch = self.epochs.epoch(&variant.epoch_id).await?;
        let user = user_message(&input.input);
        self.conversation
            .save_message(conversation_id, &user)
            .await?;
        let user_id = user.id.clone();

        let mut live = self.tool_registry.all_tools();
        live.extend(self.tool_registry.external_tools());
        let env = TrialEnv {
            copy,
            home_tools: self.home_tools(home, provider),
            shell: ConfinedShell::new(
                copy,
                &home.root,
                self.memory.root(),
                Duration::from_secs(self.config.tool_timeout_secs),
            )?,
            fixtures: &input.fixtures,
            cache,
        };
        let (registry, session) = trial_tools(&live, &spec.tools, &env);
        let session = Arc::new(
            crate::tool_registry::SessionToolContext::new(session.pool_tools().to_vec())
                .with_jev(self.jev.clone())
                .inherit_tool_metrics(&self.session_ctx),
        );
        let config = AgentConfig {
            max_context_tokens: spec.compaction.max_context_tokens,
            compaction: rushdino_common::config::CompactionConfig {
                threshold: spec.compaction.threshold,
                keep_recent: spec.compaction.keep_recent,
            },
            model_override: Some(spec.model.model.clone()),
            thinking_level: self.effective_thinking_level(),
            ..self.config.clone()
        };
        let context = ToolExecutionContext {
            actor_id: "main".to_owned(),
            session_id: None,
            conversation_id: Some(conversation_id.clone()),
            run_id: None,
            delegation_depth: 0,
            workspace_override: Some(copy.to_path_buf()),
            root_run_id: None,
            root_chat: None,
            parent_context: None,
            ws_event_tx: None,
        };
        let (response, messages, _) = crate::spend::scoped(
            SpendScope::new(
                self.spend.clone(),
                Origin::Experiment,
                Some(trial.id.clone()),
            ),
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

    /// The live tools that write the home, rebuilt against the Trial home.
    fn home_tools(
        &self,
        home: &TrialHome,
        provider: &Arc<Provider>,
    ) -> HashMap<String, Arc<dyn Tool>> {
        let turn = AgentTurnCtx {
            agent_manager: self.agent_manager.clone(),
            conversation: home.conversation.clone(),
            provider: provider.clone(),
            registry: std::sync::Weak::new(),
            session_ctx: std::sync::Weak::new(),
            memory: home.memory.clone(),
            skill_manager: self.skill_manager.clone(),
            config: self.config.clone(),
            epochs: self.epochs.clone(),
            spans: crate::tracing::SpanOpener::new(
                self.tracer.clone(),
                ModelIdentity {
                    provider: crate::spend::provider_label(provider).to_owned(),
                    model: provider.model().to_owned(),
                    auth_method: String::new(),
                },
            ),
        };
        let tools: [Arc<dyn Tool>; 5] = [
            Arc::new(MemoryWriteTool::new(home.memory.clone(), None)),
            Arc::new(MemorySearchTool::new(home.memory.clone(), self.jev.clone())),
            Arc::new(cron_list_tool(home.cron.clone())),
            Arc::new(cron_manage_tool(
                home.cron.clone(),
                Arc::new(crate::safety::Safety {
                    kill_switch: self.safety.kill_switch.clone(),
                    auto_pause: Arc::new(crate::safety::AutoPause::new(
                        (*home.pool).clone(),
                        self.safety.auto_pause.threshold(),
                    )),
                }),
                self.spend.clone(),
                turn,
                self.workflow_broker.clone(),
            )),
            Arc::new(SessionManageTool::new(home.conversation.clone())),
        ];
        tools
            .into_iter()
            .map(|tool| (tool.name().to_owned(), tool))
            .collect()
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
