//! Permissions and receipts shared by device-backed file tools. A linked folder
//! grant is independent of whether the operator displays the Space browser.
use crate::spaces::{require_personal, PERSONAL_SPACE_ID};
use rushdino_agent::{caller::TurnAuthority, channel_turn::channel_of_context, ToolContext};
use rushdino_common::{AppError, Result};
use rushdino_widgets::links::space_file_link;
use serde_json::{json, Value};

pub(crate) fn space_for_turn(ctx: &ToolContext, space_id: Option<String>) -> Result<String> {
    check_access(ctx)?;
    if let Some(id) = space_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        require_personal(id)?;
    }
    Ok(PERSONAL_SPACE_ID.into())
}

pub(crate) fn check_turn_may_read(ctx: &ToolContext, space_id: &str) -> Result<()> {
    require_personal(space_id)?;
    check_access(ctx)?;
    if is_trigger_turn(ctx) {
        return Err(AppError::forbidden(
            "trigger_turn_space_forbidden",
            "a trigger-woken turn cannot read My Space",
        ));
    }
    Ok(())
}

pub(crate) fn check_turn_may_change(ctx: &ToolContext, space_id: &str) -> Result<()> {
    if ctx.turn == TurnAuthority::Background {
        return Err(AppError::forbidden(
            "background_turn_read_only",
            "a background session cannot change Space files",
        ));
    }
    require_personal(space_id)?;
    check_access(ctx)?;
    if is_trigger_turn(ctx) {
        return Err(AppError::forbidden(
            "trigger_turn_space_forbidden",
            "a trigger-woken turn cannot change My Space",
        ));
    }
    Ok(())
}
fn is_trigger_sender(source: &str) -> bool {
    source
        .strip_prefix("trigger:")
        .is_some_and(|id| !id.is_empty())
}

fn is_trigger_conversation(conversation: &str) -> bool {
    let origin = match conversation.strip_prefix("inbox-") {
        Some(lane) => lane.split_once('@').map_or("", |(_, origin)| origin),
        None => conversation,
    };
    origin
        .strip_prefix("trigger-")
        .is_some_and(|id| !id.is_empty())
}

fn is_trigger_turn(ctx: &ToolContext) -> bool {
    ctx.source_reads
        .outside()
        .iter()
        .any(|s| is_trigger_sender(s))
        || ctx
            .conversation_id
            .as_deref()
            .is_some_and(is_trigger_conversation)
}

pub(crate) fn check_access(ctx: &ToolContext) -> Result<()> {
    if channel_of_context(ctx).is_some()
        || ctx.telegram_card_dm_id.is_some()
        || ctx.channel_receipt_id.is_some()
        || ctx.channel_group
    {
        return Err(AppError::forbidden(
            "channel_turn_forbidden",
            "a turn from an outside channel cannot use My Space",
        ));
    }
    match ctx.space_binding {
        rushdino_agent::SpaceBinding::LegacyPinnedFolder { .. } => {
            return Err(AppError::forbidden(
                "outside_turn_space",
                "server folders cannot access My Space",
            ));
        }
        rushdino_agent::SpaceBinding::DesktopSpace { .. } | rushdino_agent::SpaceBinding::None => {}
    }
    Ok(())
}

pub(crate) fn reaches_spaces(ctx: &ToolContext) -> bool {
    check_access(ctx).is_ok()
}

pub(crate) fn attach_space_link(space_id: &str, job: &mut Value, include_link: bool) {
    job["spaceId"] = json!(space_id);
    // Bots took it for the operation_id, which every action asks for.
    if let Some(job) = job.as_object_mut() {
        job.remove("id");
    }
    if !include_link {
        return;
    }
    let is_done = job["state"] == "completed" && job["result"] != "failed";
    if !is_done || matches!(job["result"].as_str(), Some("changed" | "unavailable")) {
        return;
    }
    let job_path = match job["kind"].as_str() {
        // What there is to open is what was made of it, or nothing any more.
        Some("trash") if is_done => None,
        Some("move" | "copy") if is_done => job["result"].as_str(),
        _ => job["path"].as_str(),
    };
    let job_path = job_path.map(str::to_owned);
    if let Some(path) = job_path.as_deref().filter(|p| !p.is_empty()) {
        job["link"] = json!(space_file_link(space_id, path));
    }
    if job["state"].as_str() == Some("completed") {
        let kind = job["kind"].as_str();
        if let Some(result) = job["result"].as_str().filter(|p| !p.is_empty()) {
            let is_render_output = matches!(kind, Some("render" | "extract"))
                && !matches!(result, "available" | "failed" | "changed" | "unavailable");
            let is_create_output =
                kind == Some("create") && result != "failed" && Some(result) != job_path.as_deref();
            if is_render_output || is_create_output {
                job["resultLink"] = json!(space_file_link(space_id, result));
            }
        }
    }
}

/// Marks what a job brought from a file, or from a page that ran, as text from outside.
pub(crate) fn spotlight_read_result(ctx: &ToolContext, job: &mut Value) {
    // `from` and `to` count from 1, `offset` from 0: the line after `to` is offset `to`.
    if let Some(to) = job["lines"]["to"]
        .as_u64()
        .filter(|to| job["lines"]["total"].as_u64().is_some_and(|all| *to < all))
    {
        job["lines"]["nextOffset"] = json!(to);
    }
    if let Some(problems) = job.get_mut("problems").and_then(Value::as_array_mut) {
        for problem in problems {
            ctx.source_reads.record_outside("space");
            *problem = json!(rushdino_security::spotlight::wrap(
                "space",
                problem.as_str().unwrap_or_default()
            ));
        }
    }
    // They name sheets of the file.
    if let Some(notes) = job["notes"].as_array() {
        ctx.source_reads.record_outside("space");
        let notes: Vec<&str> = notes.iter().filter_map(Value::as_str).collect();
        job["notes"] = json!(rushdino_security::spotlight::wrap(
            "space",
            &notes.join("\n")
        ));
    }
    if !matches!(job["kind"].as_str(), Some("read" | "sound")) {
        return;
    }
    if let Some(body) = job["result"].as_str().and_then(|s| s.strip_prefix("text:")) {
        ctx.source_reads.record_outside("space");
        job["result"] = json!(format!(
            "text:{}",
            rushdino_security::spotlight::wrap("space", body)
        ));
    }
    if let Some(values) = job["values"].as_str() {
        job["values"] = json!(rushdino_security::spotlight::wrap("space", values));
    }
}
