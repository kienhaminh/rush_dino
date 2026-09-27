//! Trial results, the operator's verdicts and blind model comparisons (ADR 0007).
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
};

use chrono::Utc;
use serde::Serialize;
use serde_json::json;
use uuid::Uuid;

use rushdino_common::{
    models::{Message, Role},
    AppError, RefusalKind, Result,
};
use rushdino_providers::{
    types::{ChatRequest, ThinkingLevel},
    Provider,
};

use crate::{
    engine::AgentEngine,
    experiments::{
        judge::{blind_request, parse_ruling, Candidate, JudgeChoice, Ruling, JUDGE_SYSTEM},
        results::{
            duration_ms, spread, DiffSummary, ExperimentResults, InputResults, InputVariantResults,
            TrialResult, VariantResults,
        },
        Judgement, Trial, TrialDir, Verdict, VerdictRequest,
    },
    spend::{Origin, SpendScope},
    tracing::{
        cohort,
        rollup::{self, RollupFilter, RollupRow},
        ModelIdentity, Purpose, SpanKind, SpanStart, TraceContext,
    },
    workspace_fork::{self, ApplyReport},
};

const JUDGE_MAX_TOKENS: u32 = 1024;

/// What picking a winner offers; neither happens until the operator asks.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WinnerOffer {
    pub trial_id: String,
    /// What applying the winner's diff would do now; `None` without a
    /// Project folder or diff artifact.
    pub apply_preview: Option<ApplyReport>,
    pub promote_variant_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VerdictSaved {
    pub verdict: Verdict,
    pub offer: Option<WinnerOffer>,
}

impl AgentEngine {
    /// `folders` maps Project ids to their folders, for the apply previews.
    pub async fn experiment_results(
        &self,
        experiment_id: &str,
        folders: &BTreeMap<String, PathBuf>,
    ) -> Result<ExperimentResults> {
        self.experiments.experiment(experiment_id).await?;
        let variants = self.experiments.variants(experiment_id).await?;
        let mut rows_by_variant: BTreeMap<String, (usize, Vec<RollupRow>)> = BTreeMap::new();
        let mut inputs = Vec::new();
        for input in self.trials.inputs(experiment_id).await? {
            let folder = input.project_id.as_ref().and_then(|id| folders.get(id));
            let mut by_variant: BTreeMap<String, Vec<TrialResult>> = BTreeMap::new();
            for trial in self.trials.trials(&input.id).await? {
                let rows = self.trial_rows(&trial).await?;
                let result = TrialResult {
                    figures: cohort::figures(&rows),
                    duration_ms: duration_ms(&trial),
                    diff: self.diff_summary(&trial.id, folder.cloned()).await?,
                    trial,
                };
                let (count, all) = rows_by_variant
                    .entry(result.trial.variant_id.clone())
                    .or_default();
                *count += 1;
                all.extend(rows);
                by_variant
                    .entry(result.trial.variant_id.clone())
                    .or_default()
                    .push(result);
            }
            let variants = variants
                .iter()
                .filter_map(|variant| {
                    let trials = by_variant.remove(&variant.id)?;
                    let mut status_counts = BTreeMap::new();
                    for trial in &trials {
                        *status_counts.entry(trial.trial.status.clone()).or_default() += 1;
                    }
                    Some(InputVariantResults {
                        variant_id: variant.id.clone(),
                        name: variant.name.clone(),
                        status_counts,
                        spread: spread(&trials),
                        trials,
                    })
                })
                .collect();
            inputs.push(InputResults {
                verdict: self.trials.verdict(&input.id).await?,
                judgements: self.trials.judgements(&input.id).await?,
                input,
                variants,
            });
        }
        let variants = variants
            .into_iter()
            .filter_map(|variant| {
                let (trials, rows) = rows_by_variant.remove(&variant.id)?;
                Some(VariantResults {
                    figures: cohort::figures(&rows),
                    variant_id: variant.id,
                    name: variant.name,
                    model: variant.spec.model,
                    trials,
                })
            })
            .collect();
        Ok(ExperimentResults {
            experiment_id: experiment_id.to_owned(),
            variants,
            inputs,
        })
    }

    pub(crate) async fn trial_rows(&self, trial: &Trial) -> Result<Vec<RollupRow>> {
        rollup::rows(
            self.trials.pool(),
            &RollupFilter {
                conversation_id: Some(trial.conversation_id.clone()),
                ..Default::default()
            },
        )
        .await
    }

    pub(crate) async fn diff_summary(
        &self,
        trial_id: &str,
        folder: Option<PathBuf>,
    ) -> Result<Option<DiffSummary>> {
        let dir = TrialDir::new(&self.trials_dir, trial_id);
        if !dir.has_diff() {
            return Ok(None);
        }
        let diff = dir.diff()?;
        let preview = self.apply_preview(&diff, folder).await?;
        Ok(Some(DiffSummary::of(&diff, preview)))
    }

    async fn apply_preview(
        &self,
        diff: &workspace_fork::Diff,
        folder: Option<PathBuf>,
    ) -> Result<Option<ApplyReport>> {
        let Some(folder) = folder.filter(|path| path.is_dir()) else {
            return Ok(None);
        };
        let diff = diff.clone();
        Ok(Some(
            workspace_fork::blocking(move || workspace_fork::preview(&folder, &diff)).await?,
        ))
    }

    /// Stores the operator's verdict on one input; `folder` is the input's
    /// Project folder, for the winner's apply preview.
    pub async fn save_verdict(
        &self,
        experiment_id: &str,
        input_id: &str,
        mut request: VerdictRequest,
        folder: Option<PathBuf>,
    ) -> Result<VerdictSaved> {
        self.trials.input(experiment_id, input_id).await?;
        let trials = self.trials.trials(input_id).await?;
        let find = |id: &str| {
            trials.iter().find(|t| t.id == id).ok_or_else(|| {
                AppError::Validation(format!("trial {id} is not a Trial of input {input_id}"))
            })
        };
        request.rejected_trial_ids.sort();
        request.rejected_trial_ids.dedup();
        for id in &request.rejected_trial_ids {
            find(id)?;
        }
        let winner = match &request.winner_trial_id {
            Some(id) => {
                let trial = find(id)?;
                if trial.status != "completed" {
                    return Err(AppError::Validation(format!(
                        "trial {id} did not complete and cannot win"
                    )));
                }
                if request.tie {
                    return Err(AppError::Validation(
                        "a verdict is either a winner or a tie".to_owned(),
                    ));
                }
                if request.rejected_trial_ids.contains(id) {
                    return Err(AppError::Validation(format!(
                        "trial {id} cannot both win and be rejected"
                    )));
                }
                Some(trial.clone())
            }
            None => None,
        };
        if winner.is_none() && !request.tie && request.rejected_trial_ids.is_empty() {
            return Err(AppError::Validation(
                "a verdict needs a winner, a tie or a rejected output".to_owned(),
            ));
        }
        let verdict = self
            .trials
            .save_verdict(experiment_id, input_id, &request)
            .await?;
        let offer = match winner {
            Some(trial) => {
                let dir = TrialDir::new(&self.trials_dir, &trial.id);
                let apply_preview = match dir.has_diff() {
                    true => self.apply_preview(&dir.diff()?, folder).await?,
                    false => None,
                };
                Some(WinnerOffer {
                    trial_id: trial.id,
                    apply_preview,
                    promote_variant_id: trial.variant_id,
                })
            }
            None => None,
        };
        Ok(VerdictSaved { verdict, offer })
    }

    /// Asks `provider` (the judge) to compare the input's completed outputs
    /// blind, and stores its advisory judgement.
    pub async fn judge_input(
        &self,
        experiment_id: &str,
        input_id: &str,
        judge: JudgeChoice,
        provider: Arc<Provider>,
    ) -> Result<Judgement> {
        let input = self.trials.input(experiment_id, input_id).await?;
        let trials = self.trials.trials(input_id).await?;
        let candidates: Vec<Candidate<'_>> = trials
            .iter()
            .filter(|t| t.status == "completed")
            .filter_map(|t| {
                Some(Candidate {
                    trial_id: &t.id,
                    output: t.output.as_deref()?,
                })
            })
            .collect();
        if candidates.len() < 2 {
            return Err(AppError::Validation(
                "a blind comparison needs at least two completed outputs".to_owned(),
            ));
        }
        let compared: BTreeSet<&str> = trials.iter().map(|t| t.variant_id.as_str()).collect();
        let hidden: Vec<String> = self
            .experiments
            .variants(experiment_id)
            .await?
            .into_iter()
            .filter(|v| compared.contains(v.id.as_str()))
            .flat_map(|v| [v.spec.model.model, v.name])
            .filter(|s| s.chars().count() >= 3)
            .collect();
        if let Some(reason) = self.stop_reason(&provider).await {
            return Err(AppError::Refused {
                kind: RefusalKind::Conflict,
                code: reason,
                message: format!("blind comparison not run: {reason}"),
            });
        }

        let count = candidates.len();
        let (order, request_text) = blind_request(&input.input, candidates, &hidden);
        let id = format!("jdg_{}", Uuid::new_v4().simple());
        let trace = TraceContext::root(
            self.tracer.clone(),
            Uuid::new_v4().to_string(),
            ModelIdentity {
                provider: crate::spend::provider_label(&provider).to_owned(),
                model: judge.model.clone(),
                auth_method: if provider.subscription_auth() {
                    "oauth"
                } else {
                    "apikey"
                }
                .to_owned(),
            },
            SpanStart {
                attributes: Some(json!({
                    "purpose": Purpose::TrialJudge.as_str(),
                    "experiment_id": experiment_id,
                    "input_id": input_id,
                    "judgement_id": id,
                })),
                ..SpanStart::new(SpanKind::Request, Purpose::TrialJudge.as_str())
            },
        );
        let request = ChatRequest {
            messages: vec![
                Message::new(
                    Uuid::new_v4().to_string(),
                    Role::System,
                    JUDGE_SYSTEM.to_owned(),
                ),
                Message::new(Uuid::new_v4().to_string(), Role::User, request_text.clone()),
            ],
            tools: None,
            temperature: Some(0.0),
            max_tokens: Some(JUDGE_MAX_TOKENS),
            model: None,
            thinking_level: Some(ThinkingLevel::Off),
            prompt_cache_key: None,
            system_layers: None,
        };
        let reply = crate::tracing::scope::within(
            Some(&trace),
            crate::spend::scoped(
                SpendScope::new(self.spend.clone(), Origin::Experiment, Some(id.clone())),
                crate::tracing::traced::chat(&provider, request, Purpose::TrialJudge, None),
            ),
        )
        .await;
        let mut judgement = Judgement {
            id,
            experiment_id: experiment_id.to_owned(),
            input_id: input_id.to_owned(),
            profile_id: judge.profile_id,
            model: judge.model,
            flag: judge.flag.map(str::to_owned),
            order,
            request: request_text,
            response: None,
            preferred_trial_id: None,
            tie: false,
            reason: None,
            status: "failed".to_owned(),
            error: None,
            trace_id: trace.trace_id.clone(),
            created_at: Utc::now().to_rfc3339(),
        };
        match reply {
            Ok(response) => {
                match parse_ruling(&response.content, count) {
                    Some((ruling, reason)) => {
                        match ruling {
                            Ruling::Tie => judgement.tie = true,
                            Ruling::Preferred(index) => {
                                judgement.preferred_trial_id = Some(judgement.order[index].clone())
                            }
                        }
                        judgement.reason = Some(reason);
                        judgement.status = "completed".to_owned();
                    }
                    None => judgement.error = Some("unparseable judge reply".to_owned()),
                }
                judgement.response = Some(response.content);
            }
            Err(error) => judgement.error = Some(error.to_string()),
        }
        match &judgement.error {
            None => trace.finish_ok(judgement.reason.as_deref()),
            Some(error) => trace.finish_error(Some(error)),
        }
        self.trials.record_judgement(&judgement).await?;
        Ok(judgement)
    }
}
