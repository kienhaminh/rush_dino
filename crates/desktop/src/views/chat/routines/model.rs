//! Rules of the routines dialog (web `AgentLoopsPanel`, `LoopFormCard`, `loopSchedule`):
//! schedule presets, labels and the request bodies for `/api/agent-loops`.

use serde::Deserialize;
use serde_json::{Map, Value, json};

const NAME_MISSING: &str = "Name the routine.";
const PROMPT_MISSING: &str = "Write the routine's prompt.";
const INTERVAL_NOT_NUMBER: &str = "Enter the interval as a whole number.";
const INTERVAL_TOO_SMALL: &str = "Routines run at most every 15 minutes.";
const INTERVAL_TOO_LONG: &str = "That interval is too long.";
const CRON_MISSING: &str = "Enter a cron expression.";

/// A form field a save can stop on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Name,
    When,
    Prompt,
}

/// The field a form error points at, for its red edge; `None` for an error from the server.
pub fn invalid_field(error: &str) -> Option<Field> {
    match error {
        NAME_MISSING => Some(Field::Name),
        PROMPT_MISSING => Some(Field::Prompt),
        INTERVAL_NOT_NUMBER | INTERVAL_TOO_SMALL | INTERVAL_TOO_LONG | CRON_MISSING => {
            Some(Field::When)
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RoutineLoop {
    pub id: String,
    pub agent_id: String,
    pub name: String,
    pub prompt: String,
    pub interval_secs: Option<i64>,
    pub cron_expr: Option<String>,
    pub enabled: bool,
    pub model_tier: Option<String>,
    pub timezone: Option<String>,
    pub quiet_if_empty: bool,
    pub next_run_at: Option<String>,
    pub last_run_at: Option<String>,
    pub last_status: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RoutineRun {
    pub id: String,
    pub status: String,
    pub summary: Option<String>,
    pub error: Option<String>,
    pub started_at: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Items<T> {
    #[serde(default)]
    pub items: Vec<T>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cadence {
    Hourly,
    DailyMorning,
    Weekdays,
    WeeklyFriday,
    Interval,
    Cron,
}

impl Cadence {
    pub const ALL: [Self; 6] = [
        Self::Hourly,
        Self::DailyMorning,
        Self::Weekdays,
        Self::WeeklyFriday,
        Self::Interval,
        Self::Cron,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hourly => "Every hour",
            Self::DailyMorning => "Daily at 07:00",
            Self::Weekdays => "Weekdays at 09:00",
            Self::WeeklyFriday => "Fridays at 09:00",
            Self::Interval => "Custom interval",
            Self::Cron => "Custom cron",
        }
    }

    /// The cron a preset stands for; `None` for the custom cadences.
    pub fn preset_cron(self) -> Option<&'static str> {
        match self {
            Self::Hourly => Some("0 * * * *"),
            Self::DailyMorning => Some("0 7 * * *"),
            Self::Weekdays => Some("0 9 * * 1-5"),
            Self::WeeklyFriday => Some("0 9 * * 5"),
            Self::Interval | Self::Cron => None,
        }
    }
}

/// The unit a custom interval is typed in; the server stores seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntervalUnit {
    Seconds,
    Minutes,
    Hours,
}

impl IntervalUnit {
    pub const ALL: [Self; 3] = [Self::Seconds, Self::Minutes, Self::Hours];

    pub fn label(self) -> &'static str {
        match self {
            Self::Seconds => "seconds",
            Self::Minutes => "minutes",
            Self::Hours => "hours",
        }
    }

    fn secs(self) -> i64 {
        match self {
            Self::Seconds => 1,
            Self::Minutes => 60,
            Self::Hours => 3600,
        }
    }

    /// A saved interval in the largest unit that holds it whole: 21600 is 6 hours, 90 stays
    /// 90 seconds.
    pub fn split(secs: i64) -> (String, Self) {
        let unit = [Self::Hours, Self::Minutes]
            .into_iter()
            .find(|unit| secs >= unit.secs() && secs % unit.secs() == 0)
            .unwrap_or(Self::Seconds);
        ((secs / unit.secs()).to_string(), unit)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timezone {
    Local,
    Utc,
}

impl Timezone {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Utc => "UTC",
        }
    }

    fn from_saved(raw: Option<&str>) -> Self {
        if raw == Some("UTC") {
            Self::Utc
        } else {
            Self::Local
        }
    }
}

pub fn detect_cadence(routine: Option<&RoutineLoop>) -> Cadence {
    let Some(routine) = routine else {
        return Cadence::DailyMorning;
    };
    match routine.cron_expr.as_deref() {
        Some(cron) => Cadence::ALL
            .into_iter()
            .find(|c| c.preset_cron() == Some(cron))
            .unwrap_or(Cadence::Cron),
        None => Cadence::Interval,
    }
}

pub fn schedule_label(routine: &RoutineLoop) -> String {
    // Local time goes without saying; only a routine saved in UTC says so.
    let tz = if routine.timezone.as_deref() == Some("UTC") {
        " (UTC)"
    } else {
        ""
    };
    if let Some(cron) = routine.cron_expr.as_deref() {
        let base = match cron {
            "0 * * * *" => "Hourly".to_owned(),
            "0 7 * * *" => "Daily 07:00".to_owned(),
            "0 9 * * 1-5" => "Weekdays 09:00".to_owned(),
            "0 9 * * 5" => "Fridays 09:00".to_owned(),
            other => format!("Cron: {other}"),
        };
        return format!("{base}{tz}");
    }
    let secs = routine.interval_secs.unwrap_or(0);
    if secs >= 3600 && secs % 3600 == 0 {
        format!("Every {}h", secs / 3600)
    } else if secs >= 60 && secs % 60 == 0 {
        format!("Every {}m", secs / 60)
    } else {
        format!("Every {secs}s")
    }
}

/// A run or routine state as words, never the raw key.
pub fn status_label(raw: &str) -> String {
    match raw {
        "skipped_paused" => "Skipped: bot paused".to_owned(),
        "skipped_budget" => "Skipped: over budget".to_owned(),
        other => {
            let spaced = other.replace('_', " ");
            let mut chars = spaced.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => String::new(),
            }
        }
    }
}

/// Short local time for a stored RFC 3339 stamp ("Nov 30, 09:15"); the raw text when unparsable.
pub fn format_stamp(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%b %-d, %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| iso.to_owned())
}

/// The form's values as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutineDraft {
    pub name: String,
    pub prompt: String,
    /// `""` is the bot's default tier. The form no longer offers a choice; an edit keeps the
    /// tier a routine was saved with.
    pub model_tier: String,
    pub cadence: Cadence,
    /// New routines run on local time; an edit keeps a routine saved in UTC.
    pub timezone: Timezone,
    /// The interval as typed, counted in `interval_unit`.
    pub interval: String,
    pub interval_unit: IntervalUnit,
    pub cron_expr: String,
    pub quiet_if_empty: bool,
}

/// A new custom interval starts at 15 minutes, the shortest the server takes.
const DEFAULT_INTERVAL_SECS: i64 = 900;
const MIN_INTERVAL_SECS: i64 = 900;

impl RoutineDraft {
    pub fn new() -> Self {
        let (interval, interval_unit) = IntervalUnit::split(DEFAULT_INTERVAL_SECS);
        Self {
            name: String::new(),
            prompt: String::new(),
            model_tier: String::new(),
            cadence: Cadence::DailyMorning,
            timezone: Timezone::Local,
            interval,
            interval_unit,
            cron_expr: "0 * * * *".to_owned(),
            quiet_if_empty: false,
        }
    }

    pub fn from_routine(routine: &RoutineLoop) -> Self {
        let (interval, interval_unit) =
            IntervalUnit::split(routine.interval_secs.unwrap_or(DEFAULT_INTERVAL_SECS));
        Self {
            name: routine.name.clone(),
            prompt: routine.prompt.clone(),
            model_tier: routine.model_tier.clone().unwrap_or_default(),
            cadence: detect_cadence(Some(routine)),
            timezone: Timezone::from_saved(routine.timezone.as_deref()),
            interval,
            interval_unit,
            cron_expr: routine
                .cron_expr
                .clone()
                .unwrap_or_else(|| "0 * * * *".to_owned()),
            quiet_if_empty: routine.quiet_if_empty,
        }
    }

    /// Checked fields shared by create and update, or the first problem as one sentence.
    fn checked(&self) -> Result<Map<String, Value>, &'static str> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(NAME_MISSING);
        }
        let prompt = self.prompt.trim();
        if prompt.is_empty() {
            return Err(PROMPT_MISSING);
        }
        let mut body = Map::new();
        body.insert("name".into(), json!(name));
        body.insert("prompt".into(), json!(prompt));
        match self.cadence {
            Cadence::Interval => {
                let count: i64 = self
                    .interval
                    .replace(',', "")
                    .trim()
                    .parse()
                    .map_err(|_| INTERVAL_NOT_NUMBER)?;
                let secs = count
                    .checked_mul(self.interval_unit.secs())
                    .ok_or(INTERVAL_TOO_LONG)?;
                if secs < MIN_INTERVAL_SECS {
                    return Err(INTERVAL_TOO_SMALL);
                }
                body.insert("intervalSecs".into(), json!(secs));
            }
            cadence => {
                let cron = match cadence.preset_cron() {
                    Some(preset) => preset.to_owned(),
                    None => self.cron_expr.trim().to_owned(),
                };
                if cron.is_empty() {
                    return Err(CRON_MISSING);
                }
                body.insert("cronExpr".into(), json!(cron));
            }
        }
        body.insert("timezone".into(), json!(self.timezone.as_str()));
        body.insert("quietIfEmpty".into(), json!(self.quiet_if_empty));
        Ok(body)
    }

    pub fn create_body(&self, agent_id: &str) -> Result<Value, &'static str> {
        let mut body = self.checked()?;
        body.insert("agentId".into(), json!(agent_id));
        let tier = self.model_tier.trim();
        if !tier.is_empty() {
            body.insert("modelTier".into(), json!(tier));
        }
        Ok(Value::Object(body))
    }

    /// An update names every schedule field, `null` clearing the one not used.
    pub fn update_body(&self) -> Result<Value, &'static str> {
        let mut body = self.checked()?;
        body.entry("intervalSecs").or_insert(Value::Null);
        body.entry("cronExpr").or_insert(Value::Null);
        let tier = self.model_tier.trim();
        body.insert(
            "modelTier".into(),
            if tier.is_empty() {
                Value::Null
            } else {
                json!(tier)
            },
        );
        Ok(Value::Object(body))
    }
}

impl Default for RoutineDraft {
    fn default() -> Self {
        Self::new()
    }
}

pub const SERVER_NOT_CONNECTED: &str = "The local server is not connected.";

/// A list after one read: a failed read keeps a list already shown, and only replaces
/// nothing (or an earlier failure) with the error.
pub fn list_after_read<T>(
    previous: Option<Result<Vec<T>, String>>,
    read: Result<Vec<T>, String>,
) -> Option<Result<Vec<T>, String>> {
    match (previous, read) {
        (_, Ok(list)) => Some(Ok(list)),
        (Some(Ok(list)), Err(_)) => Some(Ok(list)),
        (_, Err(err)) => Some(Err(err)),
    }
}
