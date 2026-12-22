//! The tool calls each bot made lately in a Space file's chat: which tool, the few short
//! arguments that say what it works on (a path, the bot it messages), and whether it has
//! finished. Kept in memory per mission so a file window can show each bot's cursor where it
//! really works. Nothing here changes how a tool runs.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::runtime_context::ToolExecutionContext;

/// Arguments kept from a call: the ones that name what it works on. Contents, commands and
/// queries are never kept.
const KEPT_ARGS: [&str; 7] = ["action", "space_id", "path", "parent", "name", "kind", "to"];
/// A kept argument is cut to this many characters.
const MAX_ARG_CHARS: usize = 300;
/// Calls kept per bot and mission, newest last.
const KEPT_CALLS: usize = 12;
/// A mission whose bots made no call for this long is forgotten.
const FORGET_AFTER: Duration = Duration::from_secs(15 * 60);

/// One tool call a bot made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolActivity {
    /// Grows with every call the log records, across bots and missions.
    pub seq: u64,
    pub tool_call_id: String,
    pub tool: String,
    /// The call's short arguments named in [`KEPT_ARGS`], as strings.
    pub args: BTreeMap<String, String>,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub failed: bool,
}

impl ToolActivity {
    pub fn arg(&self, key: &str) -> Option<&str> {
        self.args.get(key).map(String::as_str)
    }

    pub fn running(&self) -> bool {
        self.finished_at.is_none()
    }
}

/// One mission's recent calls, by bot.
#[derive(Debug, Default)]
struct Mission {
    bots: HashMap<String, VecDeque<ToolActivity>>,
    last: Option<DateTime<Utc>>,
}

/// Recent tool calls of turns fenced to a Space folder, by mission and bot.
#[derive(Debug, Default)]
pub struct ToolActivityLog {
    missions: Mutex<HashMap<String, Mission>>,
    seq: AtomicU64,
}

/// What [`ToolActivityLog::started`] hands back so the same call can be marked finished.
#[derive(Debug, Clone)]
pub struct ActivityTicket {
    mission_id: String,
    actor_id: String,
    seq: u64,
}

impl ToolActivityLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a call as it starts, when its turn works in a Space folder for a mission.
    pub fn started(
        &self,
        context: &ToolExecutionContext,
        tool_call_id: &str,
        tool: &str,
        args: &Value,
    ) -> Option<ActivityTicket> {
        let mission_id = context.mission_id.as_deref().filter(|m| !m.is_empty())?;
        let is_space = match context.space_binding {
            crate::mission_folders::SpaceBinding::DesktopSpace { .. }
            | crate::mission_folders::SpaceBinding::LegacyPinnedFolder { .. } => true,
            crate::mission_folders::SpaceBinding::None => false,
        };
        if !is_space || tool.is_empty() {
            return None;
        }
        self.record_start(
            mission_id,
            context.actor_or_main(),
            tool_call_id,
            tool,
            args,
            Utc::now(),
        )
    }

    fn record_start(
        &self,
        mission_id: &str,
        actor_id: &str,
        tool_call_id: &str,
        tool: &str,
        args: &Value,
        now: DateTime<Utc>,
    ) -> Option<ActivityTicket> {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        let activity = ToolActivity {
            seq,
            tool_call_id: tool_call_id.to_owned(),
            tool: tool.to_owned(),
            args: kept_args(args),
            started_at: now,
            finished_at: None,
            failed: false,
        };
        let mut missions = self.missions.lock().unwrap_or_else(|e| e.into_inner());
        missions.retain(|_, m| {
            m.last
                .is_some_and(|last| now - last < chrono_span(FORGET_AFTER))
        });
        let mission = missions.entry(mission_id.to_owned()).or_default();
        mission.last = Some(now);
        let calls = mission.bots.entry(actor_id.to_owned()).or_default();
        calls.push_back(activity);
        while calls.len() > KEPT_CALLS {
            calls.pop_front();
        }
        Some(ActivityTicket {
            mission_id: mission_id.to_owned(),
            actor_id: actor_id.to_owned(),
            seq,
        })
    }

    /// Marks the ticket's call finished.
    pub fn finished(&self, ticket: &ActivityTicket, failed: bool) {
        self.record_finish(ticket, failed, Utc::now());
    }

    fn record_finish(&self, ticket: &ActivityTicket, failed: bool, now: DateTime<Utc>) {
        let mut missions = self.missions.lock().unwrap_or_else(|e| e.into_inner());
        let Some(mission) = missions.get_mut(&ticket.mission_id) else {
            return;
        };
        mission.last = Some(now);
        let Some(call) = mission
            .bots
            .get_mut(&ticket.actor_id)
            .and_then(|calls| calls.iter_mut().find(|c| c.seq == ticket.seq))
        else {
            return;
        };
        call.finished_at = Some(now);
        call.failed = failed;
    }

    /// Each bot's recent calls on `mission_id`, oldest first.
    pub fn for_mission(&self, mission_id: &str) -> HashMap<String, Vec<ToolActivity>> {
        let missions = self.missions.lock().unwrap_or_else(|e| e.into_inner());
        missions
            .get(mission_id)
            .map(|m| {
                m.bots
                    .iter()
                    .map(|(bot, calls)| (bot.clone(), calls.iter().cloned().collect()))
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn chrono_span(span: Duration) -> chrono::Duration {
    chrono::Duration::from_std(span).unwrap_or(chrono::Duration::MAX)
}

/// The call's string arguments named in [`KEPT_ARGS`], each cut to [`MAX_ARG_CHARS`].
fn kept_args(args: &Value) -> BTreeMap<String, String> {
    let Some(object) = args.as_object() else {
        return BTreeMap::new();
    };
    KEPT_ARGS
        .iter()
        .filter_map(|key| {
            let value = object.get(*key)?.as_str()?.trim();
            (!value.is_empty()).then(|| {
                (
                    (*key).to_owned(),
                    value.chars().take(MAX_ARG_CHARS).collect(),
                )
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "tool_activity_tests.rs"]
mod tests;
