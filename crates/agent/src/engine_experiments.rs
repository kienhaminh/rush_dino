//! Resolving and storing Experiment Variants.
use rushdino_common::{AppError, RefusalKind, Result};
use rushdino_providers::types::ToolDefinition;

use crate::{
    engine_bootstrap::{installed_skills, system_prompt_params},
    epoch::{EpochSnapshot, PromptVariant},
    experiments::{
        compaction_settings, refused, subset, ExperimentStore, ExperimentView, VariantDelta,
        VariantModel, VariantRecord, VariantRequest, VariantSaved, VariantSpec,
        CODE_EXPERIMENT_ARCHIVED, CODE_TOOL_BLOCKED, TRIAL_BLOCKED_TOOLS,
    },
    tracing::breakdown::{PrefixTokens, PromptEstimate},
};

fn prefix_tokens(snapshot: &EpochSnapshot, tools: &[ToolDefinition]) -> PrefixTokens {
    PromptEstimate::of_prefix(&snapshot.layers.as_vec(), tools).prefix()
}

impl crate::engine::AgentEngine {
    pub fn experiments(&self) -> &ExperimentStore {
        &self.experiments
    }

    pub async fn experiment_view(&self, experiment_id: &str) -> Result<ExperimentView> {
        Ok(ExperimentView {
            experiment: self.experiments.experiment(experiment_id).await?,
            variants: self.experiments.variants(experiment_id).await?,
        })
    }

    /// Adds a Variant to the Experiment, or with `replacing`, swaps an unused
    /// one for it. Identical content returns the existing Variant.
    pub async fn save_variant(
        &self,
        experiment_id: &str,
        name: Option<String>,
        model: VariantModel,
        request: VariantRequest,
        replacing: Option<&str>,
    ) -> Result<VariantSaved> {
        let experiment = self.experiments.experiment(experiment_id).await?;
        if experiment.archived_at.is_some() {
            return Err(refused(
                RefusalKind::Conflict,
                CODE_EXPERIMENT_ARCHIVED,
                format!("experiment {experiment_id} is archived"),
            ));
        }
        let replaced = match replacing {
            Some(old) => {
                let existing = self.experiments.variant(experiment_id, old).await?;
                if existing.used_at.is_some() {
                    return Err(crate::experiments::store_in_use(old));
                }
                Some(existing)
            }
            None => None,
        };
        let name = name
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .or_else(|| replaced.as_ref().map(|v| v.name.clone()))
            .ok_or_else(|| AppError::Validation("variant name is required".to_owned()))?;

        let (spec, snapshot, tools) = self.resolve_variant(model, &request).await?;
        let tokens = prefix_tokens(&snapshot, &tools);
        let epoch = self.epochs.capture(snapshot).await?;
        let digest = spec.digest(&epoch.digest);
        let record = VariantRecord {
            spec,
            digest,
            epoch_id: epoch.id,
            tokens,
        };
        let (variant, created) = match replaced {
            Some(old) if old.id == crate::experiments::variant_id(&record.digest) => (old, false),
            _ => {
                self.experiments
                    .save_variant(experiment_id, &name, &record, replacing)
                    .await?
            }
        };

        let live = self.current_epoch_snapshot(PromptVariant::Operator).await;
        let default_tokens = prefix_tokens(&live, &self.session_ctx.active_definitions());
        let deltas = self
            .experiments
            .variants(experiment_id)
            .await?
            .into_iter()
            .filter(|other| other.id != variant.id && other.archived_at.is_none())
            .map(|other| VariantDelta {
                tokens: variant.tokens.minus(&other.tokens),
                variant_id: other.id,
                name: other.name,
            })
            .collect();
        Ok(VariantSaved {
            delta_from_default: variant.tokens.minus(&default_tokens),
            variant,
            created,
            deltas,
        })
    }

    /// Freezes a Variant once a Trial runs with it.
    pub async fn mark_variant_used(&self, variant_id: &str) -> Result<()> {
        self.experiments.mark_used(variant_id).await
    }

    async fn resolve_variant(
        &self,
        model: VariantModel,
        request: &VariantRequest,
    ) -> Result<(VariantSpec, EpochSnapshot, Vec<ToolDefinition>)> {
        let blocked: Vec<String> = request
            .tools
            .iter()
            .flatten()
            .map(|name| name.trim().to_owned())
            .filter(|name| TRIAL_BLOCKED_TOOLS.contains(&name.as_str()))
            .collect();
        if !blocked.is_empty() {
            return Err(refused(
                RefusalKind::Invalid,
                CODE_TOOL_BLOCKED,
                format!("blocked in Trials by ADR 0007: {}", blocked.join(", ")),
            ));
        }

        let mut installed_tools: Vec<ToolDefinition> = self
            .tool_registry
            .definitions()
            .into_iter()
            .filter(|tool| !TRIAL_BLOCKED_TOOLS.contains(&tool.name.as_str()))
            .collect();
        installed_tools.sort_by(|a, b| a.name.cmp(&b.name));
        let tool_names: Vec<String> = installed_tools.iter().map(|t| t.name.clone()).collect();
        let tools = subset("tools", request.tools.as_deref(), &tool_names)?;

        let installed_skill_entries = installed_skills(self.skill_manager.as_ref()).await;
        let skill_names: Vec<String> = installed_skill_entries
            .iter()
            .map(|s| s.name.clone())
            .collect();
        let skills = subset("skills", request.skills.as_deref(), &skill_names)?;

        let live_agents = self.agent_manager.list();
        let agent_names: Vec<String> = live_agents.iter().map(|a| a.name.clone()).collect();
        let agents = subset("agents", request.agents.as_deref(), &agent_names)?;

        let spec = VariantSpec {
            model,
            prompt: request.prompt.clone(),
            compaction: compaction_settings(&request.compaction, &self.config)?,
            skills,
            tools,
            agents,
        };

        let tool_defs: Vec<ToolDefinition> = installed_tools
            .into_iter()
            .filter(|tool| spec.tools.contains(&tool.name))
            .collect();
        let agent_templates: Vec<_> = live_agents
            .into_iter()
            .filter(|agent| spec.agents.contains(&agent.name))
            .collect();
        let mut params = system_prompt_params(
            &self.config,
            self.memory.as_ref(),
            installed_skill_entries
                .into_iter()
                .filter(|skill| spec.skills.contains(&skill.name))
                .collect(),
            tool_defs.clone(),
            &agent_templates,
        );
        if let Some(prompt) = &spec.prompt.agent_prompt {
            params.agent_prompt = prompt.clone();
        }
        if let Some(preferences) = &spec.prompt.user_preferences {
            params.user_preference_summary = Some(preferences.clone());
        }
        let snapshot = EpochSnapshot::build(params, agent_templates);
        Ok((spec, snapshot, tool_defs))
    }
}
