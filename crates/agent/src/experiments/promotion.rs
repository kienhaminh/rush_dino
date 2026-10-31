//! Promoting a winning Variant to the live configuration through ADR 0004's
//! risk tiers.
use serde::{Deserialize, Serialize};

use rushdino_common::{
    config::{ChatModelChoice, CompactionConfig},
    AppConfig, Result,
};

use super::{
    unknown_reference, CompactionSettings, VariantModel, VariantSpec, TRIAL_BLOCKED_TOOLS,
};

pub const CODE_NOT_WINNER: &str = "variant_not_winner";
pub const CODE_NO_CHANGES: &str = "promotion_no_changes";
pub const CODE_NOT_PENDING: &str = "promotion_not_pending";
pub const CODE_NOT_APPLIED: &str = "promotion_not_applied";
pub const CODE_REVERT_CONFLICT: &str = "promotion_revert_conflict";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// Applies at once with a changelog entry and one-click revert.
    Low,
    /// Waits for the operator's approval.
    High,
}

impl Tier {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::High => "high",
        }
    }

    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "low" => Self::Low,
            _ => Self::High,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PromotionStatus {
    Pending,
    Applied,
    Rejected,
    Reverted,
}

impl PromotionStatus {
    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "applied" => Self::Applied,
            "rejected" => Self::Rejected,
            "reverted" => Self::Reverted,
            _ => Self::Pending,
        }
    }
}

/// One concrete change to the live configuration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Change {
    /// The model Main chat runs, on a provider profile.
    Model {
        from: Option<VariantModel>,
        to: VariantModel,
    },
    Compaction {
        from: CompactionSettings,
        to: CompactionSettings,
    },
    Skills {
        enable: Vec<String>,
        disable: Vec<String>,
    },
    Tools {
        enable: Vec<String>,
        disable: Vec<String>,
    },
    /// Main's prompt, written to `AGENTS.md` in the home.
    AgentPrompt {
        to: String,
    },
    UserPreferences {
        to: String,
    },
}

impl Change {
    pub fn tier(&self) -> Tier {
        match self {
            Self::Skills { .. } | Self::UserPreferences { .. } => Tier::Low,
            Self::Model { .. }
            | Self::Compaction { .. }
            | Self::Tools { .. }
            | Self::AgentPrompt { .. } => Tier::High,
        }
    }
}

/// The live configuration a promotion is planned against.
#[derive(Debug, Clone)]
pub struct LiveState {
    pub model: Option<VariantModel>,
    pub compaction: CompactionSettings,
    pub installed_skills: Vec<String>,
    pub disabled_skills: Vec<String>,
    pub installed_tools: Vec<String>,
    pub disabled_tools: Vec<String>,
    /// `AGENTS.md`; `BOOTSTRAP.md` stands in only until onboarding ends.
    pub agent_prompt: Option<String>,
    pub user_preferences: Option<String>,
}

/// The changes that make the live configuration match `spec`. The Variant's
/// agent subset is not promoted, and tools ADR 0007 blocks in Trials stay live.
pub fn plan(spec: &VariantSpec, live: &LiveState) -> Vec<Change> {
    let mut changes = Vec::new();
    if live.model.as_ref() != Some(&spec.model) {
        changes.push(Change::Model {
            from: live.model.clone(),
            to: spec.model.clone(),
        });
    }
    if live.compaction != spec.compaction {
        changes.push(Change::Compaction {
            from: live.compaction.clone(),
            to: spec.compaction.clone(),
        });
    }
    let (enable, disable) = switches(
        &spec.skills,
        &live.installed_skills,
        &live.disabled_skills,
        &[],
    );
    if !enable.is_empty() || !disable.is_empty() {
        changes.push(Change::Skills { enable, disable });
    }
    let (enable, disable) = switches(
        &spec.tools,
        &live.installed_tools,
        &live.disabled_tools,
        &TRIAL_BLOCKED_TOOLS,
    );
    if !enable.is_empty() || !disable.is_empty() {
        changes.push(Change::Tools { enable, disable });
    }
    if let Some(prompt) = &spec.prompt.agent_prompt {
        if live.agent_prompt.as_ref() != Some(prompt) {
            changes.push(Change::AgentPrompt { to: prompt.clone() });
        }
    }
    if let Some(preferences) = &spec.prompt.user_preferences {
        if live.user_preferences.as_ref() != Some(preferences) {
            changes.push(Change::UserPreferences {
                to: preferences.clone(),
            });
        }
    }
    changes
}

/// Installed names to enable and to disable so that exactly `wanted` stay
/// enabled; `untouched` names are never switched.
fn switches(
    wanted: &[String],
    installed: &[String],
    disabled: &[String],
    untouched: &[&str],
) -> (Vec<String>, Vec<String>) {
    let mut enable = Vec::new();
    let mut disable = Vec::new();
    for name in installed {
        if untouched.contains(&name.as_str()) {
            continue;
        }
        let is_disabled = disabled.contains(name);
        let keep = wanted.contains(name);
        if keep && is_disabled {
            enable.push(name.clone());
        } else if !keep && !is_disabled {
            disable.push(name.clone());
        }
    }
    enable.sort();
    enable.dedup();
    disable.sort();
    disable.dedup();
    (enable, disable)
}

pub fn tier_of(changes: &[Change]) -> Tier {
    changes.iter().map(Change::tier).max().unwrap_or(Tier::Low)
}

/// Applies the configuration changes to `config`; prompt files are written apart.
pub fn apply_to_config(changes: &[Change], config: &mut AppConfig) -> Result<()> {
    for change in changes {
        match change {
            Change::Model { to, .. } => {
                if !config
                    .profiles
                    .iter()
                    .any(|profile| profile.id == to.profile_id)
                {
                    return Err(unknown_reference(
                        "profile",
                        std::slice::from_ref(&to.profile_id),
                    ));
                }
                config.chat_model_choice = Some(ChatModelChoice {
                    profile_id: to.profile_id.clone(),
                    model: to.model.clone(),
                });
            }
            Change::Compaction { to, .. } => {
                config.agent.max_context_tokens = Some(to.max_context_tokens);
                config.compaction = CompactionConfig {
                    threshold: to.threshold,
                    keep_recent: to.keep_recent,
                };
            }
            Change::Skills { enable, disable } => {
                toggle(&mut config.capabilities.disabled_skills, enable, disable);
            }
            Change::Tools { enable, disable } => {
                toggle(&mut config.capabilities.disabled_tools, enable, disable);
            }
            Change::AgentPrompt { .. } | Change::UserPreferences { .. } => {}
        }
    }
    Ok(())
}

fn toggle(disabled: &mut Vec<String>, enable: &[String], disable: &[String]) {
    disabled.retain(|name| !enable.contains(name));
    disabled.extend(disable.iter().cloned());
    disabled.sort();
    disabled.dedup();
}

/// A file a promotion wrote, with its content before and after; `None` when absent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// A promotion as the API returns it: the pending approval, then the changelog entry.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Promotion {
    pub id: String,
    pub experiment_id: String,
    pub variant_id: String,
    pub tier: Tier,
    pub status: PromotionStatus,
    pub changes: Vec<Change>,
    /// Inputs whose operator verdict names a Trial of this Variant as winner.
    pub verdict_input_ids: Vec<String>,
    pub results_path: String,
    pub files: Vec<FileChange>,
    /// Digest of the live prompt snapshot before and after the change applied.
    pub digest_before: Option<String>,
    pub digest_after: Option<String>,
    pub created_at: String,
    pub decided_at: Option<String>,
    pub reverted_at: Option<String>,
}
