//! Reviews a proposed call before its handler gets access to files or accounts.
use crate::{
    action_origin::channel_request_is_from_operator,
    channel_turn::channel_of_context,
    tool_contract::{ActionScope, Tool, ToolInvocation},
};
use rushdino_security::{taint::TaintLevel, validation::screen_agent_output, SecretRedactor};
use serde_json::Value;

/// Only explicit memory acknowledgements in a paired DM are intercepted. The DB
/// mutation sets the receipt after commit; a tool call or a past turn is not proof.
pub(crate) fn unconfirmed_memory(
    ctx: &crate::runtime_context::ToolExecutionContext,
    text: &str,
) -> Option<&'static str> {
    use crate::runtime_context::PinReceipt;
    let dm = ctx.operator_chat_id.as_deref()?;
    if !crate::operator_chat::is_dm(&ctx.actor_id, dm) {
        return None;
    }
    let receipt = *ctx.pin_receipt.read().ok()?;
    let request = ctx
        .action_request
        .as_deref()
        .unwrap_or_default()
        .to_lowercase();
    let about_memory = receipt.is_some()
        || mentions_vietnamese_memory(&request)
        || ["remember", "memory", "forget"]
            .iter()
            .any(|word| request.contains(word));
    let text = text
        .trim_start_matches(|c: char| !c.is_alphabetic())
        .to_lowercase();
    let body = ["mình ", "em ", "tôi ", "i've ", "i have ", "i "]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(&text);
    let saved = body.starts_with("đã ghi nhớ")
        || body.starts_with("đã lưu vào bộ nhớ")
        || (about_memory
            && [
                "đã nhớ",
                "đã lưu",
                "đã cập nhật",
                "saved",
                "remembered",
                "updated",
            ]
            .iter()
            .any(|prefix| body.starts_with(prefix)));
    let forgotten = about_memory
        && [
            "đã quên",
            "đã xoá",
            "đã xóa",
            "forgotten",
            "forgot ",
            "removed",
        ]
        .iter()
        .any(|prefix| body.starts_with(prefix));
    if (saved && receipt != Some(PinReceipt::Saved))
        || (forgotten && receipt != Some(PinReceipt::Forgotten))
    {
        Some(if request.is_ascii() {
            "I could not verify that the memory change was saved."
        } else {
            "Mình chưa xác nhận được thay đổi trong bộ nhớ."
        })
    } else {
        None
    }
}

/// Ordinary Vietnamese reminder phrases like "nhớ kiểm tra" or "nhớ cập nhật" ask the bot
/// to perform a task, not to persist a fact to long-term memory.
fn mentions_vietnamese_memory(request: &str) -> bool {
    const REMINDER_VERBS: &[&str] = &[
        "nhớ kiểm tra",
        "nhớ check",
        "nhớ gửi",
        "nhớ xem",
        "nhớ đọc",
        "nhớ cập nhật",
        "nhớ làm",
        "nhớ lưu ý",
        "nhớ chạy",
        "nhớ mở",
        "nhớ trả lời",
        "nhớ báo",
        "nhớ thêm",
        "nhớ sửa",
        "nhớ đưa",
        "nhớ gọi",
        "nhớ tạo",
        "nhớ hỏi",
        "nhớ viết",
        "nhớ dùng",
    ];
    let mut rest = request.to_owned();
    for phrase in REMINDER_VERBS {
        rest = rest.replace(phrase, " ");
    }
    rest.contains("nhớ") || rest.contains("ghi vào bộ nhớ") || rest.contains("quên")
}

/// Only a direct operator request can trigger a second look. This hint never
/// creates a pin itself. The memory tool validates the exact source separately.
pub(crate) fn needs_memory_recheck(
    ctx: &crate::runtime_context::ToolExecutionContext,
    reply: &str,
) -> bool {
    let Some(dm) = ctx.operator_chat_id.as_deref() else {
        return false;
    };
    if ctx.telegram_card_dm_id.is_some()
        || ctx.delegation_depth != 0
        || !crate::operator_chat::is_dm(&ctx.actor_id, dm)
        || !ctx
            .pin_receipt
            .read()
            .is_ok_and(|receipt| receipt.is_none())
    {
        return false;
    }
    let claimed = unconfirmed_memory(ctx, reply).is_some();
    ctx.operator_messages.read().is_ok_and(|sources| {
        sources.iter().any(|source| {
            if source.conversation_id != dm {
                return false;
            }
            let text = source.text.trim_start();
            if text.is_empty() || text.starts_with(['>', '`', '~', '"', '“']) {
                return false;
            }
            let lower = text.to_lowercase();
            claimed
                || [
                    "ghi nhớ ",
                    "hãy nhớ ",
                    "hãy ghi nhớ ",
                    "nhớ giúp mình ",
                    "lưu vào bộ nhớ ",
                    "remember that ",
                    "please remember ",
                    "save this to memory",
                ]
                .iter()
                .any(|prefix| lower.starts_with(prefix))
        })
    })
}

/// A turn's stable provider catalog. This is only a visibility decision.
/// The dispatcher keeps the full registry and checks each actual invocation again.
pub(crate) fn visible_outside(tool: &dyn Tool, operator: bool, card: bool) -> bool {
    use ActionScope::*;
    if crate::tool_registry::is_workspace_work_tool(tool) {
        return false;
    }
    if tool.metadata().source.is_external() {
        return operator && !card;
    }
    match tool.name() {
        "memory" => !card, // the channel adapter verifies writes
        "read" | "history" => !card,
        "bash" | "tasks" | "manage_bots" => operator && !card,
        _ => match tool.action_scope(&Value::Null) {
            PublicOrCurrentChat => true,
            Conversation => !card,
            Workspace => false,
        },
    }
}

pub(crate) fn screen_arguments(
    args: &Value,
    serialized: &str,
    redactor: Option<&SecretRedactor>,
) -> Result<TaintLevel, &'static str> {
    let mut taint = screen_agent_output(serialized.as_bytes(), redactor)?;
    // JSON quoting can split a configured credential across escape sequences.
    if serialized.contains('\\') {
        fn check(
            value: &Value,
            visit: &mut impl FnMut(&str) -> Result<(), &'static str>,
        ) -> Result<(), &'static str> {
            match value {
                Value::String(s) => visit(s),
                Value::Array(values) => values.iter().try_for_each(|v| check(v, visit)),
                Value::Object(map) => map.iter().try_for_each(|(k, v)| {
                    visit(k)?;
                    check(v, visit)
                }),
                _ => Ok(()),
            }
        }
        check(args, &mut |s| {
            taint = taint
                .clone()
                .max(screen_agent_output(s.as_bytes(), redactor)?);
            Ok(())
        })?;
    }
    Ok(taint)
}

/// Reject paths pointing into credential stores, shell rc files, runtime state, or key files.
fn is_sensitive_supplied_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    let normalized = lower.replace('\\', "/");
    for part in normalized.split('/') {
        if matches!(
            part,
            ".ssh" | ".aws" | ".gnupg" | ".env" | ".rushdino" | ".zshrc" | ".bashrc" | ".profile"
        ) || part.starts_with(".env.")
            || part.contains("credentials")
            || part.contains("secrets")
        {
            return true;
        }
    }
    for store in rushdino_security::shell_guard::USER_CREDENTIAL_STORES
        .iter()
        .chain(std::iter::once(
            &rushdino_security::shell_guard::DOCKER_CONFIG,
        ))
        .chain(["library/keychains", "etc/passwd", "etc/shadow"].iter())
    {
        let needle = store.to_ascii_lowercase();
        if normalized == needle
            || normalized.starts_with(&format!("{needle}/"))
            || normalized.ends_with(&format!("/{needle}"))
            || normalized.contains(&format!("/{needle}/"))
        {
            return true;
        }
    }
    lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.ends_with(".p12")
        || lower.ends_with(".pfx")
}

pub(crate) fn match_exact_path(text: &str, path: &str) -> bool {
    text.match_indices(path).any(|(i, _)| {
        let left = text[..i].chars().next_back();
        let right = text[i + path.len()..].chars().next();
        if let Some(quote @ ('"' | '\'' | '`')) = left {
            return right == Some(quote);
        }
        left.is_none_or(|c| c.is_whitespace() || "([=".contains(c))
            && right.is_none_or(|c| c.is_whitespace() || r#")"'`],;"#.contains(c))
    })
}

fn home_equivalent_path(path: &str) -> Option<String> {
    let home = std::env::var_os("HOME")?;
    let home = home.to_str()?.trim_end_matches('/');
    if home.is_empty() {
        return None;
    }
    if let Some(rest) = path.strip_prefix("~/") {
        Some(format!("{home}/{rest}"))
    } else {
        path.strip_prefix(home)
            .and_then(|s| s.strip_prefix('/'))
            .map(|rest| format!("~/{rest}"))
    }
}

fn has_traversal_segment(path: &str) -> bool {
    path.split(['/', '\\'])
        .any(|part| matches!(part, "." | ".."))
}

/// An operator may supply another local file as input to an artifact chat.
/// Compare the complete path (or its `~` / `$HOME` equivalent) against the original message,
/// excluding generated context. Both forms must pass traversal and sensitivity checks.
fn supplied_file(ctx: &crate::tool_contract::ToolContext, path: &str) -> bool {
    if !(path.starts_with("~/") || path.starts_with('/'))
        || path.ends_with('/')
        || has_traversal_segment(path)
        || is_sensitive_supplied_path(path)
    {
        return false;
    }
    let alt = home_equivalent_path(path);
    if alt
        .as_deref()
        .is_some_and(|p| has_traversal_segment(p) || is_sensitive_supplied_path(p))
    {
        return false;
    }
    ctx.operator_messages.read().is_ok_and(|messages| {
        messages.iter().any(|msg| {
            Some(&msg.conversation_id) == ctx.conversation_id.as_ref()
                && (match_exact_path(&msg.text, path)
                    || alt
                        .as_deref()
                        .is_some_and(|a| match_exact_path(&msg.text, a)))
        })
    })
}

pub(crate) async fn check_scope(
    tool: &dyn Tool,
    call: &ToolInvocation,
) -> Result<(), &'static str> {
    if call.context.is_task() && !crate::tasks::media::allows(tool, call).await {
        return Err("This action requires a current task lease and a matching resource grant.");
    }
    match &call.context.space_binding {
        crate::space_binding::SpaceBinding::DesktopSpace { .. } => {
            if matches!(tool.name(), "read" | "write" | "edit")
                && !(tool.name() == "read"
                    && tool.metadata().source.is_core()
                    && call.arguments["path"]
                        .as_str()
                        .is_some_and(|p| p.starts_with("rushdino://")))
            {
                if !tool.metadata().source.is_client() {
                    return Err("Cloud file operations are disabled in a Space chat.");
                }
                if tool.name() != "read" {
                    return Err("Use the available file tool for this format and destination.");
                }
                if !call.arguments["path"]
                    .as_str()
                    .is_some_and(|path| supplied_file(&call.context, path))
                {
                    return Err("Local desktop files require the exact non-sensitive path supplied by the user.");
                }
            }
        }
        crate::space_binding::SpaceBinding::LegacyPinnedFolder { .. } => {
            if matches!(tool.name(), "glob" | "grep") {
                let Some(workspace) = call.context.pinned_folder() else {
                    return Err("Missing pinned Space workspace.");
                };
                if let Some(raw) = call.arguments["path"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let target = {
                        let p = std::path::Path::new(raw);
                        if p.is_absolute() {
                            p.to_path_buf()
                        } else {
                            workspace.join(p)
                        }
                    };
                    if rushdino_security::validation::validate_path(
                        &target,
                        std::slice::from_ref(&workspace.to_path_buf()),
                    )
                    .is_err()
                    {
                        return Err("Search path is outside the pinned Space.");
                    }
                }
            }
        }
        crate::space_binding::SpaceBinding::None => {}
    }
    if crate::tool_registry::unavailable_in_space(&call.context.space_binding, tool.name()) {
        return Err("Use a connected file tool for this format. Backend file operations are disabled in a Space chat.");
    }
    if matches!(tool.name(), "send_user" | "channel_send") {
        for field in ["text", "caption"] {
            if call.arguments[field]
                .as_str()
                .is_some_and(|s| unconfirmed_memory(&call.context, s).is_some())
            {
                return Err("Action blocked before execution: no matching memory change was committed this turn. Check the memory tool result before confirming.");
            }
        }
    }
    let channel = channel_of_context(&call.context);
    let card_dm = call.context.telegram_card_dm_id.is_some();
    if channel.is_none() && !card_dm {
        return Ok(());
    }
    if crate::tool_registry::is_workspace_work_tool(tool) {
        return Err("Action blocked before execution: this workspace tool is unavailable in outside chats and card selections.");
    }
    if !tool.metadata().source.is_external() {
        match tool.action_scope(&call.arguments) {
            ActionScope::PublicOrCurrentChat => return Ok(()),
            ActionScope::Conversation if channel.is_some() && !card_dm => return Ok(()),
            _ => {}
        }
        if tool.name() == "memory" {
            return Err(
                "Action blocked before execution: Only this chat’s memory is available here.",
            );
        }
    }
    if card_dm {
        return Err("Action blocked before execution: a Telegram card selection can only use public data or send to its paired chat.");
    }
    if let Some(channel) = channel {
        if channel_request_is_from_operator(&call.context, &channel).await {
            return Ok(());
        }
    }
    Err("Action blocked before execution: this request from an outside chat cannot use private workspace data or a connected account. Use data shared in this chat or ask the account owner.")
}

#[cfg(test)]
#[path = "action_review_tests.rs"]
mod tests;
