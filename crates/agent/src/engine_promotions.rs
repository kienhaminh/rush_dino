//! Promoting a winning Variant to the live configuration (ADR 0004, ADR 0007).
use std::{fs, io, path::Path};

use rushdino_common::{AppConfig, AppError, RefusalKind, Result};

use crate::{
    engine_bootstrap::installed_skills,
    epoch::PromptVariant,
    experiments::{
        promotion::{
            apply_to_config, plan, tier_of, Change, FileChange, LiveState, Promotion,
            PromotionStatus, CODE_NOT_APPLIED, CODE_NOT_PENDING, CODE_NOT_WINNER, CODE_NO_CHANGES,
            CODE_REVERT_CONFLICT,
        },
        refused, CompactionSettings, VariantModel,
    },
};

const AGENT_PROMPT_FILE: &str = "AGENTS.md";
const USER_PREFERENCES_FILE: &str = "USER.md";

impl crate::engine::AgentEngine {
    /// Digest of the prompt snapshot a new operator conversation binds now.
    pub async fn live_prompt_digest(&self) -> String {
        self.current_epoch_snapshot(PromptVariant::Operator)
            .await
            .digest()
    }

    async fn live_state(&self, config: &AppConfig) -> LiveState {
        let model = config.background_model.as_ref().and_then(|choice| {
            config
                .profiles
                .iter()
                .find(|profile| profile.id == choice.profile_id)
                .map(|profile| VariantModel {
                    profile_id: choice.profile_id.clone(),
                    model: if choice.model.trim().is_empty() {
                        profile.default_model.clone()
                    } else {
                        choice.model.clone()
                    },
                })
        });
        LiveState {
            model,
            compaction: CompactionSettings {
                max_context_tokens: self.config.max_context_tokens,
                threshold: self.config.compaction.threshold,
                keep_recent: self.config.compaction.keep_recent,
            },
            installed_skills: installed_skills(self.skill_manager.as_ref())
                .await
                .into_iter()
                .map(|skill| skill.name)
                .collect(),
            disabled_skills: config.capabilities.disabled_skills.clone(),
            installed_tools: self
                .tool_registry
                .definitions()
                .into_iter()
                .map(|tool| tool.name)
                .collect(),
            disabled_tools: config.capabilities.disabled_tools.clone(),
            agent_prompt: self.memory.read_named(AGENT_PROMPT_FILE).ok(),
            user_preferences: self.memory.read_named(USER_PREFERENCES_FILE).ok(),
        }
    }

    /// Records a promotion of the Variant as pending. Only an operator verdict
    /// naming one of its Trials as winner allows it.
    pub async fn plan_promotion(
        &self,
        experiment_id: &str,
        variant_id: &str,
        config: &AppConfig,
    ) -> Result<Promotion> {
        let variant = self.experiments.variant(experiment_id, variant_id).await?;
        let verdicts = self
            .trials
            .winning_inputs(experiment_id, variant_id)
            .await?;
        if verdicts.is_empty() {
            return Err(refused(
                RefusalKind::Conflict,
                CODE_NOT_WINNER,
                format!("no operator verdict names a Trial of {variant_id} as winner"),
            ));
        }
        let changes = plan(&variant.spec, &self.live_state(config).await);
        if changes.is_empty() {
            return Err(refused(
                RefusalKind::Conflict,
                CODE_NO_CHANGES,
                format!("{variant_id} already matches the live configuration"),
            ));
        }
        self.trials
            .create_promotion(
                experiment_id,
                variant_id,
                tier_of(&changes),
                &changes,
                &verdicts,
            )
            .await
    }

    pub async fn pending_promotion(&self, id: &str) -> Result<Promotion> {
        let promotion = self.trials.promotion(id).await?;
        if promotion.status != PromotionStatus::Pending {
            return Err(refused(
                RefusalKind::Conflict,
                CODE_NOT_PENDING,
                format!("promotion {id} is not pending"),
            ));
        }
        Ok(promotion)
    }

    /// Restores every file the applied promotion wrote.
    pub async fn revert_promotion(&self, id: &str) -> Result<()> {
        let promotion = self.trials.promotion(id).await?;
        if promotion.status != PromotionStatus::Applied {
            return Err(refused(
                RefusalKind::Conflict,
                CODE_NOT_APPLIED,
                format!("promotion {id} is not applied"),
            ));
        }
        revert_files(&promotion.files)?;
        self.trials.mark_promotion_reverted(id).await
    }

    /// Writes `changes` to `config_path` and the home's prompt files.
    pub fn write_promotion(
        &self,
        changes: &[Change],
        config_path: &Path,
    ) -> Result<Vec<FileChange>> {
        let mut writes: Vec<(std::path::PathBuf, String)> = Vec::new();
        if changes.iter().any(|change| {
            !matches!(
                change,
                Change::AgentPrompt { .. } | Change::UserPreferences { .. }
            )
        }) {
            let mut config = AppConfig::load_from_path(config_path)?;
            apply_to_config(changes, &mut config)?;
            let serialized = toml::to_string(&config)
                .map_err(|e| AppError::Validation(format!("failed to serialize config: {e}")))?;
            writes.push((config_path.to_path_buf(), serialized));
        }
        for change in changes {
            match change {
                Change::AgentPrompt { to } => {
                    writes.push((self.memory.root().join(AGENT_PROMPT_FILE), to.clone()));
                }
                Change::UserPreferences { to } => {
                    writes.push((self.memory.root().join(USER_PREFERENCES_FILE), to.clone()));
                }
                _ => {}
            }
        }
        let mut files = Vec::new();
        for (path, content) in writes {
            let before = read_optional(&path)?;
            write_optional(&path, Some(&content))?;
            files.push(FileChange {
                path: path.display().to_string(),
                before,
                after: Some(content),
            });
        }
        Ok(files)
    }
}

/// Restores every file to its content before the promotion, refusing when
/// any was changed since.
pub fn revert_files(files: &[FileChange]) -> Result<()> {
    let changed: Vec<&str> = files
        .iter()
        .map(|file| Ok((file, read_optional(Path::new(&file.path))?)))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .filter(|(file, current)| *current != file.after)
        .map(|(file, _)| file.path.as_str())
        .collect();
    if !changed.is_empty() {
        return Err(refused(
            RefusalKind::Conflict,
            CODE_REVERT_CONFLICT,
            format!("changed since the promotion: {}", changed.join(", ")),
        ));
    }
    for file in files {
        write_optional(Path::new(&file.path), file.before.as_deref())?;
    }
    Ok(())
}

fn read_optional(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(content) => Ok(Some(content)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn write_optional(path: &Path, content: Option<&str>) -> Result<()> {
    match content {
        Some(content) => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            let tmp = path.with_extension("promotion.tmp");
            fs::write(&tmp, content)?;
            fs::rename(&tmp, path)?;
        }
        None => match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        },
    }
    Ok(())
}
