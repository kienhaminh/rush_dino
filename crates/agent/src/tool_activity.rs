//! Recent tool calls made by bots:
//! - Per mission in a Space file's chat, so file windows show each bot's cursor where it works.
//! - Globally per bot (in memory, forgotten after [`FORGET_AFTER`]), so Ambient Live State and the
//!   Pre-write Area Guard (Soft Gate 3A) know what each teammate is actively touching.
//!
//! Nothing here blocks execution permanently.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::runtime_context::ToolExecutionContext;

/// Arguments kept from a call: the ones that name what it works on. Contents, commands and
/// queries are never kept.
const KEPT_ARGS: [&str; 8] = [
    "action", "space_id", "path", "parent", "name", "kind", "to", "group_id",
];
/// A kept argument is cut to this many characters.
const MAX_ARG_CHARS: usize = 300;
/// Calls kept per bot and mission (or globally per bot), newest last.
const KEPT_CALLS: usize = 12;
/// A mission or bot whose calls stopped for this long is forgotten.
const FORGET_AFTER: Duration = Duration::from_secs(15 * 60);
/// Window in which a peer's recent `edit`/`write` counts as active for pre-write conflict checks.
const CONFLICT_WINDOW: Duration = Duration::from_secs(5 * 60);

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

/// Summary of another bot's active or recent tool work for Ambient Live State.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerActivity {
    pub bot_id: String,
    pub running_tool: Option<String>,
    pub recent_paths: Vec<String>,
    pub last_at: DateTime<Utc>,
}

/// Detected overlap before `edit` or `write` touches a file another bot is working on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaConflict {
    pub bot_id: String,
    pub path: String,
    pub tool: String,
    pub same_file: bool,
}

/// One mission's recent calls, by bot.
#[derive(Debug, Default)]
struct Mission {
    bots: HashMap<String, VecDeque<ToolActivity>>,
    last: Option<DateTime<Utc>>,
}

/// One bot's global recent calls (across Space and non-Space turns).
#[derive(Debug, Default)]
struct BotActivity {
    calls: VecDeque<ToolActivity>,
    last: Option<DateTime<Utc>>,
}

/// Recent tool calls per mission (Space cursors) and globally per bot (Ambient Live State &
/// Pre-write Area Guard).
#[derive(Debug, Default)]
pub struct ToolActivityLog {
    missions: Mutex<HashMap<String, Mission>>,
    bots: Mutex<HashMap<String, BotActivity>>,
    /// Per-run `(run_key, normalized_target_path)` already warned once (Soft Gate 3A).
    warned: Mutex<HashMap<(String, PathBuf), DateTime<Utc>>>,
    seq: AtomicU64,
}

/// What [`ToolActivityLog::started`] hands back so the same call can be marked finished.
#[derive(Debug, Clone)]
pub struct ActivityTicket {
    mission_id: Option<String>,
    actor_id: String,
    seq: u64,
}

impl ToolActivityLog {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a call as it starts: globally for every turn with a tool name, and additionally
    /// per mission when working inside a fenced Space folder.
    pub fn started(
        &self,
        context: &ToolExecutionContext,
        tool_call_id: &str,
        tool: &str,
        args: &Value,
    ) -> Option<ActivityTicket> {
        if tool.is_empty() || context.actor().is_empty() {
            return None;
        }
        let is_space = match context.space_binding {
            crate::space_binding::SpaceBinding::DesktopSpace { .. }
            | crate::space_binding::SpaceBinding::LegacyPinnedFolder { .. } => true,
            crate::space_binding::SpaceBinding::None => false,
        };
        let mission_id = context
            .mission_id
            .as_deref()
            .filter(|m| !m.is_empty() && is_space);
        self.record_start(
            mission_id,
            context.actor(),
            tool_call_id,
            tool,
            args,
            Utc::now(),
        )
    }

    fn record_start(
        &self,
        mission_id: Option<&str>,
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
        {
            let mut bots = self.bots.lock().unwrap_or_else(|e| e.into_inner());
            bots.retain(|_, b| {
                b.last
                    .is_some_and(|last| now - last < chrono_span(FORGET_AFTER))
            });
            let bot = bots.entry(actor_id.to_owned()).or_default();
            bot.last = Some(now);
            bot.calls.push_back(activity.clone());
            while bot.calls.len() > KEPT_CALLS {
                bot.calls.pop_front();
            }
        }
        if let Some(mission_id) = mission_id {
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
        }
        Some(ActivityTicket {
            mission_id: mission_id.map(str::to_owned),
            actor_id: actor_id.to_owned(),
            seq,
        })
    }

    /// Marks the ticket's call finished.
    pub fn finished(&self, ticket: &ActivityTicket, failed: bool) {
        self.record_finish(ticket, failed, Utc::now());
    }

    fn record_finish(&self, ticket: &ActivityTicket, failed: bool, now: DateTime<Utc>) {
        {
            let mut bots = self.bots.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(bot) = bots.get_mut(&ticket.actor_id) {
                bot.last = Some(now);
                if let Some(call) = bot.calls.iter_mut().find(|c| c.seq == ticket.seq) {
                    call.finished_at = Some(now);
                    call.failed = failed;
                }
            }
        }
        if let Some(mission_id) = ticket.mission_id.as_deref() {
            let mut missions = self.missions.lock().unwrap_or_else(|e| e.into_inner());
            let Some(mission) = missions.get_mut(mission_id) else {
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

    /// Returns recently active peers (excluding `exclude_bot`) for Ambient Live State.
    pub fn active_peers(&self, exclude_bot: &str) -> Vec<PeerActivity> {
        self.active_peers_at(exclude_bot, Utc::now())
    }

    fn active_peers_at(&self, exclude_bot: &str, now: DateTime<Utc>) -> Vec<PeerActivity> {
        let window = chrono_span(CONFLICT_WINDOW);
        let bots = self.bots.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for (bot_id, entry) in bots.iter() {
            if bot_id == exclude_bot {
                continue;
            }
            let Some(last_at) = entry.last else {
                continue;
            };
            let has_running = entry.calls.iter().any(ToolActivity::running);
            if !has_running && now - last_at >= window {
                continue;
            }
            let running_tool = entry
                .calls
                .iter()
                .rev()
                .find(|c| c.running())
                .map(|c| c.tool.clone());
            let mut recent_paths = Vec::new();
            for call in entry.calls.iter().rev() {
                if !call.running() && now - call.finished_at.unwrap_or(call.started_at) >= window {
                    continue;
                }
                if let Some(path) = call.arg("path") {
                    if !recent_paths.iter().any(|p: &String| p == path) {
                        recent_paths.push(path.to_owned());
                    }
                }
                if recent_paths.len() >= 3 {
                    break;
                }
            }
            out.push(PeerActivity {
                bot_id: bot_id.clone(),
                running_tool,
                recent_paths,
                last_at,
            });
        }
        out.sort_by(|a, b| {
            b.last_at
                .cmp(&a.last_at)
                .then_with(|| a.bot_id.cmp(&b.bot_id))
        });
        out
    }

    /// Soft Gate 3A: checks before `edit`/`write` whether another bot has an active or recent
    /// `edit`/`write` on the exact same file or inside the same non-root parent directory.
    /// Warns at most once per `(run_key, target)` so a subsequent retry proceeds.
    pub fn check_pre_write_conflict(
        &self,
        run_key: &str,
        actor_id: &str,
        target: &Path,
        workspace_root: &Path,
    ) -> Option<AreaConflict> {
        self.check_pre_write_conflict_at(run_key, actor_id, target, workspace_root, Utc::now())
    }

    fn check_pre_write_conflict_at(
        &self,
        run_key: &str,
        actor_id: &str,
        target: &Path,
        workspace_root: &Path,
        now: DateTime<Utc>,
    ) -> Option<AreaConflict> {
        let norm_target = normalize_path(target);
        let norm_root = normalize_path(workspace_root);
        let target_parent = target.parent().map(normalize_path);
        let window = chrono_span(CONFLICT_WINDOW);

        let conflict = {
            let bots = self.bots.lock().unwrap_or_else(|e| e.into_inner());
            let mut found = None;
            for (bot_id, entry) in bots.iter() {
                if bot_id == actor_id {
                    continue;
                }
                for call in entry.calls.iter().rev() {
                    if !matches!(call.tool.as_str(), "edit" | "write") || call.failed {
                        continue;
                    }
                    let recent =
                        call.running() || call.finished_at.is_some_and(|at| now - at < window);
                    if !recent {
                        continue;
                    }
                    let Some(raw_path) = call.arg("path") else {
                        continue;
                    };
                    let other_path = if Path::new(raw_path).is_absolute() {
                        PathBuf::from(raw_path)
                    } else {
                        workspace_root.join(raw_path)
                    };
                    let norm_other = normalize_path(&other_path);
                    let same_file = norm_other == norm_target;
                    let same_subdir = !same_file
                        && target_parent.as_deref().is_some_and(|tp| {
                            tp != norm_root.as_path()
                                && other_path.parent().map(normalize_path).as_deref() == Some(tp)
                        });
                    if same_file || same_subdir {
                        found = Some(AreaConflict {
                            bot_id: bot_id.clone(),
                            path: raw_path.to_owned(),
                            tool: call.tool.clone(),
                            same_file,
                        });
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            found
        }?;

        let mut warned = self.warned.lock().unwrap_or_else(|e| e.into_inner());
        warned.retain(|_, at| now - *at < chrono_span(FORGET_AFTER));
        let key = (run_key.to_owned(), norm_target);
        if warned.contains_key(&key) {
            return None;
        }
        warned.insert(key, now);
        Some(conflict)
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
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
