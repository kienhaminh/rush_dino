//! Reviews a proposed call before its handler gets access to files or accounts.
use crate::{
    action_origin::channel_request_is_from_operator,
    channel_turn::channel_of_context,
    tool_contract::{ActionScope, Tool, ToolInvocation},
};
use rushdino_security::{taint::TaintLevel, validation::screen_agent_output, SecretRedactor};
use serde_json::Value;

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

pub(crate) async fn check_scope(
    tool: &dyn Tool,
    call: &ToolInvocation,
) -> Result<(), &'static str> {
    let Some(channel) = channel_of_context(&call.context) else {
        return Ok(());
    };
    // Only the implementation can declare an action confined to public data or to the
    // current chat. Connected tools always use the account behind their connector.
    if !tool.metadata().source.is_external()
        && tool.action_scope(&call.arguments) == ActionScope::Conversation
    {
        return Ok(());
    }
    if channel_request_is_from_operator(&call.context, &channel).await {
        return Ok(());
    }
    Err("Action blocked before execution: this request from an outside chat cannot use private workspace data or a connected account. Use data shared in this chat or ask the account owner.")
}

#[cfg(test)]
#[path = "action_review_tests.rs"]
mod tests;
