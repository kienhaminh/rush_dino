//! Built-in `routine` tool letting bots list, create, update, delete, and inspect scheduled routines.
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use crate::{
    constants::ROUTINE_RUNS_DEFAULT_LIMIT,
    react_loop::ToolOutput,
    routine::{NewRoutine, RoutineSchedule, RoutineStore, RoutineUpdate},
    tool_registry::Tool,
};

pub struct RoutineTool {
    store: RoutineStore,
    default_bot_id: String,
}

impl RoutineTool {
    pub fn new(store: RoutineStore, default_bot_id: impl Into<String>) -> Self {
        Self {
            store,
            default_bot_id: default_bot_id.into(),
        }
    }
}

#[async_trait]
impl Tool for RoutineTool {
    fn name(&self) -> &'static str {
        "routine"
    }

    fn description(&self) -> &'static str {
        "Manage scheduled recurring or one-shot background routines for this bot (list, get, create, update, delete, runs)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["list", "get", "create", "update", "delete", "runs"]
                },
                "id": { "type": "string", "description": "Routine ID (for get, update, delete, runs)." },
                "bot_id": { "type": "string", "description": "Owner bot ID (defaults to current bot)." },
                "name": { "type": "string", "description": "Short routine name." },
                "prompt": { "type": "string", "description": "Instructions executed when the routine fires." },
                "schedule_kind": { "type": "string", "enum": ["once", "interval", "cron"] },
                "run_at": { "type": "string", "description": "RFC3339 timestamp for schedule_kind='once'." },
                "after_secs": { "type": "integer", "description": "Delay in seconds from now for schedule_kind='once' (60..=2592000)." },
                "interval_secs": { "type": "integer", "description": "Interval in seconds for schedule_kind='interval' (>= 900)." },
                "cron_expr": { "type": "string", "description": "5-field cron expression ('min hour dom month dow') at least 15 minutes apart." },
                "timezone": { "type": "string", "enum": ["local", "utc"] },
                "quiet_if_empty": { "type": "boolean", "description": "Skip messaging chat when nothing new needs attention." },
                "enabled": { "type": "boolean" },
                "limit": { "type": "integer", "description": "Max run records to return for action='runs'." }
            },
            "required": ["action"]
        })
    }

    async fn execute(&self, args: Value) -> ToolOutput {
        let Some(action) = args.get("action").and_then(Value::as_str) else {
            return ToolOutput::err("missing required field 'action'");
        };
        let now = Utc::now();

        match action {
            "list" => {
                let bot_id = args
                    .get("bot_id")
                    .and_then(Value::as_str)
                    .or(Some(self.default_bot_id.as_str()));
                match self.store.list(bot_id).await {
                    Ok(items) => ok_json(&json!({ "items": items })),
                    Err(err) => ToolOutput::err(err.to_string()),
                }
            }
            "get" => {
                let Some(id) = args.get("id").and_then(Value::as_str) else {
                    return ToolOutput::err("missing required field 'id'");
                };
                match self.store.get(id).await {
                    Ok(Some(item)) => ok_json(&item),
                    Ok(None) => ToolOutput::err(format!("routine '{id}' not found")),
                    Err(err) => ToolOutput::err(err.to_string()),
                }
            }
            "create" => {
                let Some(name) = args.get("name").and_then(Value::as_str) else {
                    return ToolOutput::err("missing required field 'name'");
                };
                let Some(prompt) = args.get("prompt").and_then(Value::as_str) else {
                    return ToolOutput::err("missing required field 'prompt'");
                };
                let schedule = match parse_schedule_args(&args, now) {
                    Ok(Some(s)) => s,
                    Ok(None) => {
                        return ToolOutput::err(
                            "missing schedule_kind ('once', 'interval', or 'cron')",
                        );
                    }
                    Err(msg) => return ToolOutput::err(msg),
                };
                let bot_id = args
                    .get("bot_id")
                    .and_then(Value::as_str)
                    .unwrap_or(&self.default_bot_id)
                    .to_owned();
                let quiet_if_empty = args
                    .get("quiet_if_empty")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let enabled = args.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                match self
                    .store
                    .create(
                        NewRoutine {
                            bot_id,
                            name: name.to_owned(),
                            prompt: prompt.to_owned(),
                            schedule,
                            quiet_if_empty,
                            enabled,
                        },
                        now,
                    )
                    .await
                {
                    Ok(item) => ok_json(&item),
                    Err(err) => ToolOutput::err(err.to_string()),
                }
            }
            "update" => {
                let Some(id) = args.get("id").and_then(Value::as_str) else {
                    return ToolOutput::err("missing required field 'id'");
                };
                let schedule = match parse_schedule_args(&args, now) {
                    Ok(s) => s,
                    Err(msg) => return ToolOutput::err(msg),
                };
                let patch = RoutineUpdate {
                    name: args
                        .get("name")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                    prompt: args
                        .get("prompt")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                    schedule,
                    quiet_if_empty: args.get("quiet_if_empty").and_then(Value::as_bool),
                    enabled: args.get("enabled").and_then(Value::as_bool),
                };
                match self.store.update(id, patch, now).await {
                    Ok(item) => ok_json(&item),
                    Err(err) => ToolOutput::err(err.to_string()),
                }
            }
            "delete" => {
                let Some(id) = args.get("id").and_then(Value::as_str) else {
                    return ToolOutput::err("missing required field 'id'");
                };
                match self.store.delete(id).await {
                    Ok(true) => ok_json(&json!({ "deleted": id })),
                    Ok(false) => ToolOutput::err(format!("routine '{id}' not found")),
                    Err(err) => ToolOutput::err(err.to_string()),
                }
            }
            "runs" => {
                let Some(id) = args.get("id").and_then(Value::as_str) else {
                    return ToolOutput::err("missing required field 'id'");
                };
                let limit = args
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(ROUTINE_RUNS_DEFAULT_LIMIT);
                match self.store.list_runs(id, limit).await {
                    Ok(items) => ok_json(&json!({ "items": items })),
                    Err(err) => ToolOutput::err(err.to_string()),
                }
            }
            other => ToolOutput::err(format!("unknown routine action '{other}'")),
        }
    }
}

fn parse_schedule_args(
    args: &Value,
    now: DateTime<Utc>,
) -> Result<Option<RoutineSchedule>, String> {
    let Some(kind) = args.get("schedule_kind").and_then(Value::as_str) else {
        return Ok(None);
    };
    RoutineSchedule::from_parts(
        kind,
        args.get("run_at").and_then(Value::as_str),
        args.get("after_secs").and_then(Value::as_i64),
        args.get("interval_secs").and_then(Value::as_u64),
        args.get("cron_expr").and_then(Value::as_str),
        args.get("timezone").and_then(Value::as_str),
        now,
    )
    .map(Some)
    .map_err(|err| err.to_string())
}

fn ok_json<T: serde::Serialize>(val: &T) -> ToolOutput {
    match serde_json::to_string(val) {
        Ok(s) => ToolOutput::ok(s),
        Err(err) => ToolOutput::err(err.to_string()),
    }
}
