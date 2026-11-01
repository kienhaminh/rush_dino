use std::collections::HashMap;

use serde_json::{json, Value};

use super::completions::{
    CompletionsStreamOptions, MaxTokensField, OpenAICompletionsCompat, ThinkingFormat,
};
use crate::types::{ChatRequest, ToolDefinition};

/// The streamed `/chat/completions` request body for `request`.
pub(super) fn request_body(
    request: ChatRequest,
    model_id: String,
    compat: &OpenAICompletionsCompat,
    provider: &str,
    stream_opts: &CompletionsStreamOptions,
) -> Value {
    // Extract system prompt from system_layers or messages
    let system_prompt: Option<String> = request
        .system_layers
        .as_ref()
        .map(|layers| layers.join("\n\n"))
        .or_else(|| {
            request
                .messages
                .iter()
                .find(|m| m.role == rushdino_common::models::Role::System)
                .map(|m| m.content.clone())
        });

    // Filter system messages out — they're sent as the "system" param
    let conversation: Vec<rushdino_common::models::Message> = request
        .messages
        .into_iter()
        .filter(|m| m.role != rushdino_common::models::Role::System)
        .collect();

    let messages = convert_messages(&conversation, compat, provider, system_prompt.as_deref());

    // Build request body
    let mut body = json!({
        "model": model_id,
        "messages": messages,
        "stream": true,
    });

    // Usage in streaming
    if compat.supports_usage_in_streaming {
        body["stream_options"] = json!({ "include_usage": true });
    }

    // store: false (opt-out of server-side storage)
    if compat.supports_store {
        body["store"] = json!(false);
    }

    // Max tokens
    if let Some(max_tok) = request.max_tokens.or(stream_opts.max_tokens) {
        match compat.max_tokens_field {
            MaxTokensField::MaxTokens => {
                body["max_tokens"] = json!(max_tok);
            }
            MaxTokensField::MaxCompletionTokens => {
                body["max_completion_tokens"] = json!(max_tok);
            }
        }
    }

    // Temperature
    if let Some(temp) = request
        .temperature
        .or(stream_opts.temperature.map(|t| t as f32))
    {
        body["temperature"] = json!(temp);
    }

    // Tools
    if let Some(tools) = &request.tools {
        body["tools"] = json!(convert_tools(tools, compat));
    }

    // Tool choice
    if let Some(tc) = &stream_opts.tool_choice {
        body["tool_choice"] = tc.clone();
    }

    // Reasoning effort
    if let Some(effort) = &stream_opts.reasoning_effort {
        let mapped = map_reasoning_effort(effort, &compat.reasoning_effort_map);
        if compat.thinking_format == ThinkingFormat::Zai
            || compat.thinking_format == ThinkingFormat::Qwen
        {
            body["enable_thinking"] = json!(!effort.is_empty());
        } else if compat.supports_reasoning_effort {
            body["reasoning_effort"] = json!(mapped);
        }
    }

    // Prompt cache key (session affinity)
    if let Some(cache_key) = request
        .prompt_cache_key
        .as_ref()
        .or(stream_opts.session_id.as_ref())
    {
        body["prompt_cache_key"] = json!(cache_key);
    }

    body
}

// -----------------------------------------------------------------------
// Mistral tool-call ID normalisation
// -----------------------------------------------------------------------

/// Mistral requires tool call IDs to be exactly 9 alphanumeric characters.
fn normalize_mistral_tool_id(id: &str) -> String {
    let mut normalized: String = id.chars().filter(|c| c.is_alphanumeric()).collect();
    if normalized.len() < 9 {
        let padding = "ABCDEFGHI";
        let needed = 9 - normalized.len();
        normalized.push_str(&padding[..needed]);
    } else if normalized.len() > 9 {
        normalized.truncate(9);
    }
    normalized
}

/// Normalize a tool call ID depending on compat requirements.
fn normalize_tool_call_id(id: &str, compat: &OpenAICompletionsCompat, provider: &str) -> String {
    if compat.requires_mistral_tool_ids {
        return normalize_mistral_tool_id(id);
    }

    // Handle pipe-separated IDs from OpenAI Responses API: {call_id}|{id}
    if id.contains('|') {
        let call_id = id.split('|').next().unwrap_or(id);
        let sanitized: String = call_id
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        return sanitized[..sanitized.len().min(40)].to_owned();
    }

    if provider == "openai" && id.len() > 40 {
        return id[..40].to_owned();
    }

    id.to_owned()
}

// -----------------------------------------------------------------------
// Message conversion
// -----------------------------------------------------------------------

/// Convert our internal `Message` list to OpenAI chat completion params.
/// Mirrors `convertMessages` in the TypeScript source.
fn convert_messages(
    messages: &[rushdino_common::models::Message],
    compat: &OpenAICompletionsCompat,
    provider: &str,
    system_prompt: Option<&str>,
) -> Vec<Value> {
    use rushdino_common::models::Role;

    let mut params: Vec<Value> = Vec::new();

    // System / developer prompt
    if let Some(sys) = system_prompt {
        let role = if compat.supports_developer_role {
            "developer"
        } else {
            "system"
        };
        params.push(json!({ "role": role, "content": sys }));
    }

    let mut last_role: Option<String> = None;
    let mut i = 0;

    while i < messages.len() {
        let msg = &messages[i];

        // Some providers require a synthetic assistant message between tool results and user
        if compat.requires_assistant_after_tool_result
            && last_role.as_deref() == Some("tool")
            && msg.role == Role::User
        {
            params.push(json!({
                "role": "assistant",
                "content": "I have processed the tool results."
            }));
        }

        match msg.role {
            Role::System => {
                // Already handled above via system_prompt; skip inline system messages
                last_role = Some("system".to_owned());
            }

            Role::User => {
                params.push(json!({ "role": "user", "content": &msg.content }));
                last_role = Some("user".to_owned());
            }

            Role::Assistant => {
                let text_content: Value = if msg.content.trim().is_empty() {
                    if compat.requires_assistant_after_tool_result {
                        Value::String(String::new())
                    } else {
                        Value::Null
                    }
                } else if provider == "github-copilot" {
                    Value::String(msg.content.clone())
                } else {
                    json!([{ "type": "text", "text": &msg.content }])
                };

                let mut assistant_msg = json!({
                    "role": "assistant",
                    "content": text_content,
                });

                // Tool calls
                if let Some(calls) = &msg.tool_calls {
                    if !calls.is_empty() {
                        let tool_calls_json: Vec<Value> = calls
                            .iter()
                            .map(|tc| {
                                let id = normalize_tool_call_id(&tc.id, compat, provider);
                                json!({
                                    "id": id,
                                    "type": "function",
                                    "function": {
                                        "name": tc.name,
                                        "arguments": tc.arguments.to_string()
                                    }
                                })
                            })
                            .collect();
                        assistant_msg["tool_calls"] = json!(tool_calls_json);
                    }
                }

                params.push(assistant_msg);
                last_role = Some("assistant".to_owned());
            }

            Role::Tool => {
                // Collect consecutive tool-result messages
                while i < messages.len() && messages[i].role == Role::Tool {
                    let tool_msg = &messages[i];
                    // id is always a String (not Optional) — use directly
                    let call_id = normalize_tool_call_id(&tool_msg.id, compat, provider);
                    params.push(json!({
                        "role": "tool",
                        "content": &tool_msg.content,
                        "tool_call_id": call_id,
                    }));
                    i += 1;
                }

                last_role = Some("tool".to_owned());
                continue; // i already advanced
            }
        }

        i += 1;
    }

    params
}

// -----------------------------------------------------------------------
// Tool conversion
// -----------------------------------------------------------------------

pub(super) fn convert_tools(
    tools: &[ToolDefinition],
    compat: &OpenAICompletionsCompat,
) -> Vec<Value> {
    tools
        .iter()
        .map(|tool| {
            // strict=true makes OpenAI guarantee the model output matches the schema.
            // It requires additionalProperties=false, which we inject here so individual
            // tools don't need to remember to include it.
            let mut params = tool.parameters.clone();
            let strict = compat.supports_strict_mode && params.get("oneOf").is_none();
            if strict {
                if let Some(obj) = params.as_object_mut() {
                    obj.insert("additionalProperties".to_owned(), json!(false));
                }
            }

            let function = if compat.supports_strict_mode {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": params,
                    "strict": strict,
                })
            } else {
                json!({
                    "name": tool.name,
                    "description": tool.description,
                    "parameters": params,
                })
            };
            json!({ "type": "function", "function": function })
        })
        .collect()
}

// -----------------------------------------------------------------------
// Reasoning effort mapping
// -----------------------------------------------------------------------

fn map_reasoning_effort(effort: &str, map: &HashMap<String, String>) -> String {
    map.get(effort)
        .cloned()
        .unwrap_or_else(|| effort.to_owned())
}
