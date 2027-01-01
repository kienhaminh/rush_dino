//! Types and configuration for nightly recursive memory consolidation.
use std::{fmt, str::FromStr};

use chrono::{DateTime, Utc};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};

use crate::constants::{
    DREAM_EPISODE_TTL_DAYS, DREAM_MAX_ACTIVE_RULES, DREAM_MAX_PROFILE_RULES, DREAM_MAX_STEPS,
    DREAM_RULE_DECAY_DAYS, DREAM_TEMPERATURE,
};

/// Lifecycle state of one recorded dream run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DreamStatus {
    Running,
    Completed,
    Skipped,
    Failed,
}

impl DreamStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }
}

impl fmt::Display for DreamStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DreamStatus {
    type Err = AppError;

    fn from_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "running" => Ok(Self::Running),
            "completed" => Ok(Self::Completed),
            "skipped" => Ok(Self::Skipped),
            "failed" => Ok(Self::Failed),
            other => Err(AppError::Validation(format!(
                "unknown dream status '{other}'"
            ))),
        }
    }
}

/// Persisted audit record for one dream consolidation cycle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DreamRun {
    pub id: String,
    pub status: DreamStatus,
    pub episodes_processed: usize,
    pub rules_upserted: usize,
    pub memories_pruned: usize,
    pub summary: Option<String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

/// Tunable limits for one agentic dream consolidation pass.
#[derive(Debug, Clone)]
pub struct DreamConfig {
    pub model: Option<String>,
    pub context_window: Option<u32>,
    pub max_steps: usize,
    pub temperature: f32,
    pub episode_ttl_days: i64,
    pub rule_decay_days: i64,
    pub max_active_rules: usize,
    pub max_profile_rules: usize,
}

impl Default for DreamConfig {
    fn default() -> Self {
        Self {
            model: None,
            context_window: None,
            max_steps: DREAM_MAX_STEPS,
            temperature: DREAM_TEMPERATURE,
            episode_ttl_days: DREAM_EPISODE_TTL_DAYS,
            rule_decay_days: DREAM_RULE_DECAY_DAYS,
            max_active_rules: DREAM_MAX_ACTIVE_RULES,
            max_profile_rules: DREAM_MAX_PROFILE_RULES,
        }
    }
}
