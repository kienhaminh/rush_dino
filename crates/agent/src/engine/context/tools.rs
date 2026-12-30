//! Assemble the model's tool context once per run, before budgeting or discovery.
//! Dispatch and action review still check calls independently of this menu.
use std::collections::HashMap;

use crate::{
    runtime_context::RunTrigger,
    tasks::media,
    tool_catalog as catalog,
    tool_contract::ToolContext,
    tool_registry::{unavailable_in_space, SessionToolContext, ToolRegistry},
    tool_search::TurnTools,
};
use rushdino_providers::types::ToolDefinition;
use serde_json::{json, Value};

fn paired_operator_dm(ctx: &ToolContext) -> bool {
    ctx.operator_chat_id
        .as_deref()
        .is_some_and(|id| crate::operator_chat::is_dm(&ctx.actor_id, id))
}

/// The CLI bridge and external audiences need fixed menus. Search can only
/// append definitions from the same filtered snapshot as the initial request.
pub(crate) async fn prepare(
    session: &mut SessionToolContext,
    ctx: &ToolContext,
    registry: &ToolRegistry,
    allow_search: bool,
) -> TurnTools {
    let channel = crate::channel_turn::channel_of_context(ctx);
    let card = ctx.telegram_card_dm_id.is_some();
    let outside = channel.is_some() || card;
    let group_operator = match channel.as_deref() {
        Some(id) if !card && ctx.channel_group => {
            crate::action_origin::channel_request_is_from_operator(ctx, id).await
        }
        _ => false,
    };
    if outside {
        session
            .retain_tools(|tool| crate::action_review::visible_outside(tool, group_operator, card));
    }
    let mut offered = definitions(session, ctx, outside, group_operator);
    let search = catalog::TOOL_SEARCH.name;
    if !allow_search
        || !session.is_workspace_catalog()
        || outside
        || registry.is_disabled(search)
        || registry.get(search).is_some()
    {
        // Video is only loaded by an explicit search.
        offered.retain(|def| def.name != "video");
        return TurnTools::fixed(offered);
    }
    let group = ctx
        .conversation_id
        .as_deref()
        .is_some_and(|id| crate::groups::wakes::group_of_conversation(id).is_some());
    let paired_dm = ctx.delegation_depth == 0 && paired_operator_dm(ctx);
    TurnTools::new(offered, registry, |name| match name {
        // Skill instructions may reference additional files read by path.
        "read" | "bash" | "update_plan" | "skills" => true,
        "send_user" => ctx.desktop_turn || paired_dm,
        "group_chat" => group,
        "tasks" | "manage_bots" => ctx.is_task(),
        "space" => ctx.is_desktop_space() || ctx.trigger == RunTrigger::TaskCoordinator,
        // The Telegram memory receipt check can retry a skipped write immediately.
        "memory" => paired_dm,
        _ => false,
    })
}

/// Preview in a direct desktop chat, without registering a search tool.
pub(crate) fn preview(session: &SessionToolContext, ctx: &ToolContext) -> Vec<ToolDefinition> {
    let outside =
        ctx.telegram_card_dm_id.is_some() || crate::channel_turn::channel_of_context(ctx).is_some();
    definitions(session, ctx, outside, false)
}

fn definitions(
    session: &SessionToolContext,
    ctx: &ToolContext,
    outside: bool,
    group_operator: bool,
) -> Vec<ToolDefinition> {
    let mut by_name = HashMap::new();
    for tool in session.visible_tools() {
        by_name.entry(tool.name()).or_insert(tool.as_ref());
    }
    let mut defs = session.active_definitions();
    defs.retain_mut(|def| {
        if let Some(&tool) = by_name.get(def.name.as_str()) {
            if !tool.offered(ctx) || unavailable_in_space(&ctx.space_binding, tool.name()) {
                return false;
            }
            // Outside chats omit private guides except Git safeguards for an operator's shell.
            let show_guide = !outside || (group_operator && tool.name() == "bash");
            if show_guide {
                if let Some(guide) = tool.prompt_guide() {
                    def.description.push('\n');
                    def.description.push_str(guide);
                }
            }
        }
        narrow_schema(def, ctx, outside, group_operator);
        true
    });
    defs
}

pub(crate) fn narrow_schema(
    def: &mut ToolDefinition,
    ctx: &ToolContext,
    outside: bool,
    group_operator: bool,
) {
    match def.name.as_str() {
        "tasks" => tasks(def, ctx.trigger),
        "manage_bots" if !crate::tools::manage_bots::offers_roster(ctx) => {
            restrict(def, &["action", "query", "offset"], &["search"]);
            describe(def, catalog::MANAGE_BOTS_SEARCH);
        }
        "manage_bots" if !crate::team_ops::is_operator_turn(ctx) => {
            if crate::tools::manage_bots::offers_search(ctx) {
                restrict(
                    def,
                    &["action", "bot_id", "query", "offset"],
                    &["list", "get", "search"],
                );
            } else {
                restrict(def, &["action", "bot_id"], &["list", "get"]);
            }
            if let Some(id) = def
                .parameters
                .pointer_mut("/properties/bot_id")
                .and_then(Value::as_object_mut)
            {
                id.remove("minLength");
            }
            describe(def, catalog::MANAGE_BOTS_ROSTER);
        }
        "read" if outside && !group_operator => {
            retain_fields(
                def,
                &[
                    "path",
                    "offset",
                    "length",
                    "page",
                    "frame_sec",
                    "frame_times",
                    "raw",
                ],
            );
            describe(def, catalog::READ_CHANNEL);
        }
        "history" if outside => {
            restrict(
                def,
                &["action", "query", "before_message_id", "message_id"],
                &["channel"],
            );
            describe(def, catalog::HISTORY_CHANNEL);
        }
        "history" => {
            retain_actions(def, &["search", "get", "read", "inbox"]);
            if let Some(fields) = def.parameters["properties"].as_object_mut() {
                fields.remove("before_message_id");
            }
        }
        "memory" if outside => channel_memory(def),
        "bash" if ctx.is_desktop_space() => {
            retain_fields(def, &["command", "cwd", "timeout_seconds"]);
            describe(def, catalog::BASH_FILE_CHAT);
        }
        "video" if ctx.is_task() => {
            restrict(
                def,
                &[
                    "action",
                    "path",
                    "at",
                    "frames",
                    "from",
                    "to",
                    "language",
                    "observations",
                    "operation_id",
                ],
                media::VIDEO,
            );
            describe(def, catalog::VIDEO_TASK);
        }
        "space" if ctx.trigger == RunTrigger::TaskCoordinator => {
            restrict(def, &["action", "path", "content"], &["create_artifact"]);
            def.parameters["required"] = json!(["action", "path", "content"]);
            describe(def, catalog::SPACE_COORDINATOR);
        }
        "documents" | "canvas" | "music" if ctx.is_task() => {
            restrict(
                def,
                &[
                    "action",
                    "path",
                    "offset",
                    "limit",
                    "page",
                    "operation_id",
                    "wait_ms",
                ],
                media::REFERENCE,
            );
            def.description =
                "Read an assigned file or check its read job by exact path.".to_owned();
        }
        "space" if ctx.is_task() => {
            restrict(
                def,
                &[
                    "action",
                    "path",
                    "offset",
                    "limit",
                    "page",
                    "operation_id",
                    "wait_ms",
                    "file_id",
                    "region_id",
                    "region_hash",
                    "base_revision",
                    "edits",
                    "content",
                ],
                media::SPACE,
            );
            describe(def, catalog::SPACE_TASK);
        }
        "send_user"
            if !crate::channel_turn::serves_telegram(ctx)
                && !crate::user_input::supports_user_input(ctx) =>
        {
            if let Some(fields) = def.parameters["properties"].as_object_mut() {
                fields.remove("choices");
            }
        }
        "channel_send" => channel_send(def, ctx, outside, group_operator),
        "send_user" if crate::channel_turn::serves_telegram(ctx) => {
            retain_fields(def, &["text", "final"]);
            def.parameters["required"] = json!(["text"]);
            if let Some(text) = def.parameters["properties"].get_mut("text") {
                text["minLength"] = json!(1);
            }
        }
        _ => {}
    }
}

fn tasks(def: &mut ToolDefinition, trigger: RunTrigger) {
    match trigger {
        RunTrigger::TaskCoordinator => {
            restrict(
                def,
                &["action", "task_id", "revision", "offset"],
                &["read_result"],
            );
            def.parameters["required"] = json!(["action", "task_id", "revision"]);
            describe(def, catalog::TASKS_COORDINATOR);
        }
        RunTrigger::Task => {
            restrict(
                def,
                &[
                    "action",
                    "task_id",
                    "revision",
                    "offset",
                    "artifacts",
                    "depends_on",
                    "reference_ids",
                    "acceptance",
                    "objective_key",
                    "title",
                    "files",
                    "text",
                    "bot_id",
                    "timestamp",
                ],
                &[
                    "list",
                    "child",
                    "ask",
                    "wait_until",
                    "wait_for",
                    "pause",
                    "read_result",
                ],
            );
            describe(def, catalog::TASKS_WORKER);
        }
        _ => {
            retain_actions(
                def,
                &[
                    "create",
                    "list",
                    "cancel",
                    "revise",
                    "reassign",
                    "resume",
                    "activate",
                    "mark_done",
                ],
            );
        }
    }
}

fn channel_memory(def: &mut ToolDefinition) {
    restrict(
        def,
        &[
            "action",
            "query",
            "id",
            "kind",
            "content",
            "source_message_id",
        ],
        &["search", "save", "update", "forget"],
    );
    // Channel notes reject null and have different kinds and length limits.
    if let Some(fields) = def.parameters["properties"].as_object_mut() {
        for (name, field) in fields {
            if name == "action" {
                continue;
            }
            *field = json!({"type":"string"});
            match name.as_str() {
                "kind" => {
                    field["enum"] = json!([
                        "about",
                        "decided",
                        "instruction",
                        "open",
                        "lesson",
                        "headline"
                    ])
                }
                "content" => field["maxLength"] = json!(300),
                _ => {}
            }
        }
    }
    describe(def, catalog::MEMORY_OUTSIDE);
}

fn channel_send(def: &mut ToolDefinition, ctx: &ToolContext, outside: bool, group_operator: bool) {
    let direct = ctx.telegram_card_dm_id.is_none() && ctx.delegation_depth == 0;
    let receipt = direct && ctx.channel_receipt_id.is_some();
    let delivery = direct && (outside || paired_operator_dm(ctx));
    if let Some(fields) = def.parameters["properties"].as_object_mut() {
        fields.retain(|name, _| match name.as_str() {
            "list_channels" | "channel_id" => !outside,
            "pin_message_id" | "unpin_message_id" => group_operator,
            "poll_options" | "react_emoji" => receipt && ctx.channel_group,
            "next_bot_id" => receipt && outside,
            "deliver_now" | "reply_to_message_id" | "edit_message_id" => delivery,
            "text" | "caption" | "media" | "buttons" => true,
            _ => false,
        });
    }
}

fn restrict(def: &mut ToolDefinition, fields: &[&str], actions: &[&str]) {
    retain_fields(def, fields);
    retain_actions(def, actions);
}

fn retain_fields(def: &mut ToolDefinition, allowed: &[&str]) {
    if let Some(fields) = def.parameters["properties"].as_object_mut() {
        fields.retain(|key, _| allowed.contains(&key.as_str()));
    }
    if let Some(required) = def
        .parameters
        .get_mut("required")
        .and_then(Value::as_array_mut)
    {
        required.retain(|key| key.as_str().is_some_and(|k| allowed.contains(&k)));
    }
}

fn retain_actions(def: &mut ToolDefinition, allowed: &[&str]) {
    let Some(action) = def.parameters["properties"].get_mut("action") else {
        return;
    };
    if let Some(values) = action.get_mut("enum").and_then(Value::as_array_mut) {
        values.retain(|v| v.as_str().is_some_and(|key| allowed.contains(&key)));
    }
    if let Some(options) = action.get_mut("oneOf").and_then(Value::as_array_mut) {
        options.retain(|v| {
            v["const"]
                .as_str()
                .is_some_and(|key| allowed.contains(&key))
        });
    }
}

fn describe(def: &mut ToolDefinition, wording: catalog::ContextWording) {
    def.description = wording.description.into();
    if wording.fields.is_empty() && wording.actions.is_empty() {
        return;
    }
    let props = &mut def.parameters["properties"];
    for &(key, description) in wording.fields {
        if let Some(field) = props.get_mut(key) {
            field["description"] = Value::from(description);
        }
    }
    if let Some(options) = props
        .pointer_mut("/action/oneOf")
        .and_then(Value::as_array_mut)
    {
        for option in options {
            if let Some((_, text)) = wording
                .actions
                .iter()
                .find(|(name, _)| option["const"] == *name)
            {
                option["description"] = Value::from(*text);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn projected<T: crate::TypedTool>(trigger: RunTrigger, outside: bool) -> Value {
        let mut def = ToolDefinition {
            name: T::SPEC.name.into(),
            description: T::SPEC.description.into(),
            parameters: catalog::parameters::<T>(),
        };
        let ctx = ToolContext {
            trigger,
            ..Default::default()
        };
        narrow_schema(&mut def, &ctx, outside, false);
        def.parameters
    }

    #[test]
    fn yaml_matches_tool_arguments_for_roles() {
        use crate::tools::{manage_bots::ManageBotsTool, memory::MemoryTool, tasks::TasksTool};
        let roster = projected::<ManageBotsTool>(RunTrigger::Internal, false);
        let fields = roster["properties"].as_object().unwrap();
        assert_eq!(fields.len(), 2);
        assert!(fields.contains_key("bot_id"));
        let actions = fields["action"]["oneOf"].as_array().unwrap();
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0]["const"], "list");
        assert_eq!(actions[1]["const"], "get");
        assert!(actions[1]["description"]
            .as_str()
            .unwrap()
            .contains("assigned skill names"));
        assert!(fields["action"].get("enum").is_none());

        let memory = projected::<MemoryTool>(RunTrigger::ChannelMessage, true);
        assert_eq!(memory["properties"]["content"]["maxLength"], 300);
        assert_eq!(
            memory["properties"]["action"]["enum"],
            json!(["search", "save", "update", "forget"])
        );
        assert!(memory["properties"].get("scope").is_none());
        assert_eq!(memory["properties"]["content"]["type"], "string");
        assert!(memory["properties"]["content"].get("description").is_none());
        assert!(memory["properties"]["action"].get("oneOf").is_none());

        let worker = projected::<TasksTool>(RunTrigger::Task, false);
        assert_eq!(worker["required"], json!(["action"]));
        assert_eq!(worker["properties"]["offset"]["format"], "int64");
        assert!(worker["properties"].get("user_delivery").is_none());
    }

    #[test]
    fn coordinator_projection_does_not_mutate_the_worker_or_operator_schema() {
        use crate::tools::tasks::TasksTool;
        let original = catalog::parameters::<TasksTool>();
        let coordinator = projected::<TasksTool>(RunTrigger::TaskCoordinator, false);
        assert_eq!(
            coordinator["required"],
            json!(["action", "task_id", "revision"])
        );
        assert_eq!(
            coordinator["properties"]["action"]["enum"],
            json!(["read_result"])
        );
        assert_eq!(coordinator["properties"].as_object().unwrap().len(), 4);
        assert_eq!(
            coordinator["properties"]["offset"]["description"],
            "Character offset for read_result."
        );
        let worker = projected::<TasksTool>(RunTrigger::Task, false);
        assert_eq!(
            worker["properties"]["acceptance"],
            original["properties"]["acceptance"]
        );
        assert_ne!(worker["properties"]["text"], original["properties"]["text"]);
        assert_eq!(catalog::parameters::<TasksTool>(), original);
    }

    #[test]
    fn channel_receipts_and_delegation_restrict_delivery_independently_of_pinning() {
        let fields = |group_operator, delegation_depth, receipt: Option<&str>| {
            let mut def = ToolDefinition {
                name: "channel_send".into(),
                description: String::new(),
                parameters: json!({"properties":{
                    "text":{}, "unknown_future_field":{}, "channel_id":{}, "list_channels":{}, "pin_message_id":{},
                    "unpin_message_id":{}, "poll_options":{}, "react_emoji":{},
                    "next_bot_id":{}, "reply_to_message_id":{}, "deliver_now":{}, "edit_message_id":{}
                }}),
            };
            let ctx = ToolContext {
                channel_group: true,
                channel_receipt_id: receipt.map(str::to_owned),
                delegation_depth,
                ..Default::default()
            };
            narrow_schema(&mut def, &ctx, true, group_operator);
            def.parameters["properties"].take()
        };
        assert_eq!(fields(false, 1, Some("r")), json!({"text":{}}));
        assert_eq!(
            fields(true, 1, Some("r")),
            json!({"text":{},"pin_message_id":{},"unpin_message_id":{}})
        );
        assert_eq!(
            fields(false, 0, None),
            json!({"text":{},"reply_to_message_id":{},"deliver_now":{},"edit_message_id":{}})
        );
        let direct = fields(false, 0, Some("r"));
        for key in ["next_bot_id", "poll_options", "react_emoji"] {
            assert!(direct.get(key).is_some());
        }
        assert!(direct.get("channel_id").is_none());
    }
}
