//! Verify a consequential action against the real operator message in isolation.
use rushdino_common::{
    models::{Message, Role},
    AppError, Result,
};
use rushdino_providers::types::{ChatRequest, CliSandbox, ThinkingLevel};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::{
    runtime_context::{OperatorMessage, ToolExecutionContext},
    tracing::Purpose,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Authorization {
    authorized: bool,
}

pub(crate) async fn authorize(
    ctx: &ToolExecutionContext,
    operator: &OperatorMessage,
    label: &str,
    purpose: Purpose,
    prompt: &str,
    input: Value,
) -> Result<()> {
    let unavailable = || {
        AppError::Provider(format!(
            "{label} authorization model is unavailable or cannot run without tools"
        ))
    };
    let provider = ctx
        .turn_provider
        .as_ref()
        .filter(|p| p.supports_isolated_no_tools())
        .ok_or_else(unavailable)?;
    let model = ctx
        .turn_model
        .as_deref()
        .unwrap_or_else(|| provider.model());
    if model.trim().is_empty() {
        return Err(unavailable());
    }
    let request = ChatRequest {
        messages: vec![
            Message::new(Uuid::new_v4().to_string(), Role::System, prompt),
            Message::new(Uuid::new_v4().to_string(), Role::User, input.to_string()),
        ],
        tools: None,
        max_tokens: Some(64),
        model: Some(model.to_owned()),
        temperature: Some(0.0),
        thinking_level: Some(ThinkingLevel::Off),
        cli_sandbox: CliSandbox::ChannelRestricted,
        ..Default::default()
    };
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        crate::tracing::traced::chat_with_context(provider, request, purpose, None, Some(ctx)),
    )
    .await
    .map_err(|_| unavailable())?
    .map_err(|_| unavailable())?;
    if let Some(pool) = &ctx.run_pool {
        let metrics = crate::usage_metrics_store::UsageMetricsStore::new(pool.clone());
        let identity = crate::background_model::trace_identity(provider, provider.label(), model);
        crate::engine::persist_usage_metric_from_execution(
            &metrics,
            &operator.conversation_id,
            &response,
            &identity,
        )
        .await;
    }
    let decision: Authorization = serde_json::from_str(extract_json_object(&response.content))
        .map_err(|_| {
            AppError::Provider(format!(
                "{label} authorization model returned an invalid decision"
            ))
        })?;
    if !response.tool_calls.is_empty() {
        return Err(AppError::Provider(format!(
            "{label} authorization model returned tool calls"
        )));
    }
    if !decision.authorized {
        return Err(AppError::Validation(format!(
            "{label} action is not authorized by the current operator message"
        )));
    }
    Ok(())
}

/// Strips an optional markdown code fence around a JSON decision object.
fn extract_json_object(raw: &str) -> &str {
    let trimmed = raw.trim();
    let Some(after_open) = trimmed.strip_prefix("```") else {
        return trimmed;
    };
    let Some(after_lang) = after_open.strip_prefix("json").or(Some(after_open)) else {
        return trimmed;
    };
    let body = after_lang.trim_start();
    body.strip_suffix("```").map(str::trim).unwrap_or(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_fenced_json_decisions() {
        for raw in [
            r#"{"authorized": true}"#,
            "```json\n{\"authorized\": true}\n```",
            "```\n{\"authorized\": true}\n```",
            "  ```json\r\n{\"authorized\": true}\r\n```  ",
        ] {
            let parsed: Authorization = serde_json::from_str(extract_json_object(raw)).expect(raw);
            assert!(parsed.authorized, "{raw}");
        }
        let denied: Authorization =
            serde_json::from_str(extract_json_object("```json\n{\"authorized\": false}\n```"))
                .unwrap();
        assert!(!denied.authorized);
        assert!(serde_json::from_str::<Authorization>(extract_json_object("not json")).is_err());
    }
}
