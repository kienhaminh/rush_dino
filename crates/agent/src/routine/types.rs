//! Routine domain types: schedules, definitions, patches, and execution run history.
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Shared prompt compiled from `crates/agent/src/prompts/routine.md`.
pub const ROUTINE_PROMPT: &str = include_str!("../prompts/routine.md");

/// Timezone used when evaluating 5-field cron schedules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RoutineTimezone {
    #[default]
    Local,
    Utc,
}

impl RoutineTimezone {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Utc => "utc",
        }
    }

    pub fn parse(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("utc") {
            Self::Utc
        } else {
            Self::Local
        }
    }
}

/// Supported schedule definitions encapsulated behind one enum boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scheduleKind", rename_all = "lowercase")]
pub enum RoutineSchedule {
    Once {
        at: DateTime<Utc>,
    },
    Interval {
        secs: u64,
    },
    Cron {
        expr: String,
        #[serde(default)]
        timezone: RoutineTimezone,
    },
}

/// Persisted scheduled routine owned by a single bot.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Routine {
    pub id: String,
    pub bot_id: String,
    pub name: String,
    pub prompt: String,
    pub schedule_kind: String,
    pub schedule_value: String,
    pub timezone: RoutineTimezone,
    pub quiet_if_empty: bool,
    pub enabled: bool,
    pub next_run_at: Option<String>,
    pub last_run_at: Option<String>,
    pub last_status: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl Routine {
    /// Reconstructs the typed [`RoutineSchedule`] from persisted columns.
    pub fn schedule(&self) -> rushdino_common::Result<RoutineSchedule> {
        RoutineSchedule::from_columns(&self.schedule_kind, &self.schedule_value, self.timezone)
    }

    /// Builds the user-role trigger message sent to this routine's isolated background session.
    pub fn trigger_prompt(&self, last_summary: Option<&str>) -> String {
        let mut parts = vec![
            ROUTINE_PROMPT.trim().to_owned(),
            format!(
                "Scheduled task: {}\nQuiet mode if nothing new: {}",
                self.name,
                if self.quiet_if_empty { "on" } else { "off" }
            ),
        ];
        if let Some(prev) = last_summary.map(str::trim).filter(|s| !s.is_empty()) {
            parts.push(format!("Your previous update to the user:\n{prev}"));
        }
        parts.push(format!("Instructions:\n{}", self.prompt.trim()));
        parts.join("\n\n")
    }
}

/// Input for creating a new [`Routine`].
#[derive(Debug, Clone)]
pub struct NewRoutine {
    pub bot_id: String,
    pub name: String,
    pub prompt: String,
    pub schedule: RoutineSchedule,
    pub quiet_if_empty: bool,
    pub enabled: bool,
}

/// Partial update for an existing [`Routine`].
#[derive(Debug, Clone, Default)]
pub struct RoutineUpdate {
    pub name: Option<String>,
    pub prompt: Option<String>,
    pub schedule: Option<RoutineSchedule>,
    pub quiet_if_empty: Option<bool>,
    pub enabled: Option<bool>,
}

/// One execution record linking a routine run to its background session and trace.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutineRun {
    pub id: String,
    pub routine_id: String,
    pub bot_id: String,
    pub session_id: String,
    pub trace_id: Option<String>,
    pub status: String,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}
