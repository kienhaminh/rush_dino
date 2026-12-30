//! Where each bot works in an opened file: its latest tool calls in the file's team chat, from
//! the engine's tool activity log, as the cursor the file window draws. Every step comes from a
//! call the bot really made; nothing is guessed.

use std::collections::HashMap;
use std::path::{Component, Path};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::Serialize;

use rushdino_agent::tool_activity::ToolActivity;

use super::kinds::{self, NewFileKind};

/// A bot that stopped working in the file keeps its cursor this long after its last call, so
/// the window can show it finishing before it fades.
pub(crate) const LINGER: chrono::Duration = chrono::Duration::seconds(30);

/// What a step does, from the tool and its arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CursorAction {
    /// Reads a file or the canvas's pages.
    View,
    /// Writes or edits a file.
    Edit,
    /// Makes a new file or folder.
    Create,
    /// Lists or searches files.
    Search,
    /// Renders a video project on the desktop, or takes the sound out of a video.
    Run,
    /// Messages a teammate.
    Message,
    /// Updates its plan or the team's tasks.
    Plan,
    /// Searches or reads the web.
    Research,
    /// Writes to the operator.
    Reply,
    /// Asks the operator.
    Ask,
    Other,
}

/// One tool call, as a cursor shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CursorStep {
    /// Grows with every call; a newer step has a larger one.
    pub seq: u64,
    pub action: CursorAction,
    pub tool: String,
    /// The file or folder the call works on, relative to the Space folder.
    pub path: Option<String>,
    /// The teammate a message goes to.
    pub to: Option<String>,
    pub running: bool,
    pub failed: bool,
    pub started_at: String,
    pub finished_at: Option<String>,
}

/// One bot's cursor in a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileCursor {
    pub bot_id: String,
    /// Still working in the file's chat (a running turn, a team post in progress, or a call
    /// that has not returned).
    pub active: bool,
    /// The bot's latest call, whatever it works on.
    pub doing: Option<CursorStep>,
    /// The latest call on this file (a frame, a page, the canvas): where the cursor rests.
    pub at: Option<CursorStep>,
    /// The place in the file the bot named for its part of the work.
    pub area: Option<String>,
}

/// The cursors of `file` (a Space-relative path; a canvas's folder) from each bot's recent calls
/// on the file's mission: bots still working there, and bots that stopped within [`LINGER`].
pub(crate) fn file_cursors(
    folder: &Path,
    space_id: &str,
    file: &str,
    calls: HashMap<String, Vec<ToolActivity>>,
    working: &[String],
    areas: &HashMap<String, String>,
    now: DateTime<Utc>,
) -> Vec<FileCursor> {
    let mut cursors: Vec<FileCursor> = Vec::new();
    for (bot, calls) in calls {
        let steps: Vec<CursorStep> = calls
            .iter()
            .map(|call| step(call, folder, space_id))
            .collect();
        let running = calls.iter().any(ToolActivity::running);
        let last = calls
            .iter()
            .filter_map(|c| c.finished_at.or(Some(c.started_at)))
            .max();
        let present = running || working.contains(&bot);
        if !present && last.is_none_or(|last| now - last > LINGER) {
            continue;
        }
        let doing = steps.iter().max_by_key(|s| s.seq).cloned();
        let at = steps
            .iter()
            .filter(|s| s.path.as_deref().is_some_and(|p| inside(file, p)))
            .max_by_key(|s| s.seq)
            .cloned();
        cursors.push(FileCursor {
            area: areas.get(&bot).cloned(),
            bot_id: bot,
            active: present,
            doing,
            at,
        });
    }
    for bot in working {
        if !cursors.iter().any(|c| &c.bot_id == bot) {
            cursors.push(FileCursor {
                bot_id: bot.clone(),
                active: true,
                doing: None,
                at: None,
                area: areas.get(bot).cloned(),
            });
        }
    }
    cursors.sort_by(|a, b| a.bot_id.cmp(&b.bot_id));
    cursors
}

/// `path` is `file` itself or inside it.
fn inside(file: &str, path: &str) -> bool {
    path == file
        || path
            .strip_prefix(file)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Millis, true)
}

/// A call as a cursor step: what it does and the Space-relative path it works on.
fn step(call: &ToolActivity, folder: &Path, space_id: &str) -> CursorStep {
    let path = |key: &str| {
        if folder.as_os_str().is_empty() {
            return None;
        }
        call.arg(key).and_then(|raw| relative(folder, raw))
    };
    let (action, path) = match call.tool.as_str() {
        "read" => (CursorAction::View, path("path")),
        "write" | "edit" => (CursorAction::Edit, path("path")),
        "glob" | "grep" => (CursorAction::Search, path("path")),
        "message_bot" => (CursorAction::Message, None),
        "group_chat" if call.arg("action") == Some("send_message") => (CursorAction::Message, None),
        "group_chat" => (CursorAction::Plan, None),
        "update_plan" => (CursorAction::Plan, None),
        "web_search" | "web_fetch" => (CursorAction::Research, None),
        "send_user" => (CursorAction::Reply, None),
        "request_user_input" => (CursorAction::Ask, None),
        "space" | "documents" | "canvas" | "music" => space_step(call, space_id),
        "video" => (
            match call.arg("action") {
                Some("retouch" | "cut") => CursorAction::Edit,
                Some("extract_audio" | "render") => CursorAction::Run,
                _ => CursorAction::View,
            },
            call.arg("path")
                .and_then(|raw| relative(Path::new(""), raw)),
        ),
        _ => (CursorAction::Other, None),
    };
    CursorStep {
        seq: call.seq,
        action,
        tool: call.tool.clone(),
        path,
        to: (action == CursorAction::Message)
            .then(|| call.arg("to").map(str::to_owned))
            .flatten(),
        running: call.running(),
        failed: call.failed,
        started_at: stamp(call.started_at),
        finished_at: call.finished_at.map(stamp),
    }
}

/// A `space` tool call; its paths count only when it names this Space.
fn space_step(call: &ToolActivity, space_id: &str) -> (CursorAction, Option<String>) {
    // Omitted or blank IDs default to My Space.
    let here = call
        .arg("space_id")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none_or(|id| id == space_id);
    let path = |raw: Option<&str>| {
        raw.filter(|_| here)
            .and_then(|raw| relative(Path::new(""), raw))
    };
    match call.arg("action").unwrap_or_default() {
        "read_file" | "view_page" | "enqueue_local_check" => {
            (CursorAction::View, path(call.arg("path")))
        }
        "write_file" | "edit_file" | "move_file" | "delete_file" => {
            (CursorAction::Edit, path(call.arg("path")))
        }
        "create_artifact" => (CursorAction::Create, path(call.arg("path"))),
        "copy_file" => (CursorAction::Create, path(call.arg("to"))),
        "create_folder" => (CursorAction::Create, path(created(call, None).as_deref())),
        "create_file" => {
            let kind = call
                .arg("kind")
                .and_then(|k| serde_json::from_value::<NewFileKind>(k.into()).ok());
            (CursorAction::Create, path(created(call, kind).as_deref()))
        }
        "list" | "search" | "list_spaces" => (CursorAction::Search, None),
        _ => (CursorAction::Other, None),
    }
}

/// The path a create call makes: its parent and name, with the kind's extension.
fn created(call: &ToolActivity, kind: Option<NewFileKind>) -> Option<String> {
    let name = call.arg("name")?;
    let name = kind.map_or_else(|| name.to_owned(), |kind| kinds::with_extension(name, kind));
    Some(
        match call
            .arg("parent")
            .map(|p| p.trim_matches('/'))
            .filter(|p| !p.is_empty())
        {
            Some(parent) => format!("{parent}/{name}"),
            None => name,
        },
    )
}

/// `raw` (relative to the Space folder, or absolute under it) as a clean `/`-separated relative
/// path; `None` outside the folder or with a `..` step.
fn relative(folder: &Path, raw: &str) -> Option<String> {
    let raw = Path::new(raw.trim());
    let rel = if raw.is_absolute() {
        raw.strip_prefix(folder).ok()?
    } else {
        raw
    };
    let mut parts = Vec::new();
    for part in rel.components() {
        match part {
            Component::Normal(name) => parts.push(name.to_string_lossy().into_owned()),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

#[cfg(test)]
#[path = "cursors_tests.rs"]
mod tests;
