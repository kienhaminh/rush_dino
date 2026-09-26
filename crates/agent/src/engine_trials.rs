//! Running an input against an Experiment's Variants as Trials (ADR 0007).
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use futures::StreamExt;
use rushdino_common::{AppError, Result};
use rushdino_providers::Provider;

use crate::{
    engine::AgentConfig,
    engine_bootstrap::user_message,
    epoch::PromptVariant,
    experiments::{
        fork_workspace,
        trial_tools::{trial_tools, WebCache},
        Trial, TrialInput, TrialStore, VariantView,
    },
    react_loop::run_react_loop,
    spend::{Origin, SpendScope},
    tools::bash::{with_tool_execution_context, ToolExecutionContext},
    tracing::{Attribution, ModelIdentity, SpanKind, SpanStart, TraceContext, TrialIds},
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
    /// kill switch stops one, the rest stop before they start.
    pub async fn run_trials(
        &self,
        input: TrialInput,
        workspace: Option<PathBuf>,
        runs: Vec<TrialRun>,
        max_parallel: usize,
    ) {
        let cache = Arc::new(WebCache::new(self.trials.clone(), input.id.clone()));
        let stopped: Mutex<Option<&'static str>> = Mutex::new(None);
        futures::stream::iter(runs)
            .map(|run| self.run_trial(&input, workspace.as_deref(), run, &cache, &stopped))
            .buffer_unordered(max_parallel.max(1))
            .for_each(|_| async {})
            .await;
    }

    async fn run_trial(
        &self,
        input: &TrialInput,
        workspace: Option<&Path>,
        run: TrialRun,
        cache: &Arc<WebCache>,
        stopped: &Mutex<Option<&'static str>>,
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
        let prior = *stopped.lock().unwrap_or_else(|e| e.into_inner());
        let outcome = match prior {
            Some(reason) => Err(Stop(reason)),
            None => match self.stop_reason(&run.provider).await {
                Some(reason) => Err(Stop(reason)),
                None => match self
                    .execute_trial(input, workspace, &run, cache, &trace)
                    .await
                {
                    Ok(output) => Ok(output),
                    Err(AppError::BudgetExceeded(_) | AppError::Halted(..)) => Err(Stop(
                        self.stop_reason(&run.provider)
                            .await
                            .unwrap_or(crate::spend::BUDGET_EXCEEDED),
                    )),
                    Err(error) => Err(Fail(error.to_string())),
                },
            },
        };
        let (status, output, error) = match outcome {
            Ok(output) => {
                trace.finish_ok(Some(&output));
                ("completed", Some(output), None)
            }
            Err(Stop(reason)) => {
                stopped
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
    async fn stop_reason(&self, provider: &Provider) -> Option<&'static str> {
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

    async fn execute_trial(
        &self,
        input: &TrialInput,
        workspace: Option<&Path>,
        run: &TrialRun,
        cache: &Arc<WebCache>,
        trace: &Arc<TraceContext>,
    ) -> Result<String> {
        let TrialRun {
            trial,
            variant,
            provider,
        } = run;
        let spec = &variant.spec;
        self.mark_variant_used(&variant.id).await?;
        let copy = self.trials_dir.join(&trial.id).join("workspace");
        fork_workspace(workspace, &copy).await?;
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

        let mut live = self.session_ctx.pool_tools().to_vec();
        live.extend(self.tool_registry.external_tools());
        let (registry, session) = trial_tools(&live, &spec.tools, &copy, &input.fixtures, cache);
        let config = AgentConfig {
            max_context_tokens: spec.compaction.max_context_tokens,
            model_override: Some(spec.model.model.clone()),
            thinking_level: self.effective_thinking_level(),
            ..self.config.clone()
        };
        let context = ToolExecutionContext {
            session_id: None,
            conversation_id: Some(conversation_id.clone()),
            run_id: None,
            delegation_depth: 0,
            workspace_override: Some(copy),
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
                crate::compaction::with_ratios(
                    spec.compaction.threshold,
                    spec.compaction.keep_recent,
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

enum Halt {
    Stop(&'static str),
    Fail(String),
}
use Halt::{Fail, Stop};
