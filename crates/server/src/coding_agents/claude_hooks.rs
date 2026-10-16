//! Per-invocation Claude Code hooks for semantic lifecycle observations.
use std::{
    fs::{self, File},
    io::Read,
    path::Path,
};

use rushdino_agent::coding_events::{CodingAgentEvent, CodingAgentEventKind, CodingAgentEventSink};
use rushdino_common::{AppError, Result};
use serde_json::{json, Value};
use tempfile::TempDir;

const MAX_HOOK_PAYLOAD_BYTES: usize = 32 * 1024;
const MAX_PENDING_HOOK_EVENTS: usize = 256;
const HOOK_TIMEOUT_SECONDS: u64 = 3;
const STANDARD_HOOK_NAMES: [&str; 4] = [
    "SubagentStart",
    "SubagentStop",
    "TaskCreated",
    "TaskCompleted",
];
const HOOK_COVERAGE_NAMES: [&str; 5] = [
    "SubagentStart",
    "SubagentStop",
    "TaskCreated",
    "TaskCompleted",
    "PostToolUse:TaskUpdate",
];

pub(super) struct HookSession {
    tempdir: TempDir,
    coverage_reported: bool,
}

impl HookSession {
    pub(super) fn new(cwd: &Path) -> Result<Self> {
        Self::new_in(cwd, &std::env::temp_dir())
    }

    fn new_in(cwd: &Path, temp_root: &Path) -> Result<Self> {
        if !cwd.is_dir() {
            return Err(AppError::Validation(
                "Claude hook observer requires a workspace directory".to_owned(),
            ));
        }
        let tempdir = tempfile::Builder::new()
            .prefix("rushdino-claude-hooks-")
            .tempdir_in(temp_root)?;
        if tempdir.path().to_str().is_none() {
            return Err(AppError::Agent(
                "Claude hook observer requires a UTF-8 temporary path".to_owned(),
            ));
        }
        Ok(Self {
            tempdir,
            coverage_reported: false,
        })
    }

    /// JSON settings passed to Claude with `--settings`; no user or project layer is edited.
    pub(super) fn settings_json(&self) -> Value {
        let command = self.capture_command();
        let mut hooks = serde_json::Map::new();
        let command_hook = || {
            json!({
                "type": "command",
                "command": command.clone(),
                "timeout": HOOK_TIMEOUT_SECONDS
            })
        };
        for hook_name in STANDARD_HOOK_NAMES {
            hooks.insert(hook_name.to_owned(), json!([{"hooks": [command_hook()]}]));
        }
        hooks.insert(
            "PostToolUse".to_owned(),
            json!([{"matcher": "TaskUpdate", "hooks": [command_hook()]}]),
        );
        json!({"hooks": hooks})
    }

    /// Consumes complete hook records and reports only allowlisted metadata.
    pub(super) fn drain(&mut self, sink: &dyn CodingAgentEventSink) {
        if !self.coverage_reported {
            sink.record(coverage_event(json!({
                "observer": "claude-hook",
                "state": "configured_unverified",
                "events": HOOK_COVERAGE_NAMES,
                "limitations": [
                    "managed_policy_may_suppress_hooks",
                    "hook_delivery_is_best_effort"
                ]
            })));
            self.coverage_reported = true;
        }

        let Some(entries) = read_slot_entries(self.tempdir.path()) else {
            sink.record(coverage_event(json!({
                "observer": "claude-hook",
                "state": "partial",
                "reason": "spool_unavailable"
            })));
            return;
        };
        for entry in entries {
            let slot_path = entry.path();
            let payload_path = slot_path.join("event");
            let complete = fs::symlink_metadata(&payload_path)
                .is_ok_and(|metadata| metadata.file_type().is_file());
            if !complete {
                continue;
            }
            match read_bounded(&payload_path) {
                Ok(payload) if payload.len() <= MAX_HOOK_PAYLOAD_BYTES => {
                    match serde_json::from_slice::<Value>(&payload) {
                        Ok(value) => match normalize_event(&value) {
                            Some(events) => events.into_iter().for_each(|event| sink.record(event)),
                            None => sink.record(coverage_event(json!({
                                "observer": "claude-hook",
                                "state": "partial",
                                "reason": "unsupported_or_incomplete_event"
                            }))),
                        },
                        Err(_) => sink.record(coverage_event(json!({
                            "observer": "claude-hook",
                            "state": "partial",
                            "reason": "malformed_event"
                        }))),
                    }
                }
                Ok(_) => sink.record(coverage_event(json!({
                    "observer": "claude-hook",
                    "state": "partial",
                    "reason": "oversized_event"
                }))),
                Err(_) => sink.record(coverage_event(json!({
                    "observer": "claude-hook",
                    "state": "partial",
                    "reason": "unreadable_event"
                }))),
            }
            let _ = fs::remove_dir_all(slot_path);
        }

        let overflow = self.tempdir.path().join("overflow");
        if overflow.is_dir() {
            let _ = fs::remove_dir_all(overflow);
            sink.record(coverage_event(json!({
                "observer": "claude-hook",
                "state": "partial",
                "reason": "spool_capacity_reached"
            })));
        }
    }

    fn capture_command(&self) -> String {
        let directory = shell_quote(
            self.tempdir
                .path()
                .to_str()
                .expect("validated UTF-8 temporary directory"),
        );
        let script = format!(
            r#"set -eu
directory={directory}
slot=0
while [ "$slot" -lt {max_events} ]; do
    slot_dir="$directory/slot-$slot"
    if /bin/mkdir "$slot_dir" 2>/dev/null; then
        break
    fi
    slot=$((slot + 1))
done
if [ "$slot" -ge {max_events} ]; then
    /bin/mkdir "$directory/overflow" 2>/dev/null || :
    /bin/cat >/dev/null
    exit 0
fi
tmp=$(/usr/bin/mktemp "$slot_dir/payload.XXXXXXXX") || {{ /bin/rmdir "$slot_dir"; /bin/cat >/dev/null; exit 0; }}
trap '/bin/rm -f "$tmp"; /bin/rmdir "$slot_dir" 2>/dev/null || :' EXIT HUP INT TERM
/usr/bin/head -c {read_limit} > "$tmp" || exit 0
/bin/cat >/dev/null
/bin/mv "$tmp" "$slot_dir/event"
trap - EXIT HUP INT TERM
exit 0"#,
            max_events = MAX_PENDING_HOOK_EVENTS,
            read_limit = MAX_HOOK_PAYLOAD_BYTES + 1,
        );
        format!("/bin/sh -c {}", shell_quote(&script))
    }
}

fn read_slot_entries(directory: &Path) -> Option<Vec<fs::DirEntry>> {
    let mut slots = fs::read_dir(directory)
        .ok()?
        .filter_map(std::result::Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.starts_with("slot-"))
                && entry.file_type().is_ok_and(|kind| kind.is_dir())
        })
        .collect::<Vec<_>>();
    slots.sort_by_key(|entry| entry.file_name());
    Some(slots)
}

fn read_bounded(path: &Path) -> std::io::Result<Vec<u8>> {
    let file = File::open(path)?;
    let mut bytes = Vec::with_capacity(MAX_HOOK_PAYLOAD_BYTES + 1);
    file.take((MAX_HOOK_PAYLOAD_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn normalize_event(value: &Value) -> Option<Vec<CodingAgentEvent>> {
    let event_name = value["hook_event_name"].as_str()?;
    let session_id = bounded_metadata(value["session_id"].as_str()?, 256)?;
    let events = match event_name {
        "SubagentStart" | "SubagentStop" => {
            let agent_id = bounded_metadata(value["agent_id"].as_str()?, 256)?;
            let agent_type = bounded_metadata(value["agent_type"].as_str()?, 128)?;
            vec![CodingAgentEvent {
                kind: CodingAgentEventKind::WorkItem,
                session_id: Some(session_id),
                name: Some(agent_type.clone()),
                detail: Some(
                    json!({
                        "observer": "claude-hook",
                        "event": event_name,
                        "agentId": agent_id,
                        "agentType": agent_type
                    })
                    .to_string(),
                ),
                ..CodingAgentEvent::default()
            }]
        }
        "TaskCreated" | "TaskCompleted" => {
            let task_id = bounded_metadata(value["task_id"].as_str()?, 256)?;
            vec![CodingAgentEvent {
                kind: CodingAgentEventKind::WorkItem,
                session_id: Some(session_id),
                name: Some("task".to_owned()),
                detail: Some(
                    json!({
                        "observer": "claude-hook",
                        "event": event_name,
                        "taskId": task_id
                    })
                    .to_string(),
                ),
                ..CodingAgentEvent::default()
            }]
        }
        "PostToolUse" if value["tool_name"].as_str() == Some("TaskUpdate") => {
            normalize_task_update(value, session_id)?
        }
        _ => return None,
    };
    Some(events)
}

fn normalize_task_update(value: &Value, session_id: String) -> Option<Vec<CodingAgentEvent>> {
    let tool_use_id = bounded_metadata(value["tool_use_id"].as_str()?, 256)?;
    let input = value["tool_input"].as_object()?;
    let task_id = bounded_metadata(input.get("taskId")?.as_str()?, 256)?;
    let status = match input.get("status") {
        Some(value) => Some(bounded_metadata(value.as_str()?, 64)?),
        None => None,
    };
    let blocked_by = relation_ids(input.get("addBlockedBy"))?;
    let blocks = relation_ids(input.get("addBlocks"))?;

    let mut events = vec![task_update_event(
        &session_id,
        json!({
            "observer": "claude-hook",
            "event": "TaskUpdate",
            "taskId": task_id.clone(),
            "toolUseId": tool_use_id.clone(),
            "status": status.clone()
        }),
    )];
    for (input_relation, ids) in [("addBlockedBy", blocked_by), ("addBlocks", blocks)] {
        for related_id in ids {
            let (from_task_id, to_task_id) = if input_relation == "addBlockedBy" {
                (task_id.as_str(), related_id.as_str())
            } else {
                (related_id.as_str(), task_id.as_str())
            };
            events.push(task_update_event(
                &session_id,
                json!({
                    "observer": "claude-hook",
                    "event": "TaskUpdate",
                    "relation": "reported_depends_on",
                    "reportedField": input_relation,
                    "fromTaskId": from_task_id,
                    "toTaskId": to_task_id,
                    "toolUseId": tool_use_id.clone(),
                    "status": status.clone()
                }),
            ));
        }
    }
    Some(events)
}

fn relation_ids(value: Option<&Value>) -> Option<Vec<String>> {
    let Some(value) = value else {
        return Some(Vec::new());
    };
    let values = value.as_array()?;
    if values.len() > 64 {
        return None;
    }
    values
        .iter()
        .map(|value| bounded_metadata(value.as_str()?, 256))
        .collect()
}

fn task_update_event(session_id: &str, detail: Value) -> CodingAgentEvent {
    CodingAgentEvent {
        kind: CodingAgentEventKind::WorkItem,
        session_id: Some(session_id.to_owned()),
        name: Some("task".to_owned()),
        detail: Some(detail.to_string()),
        ..CodingAgentEvent::default()
    }
}

fn bounded_metadata(value: &str, max_bytes: usize) -> Option<String> {
    (!value.is_empty() && value.len() <= max_bytes && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn coverage_event(detail: Value) -> CodingAgentEvent {
    let mut detail = detail;
    if let Value::Object(fields) = &mut detail {
        fields
            .entry("observer")
            .or_insert_with(|| Value::String("claude-hook".to_owned()));
    }
    CodingAgentEvent {
        kind: CodingAgentEventKind::Coverage,
        detail: Some(detail.to_string()),
        ..CodingAgentEvent::default()
    }
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(test)]
#[path = "claude_hooks_tests.rs"]
mod tests;
