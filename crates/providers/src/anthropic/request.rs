use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

use crate::types::{ChatRequest, ThinkingLevel};

const CLAUDE_CODE_IDENTITY: &str =
    include_str!("../../../catalog/prompts/providers/anthropic-oauth.md");

pub(super) fn oauth_tool_name(name: &str) -> &str {
    const NAMES: &[&str] = &[
        "Read",
        "Write",
        "Edit",
        "Bash",
        "Grep",
        "Glob",
        "AskUserQuestion",
        "EnterPlanMode",
        "ExitPlanMode",
        "KillShell",
        "NotebookEdit",
        "Skill",
        "Task",
        "TaskOutput",
        "TodoWrite",
        "WebFetch",
        "WebSearch",
    ];
    NAMES
        .iter()
        .find(|candidate| candidate.eq_ignore_ascii_case(name))
        .copied()
        .unwrap_or(name)
}

fn static_cache_control() -> Value {
    json!({ "type": "ephemeral", "ttl": "1h" })
}

fn rolling_cache_control() -> Value {
    json!({ "type": "ephemeral" })
}

pub(super) fn to_anthropic_body(
    request: ChatRequest,
    model: String,
    stream: bool,
    is_oauth: bool,
) -> Value {
    let mut breakpoints_count = 0usize;
    let tools_off = request.tools_off;

    let mut tools = request.tools.map(|defs| {
        defs.into_iter()
            .map(|t| {
                let mut tool = json!({
                    "name": if is_oauth { oauth_tool_name(&t.name) } else { &t.name },
                    "description": t.description,
                    "input_schema": t.parameters,
                });
                if is_oauth {
                    tool["eager_input_streaming"] = json!(true);
                }
                tool
            })
            .collect::<Vec<_>>()
    });
    if let Some(tools_vec) = tools.as_mut().filter(|v| !v.is_empty()) {
        if let Some(last) = tools_vec.last_mut() {
            last["cache_control"] = static_cache_control();
            breakpoints_count += 1;
        }
    }

    let mut system_blocks: Vec<Value> = Vec::new();
    if is_oauth {
        // OAuth requires the Claude Code identity block first; skip caching this 12-token block
        // so the 4-breakpoint budget goes to tools, caller system, prior_history, and messages.last.
        system_blocks.push(json!({"type": "text", "text": CLAUDE_CODE_IDENTITY}));
        let caller_text =
            if let Some(layers) = request.system_layers.as_deref().filter(|l| !l.is_empty()) {
                layers.join("\n\n")
            } else {
                request
                    .messages
                    .iter()
                    .filter(|m| matches!(m.role, rushdino_common::models::Role::System))
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n")
            };
        if !caller_text.is_empty() {
            if breakpoints_count < 4 {
                system_blocks.push(json!({
                    "type": "text",
                    "text": caller_text,
                    "cache_control": static_cache_control()
                }));
                breakpoints_count += 1;
            } else {
                system_blocks.push(json!({
                    "type": "text",
                    "text": caller_text
                }));
            }
        }
    } else {
        let min_cacheable = if model.to_lowercase().contains("haiku") {
            2048
        } else {
            1024
        };

        let raw_layers: Vec<String> =
            if let Some(layers) = request.system_layers.as_ref().filter(|l| !l.is_empty()) {
                layers.clone()
            } else {
                let s = request
                    .messages
                    .iter()
                    .filter(|m| matches!(m.role, rushdino_common::models::Role::System))
                    .map(|m| m.content.as_str())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if s.is_empty() {
                    vec![]
                } else {
                    vec![s]
                }
            };

        let system_has_breakpoint = request.messages.iter().any(|m| {
            matches!(m.role, rushdino_common::models::Role::System)
                && m.cache_breakpoint == Some(true)
        });

        let mut merged_layers: Vec<String> = Vec::new();
        let mut pending = String::new();
        for layer in raw_layers {
            let combined = if pending.is_empty() {
                layer
            } else {
                format!("{pending}\n\n{layer}")
            };
            if crate::estimate_tokens(&combined) >= min_cacheable {
                merged_layers.push(combined);
                pending.clear();
            } else {
                pending = combined;
            }
        }
        if !pending.is_empty() {
            merged_layers.push(pending);
        }

        let breakpoint_idx = merged_layers
            .iter()
            .rposition(|l| crate::estimate_tokens(l) >= min_cacheable)
            .or_else(|| {
                if system_has_breakpoint && !merged_layers.is_empty() {
                    Some(merged_layers.len() - 1)
                } else {
                    None
                }
            });

        for (idx, layer) in merged_layers.into_iter().enumerate() {
            if Some(idx) == breakpoint_idx && breakpoints_count < 4 {
                system_blocks.push(json!({
                    "type": "text",
                    "text": layer,
                    "cache_control": static_cache_control()
                }));
                breakpoints_count += 1;
            } else {
                system_blocks.push(json!({
                    "type": "text",
                    "text": layer
                }));
            }
        }
    }

    let needs_oauth_tail_bp = is_oauth
        && request
            .messages
            .iter()
            .rev()
            .find(|m| {
                !matches!(m.role, rushdino_common::models::Role::System)
                    && m.is_ephemeral != Some(true)
            })
            .is_some_and(|m| m.cache_breakpoint != Some(true));
    let remaining_bp = 4usize
        .saturating_sub(breakpoints_count)
        .saturating_sub(usize::from(needs_oauth_tail_bp));
    let rolling_bp_indices: Vec<usize> = request
        .messages
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            !matches!(m.role, rushdino_common::models::Role::System)
                && m.is_ephemeral != Some(true)
                && m.cache_breakpoint == Some(true)
        })
        .map(|(idx, _)| idx)
        .rev()
        .take(remaining_bp)
        .collect();

    let mut merged: Vec<Value> = Vec::new();
    for (idx, m) in request
        .messages
        .into_iter()
        .enumerate()
        .filter(|(_, m)| !matches!(m.role, rushdino_common::models::Role::System))
    {
        let role = if matches!(m.role, rushdino_common::models::Role::Assistant) {
            "assistant"
        } else {
            "user"
        };
        let is_bp = rolling_bp_indices.contains(&idx) && breakpoints_count < 4;
        if is_bp {
            breakpoints_count += 1;
        }

        let native = if matches!(m.role, rushdino_common::models::Role::Tool) {
            let content = if let Some(image) = &m.tool_image {
                json!([
                    {"type": "text", "text": &m.content},
                    {"type": "image", "source": {"type": "base64", "media_type": image.mime_type, "data": STANDARD.encode(&image.data)}}
                ])
            } else {
                json!(&m.content)
            };
            Some(vec![
                json!({"type":"tool_result", "tool_use_id":m.id, "content":content}),
            ])
        } else if matches!(m.role, rushdino_common::models::Role::Assistant) {
            m.anthropic_content.clone().or_else(|| {
                m.tool_calls.as_ref().filter(|calls| !calls.is_empty()).map(|calls| {
                    let mut blocks = Vec::new();
                    if !m.content.is_empty() { blocks.push(json!({"type":"text", "text":m.content})); }
                    blocks.extend(calls.iter().map(|call| json!({"type":"tool_use", "id":call.id,
                        "name":if is_oauth { oauth_tool_name(&call.name) } else { &call.name }, "input":call.arguments})));
                    blocks
                })
            })
        } else if matches!(m.role, rushdino_common::models::Role::User) && !m.attachments.is_empty()
        {
            let mut blocks = Vec::with_capacity(m.attachments.len() + 1);
            if !m.content.is_empty() {
                blocks.push(json!({"type": "text", "text": m.content}));
            }
            for attachment in &m.attachments {
                match attachment {
                    rushdino_common::models::UserAttachment::Image(image) => {
                        blocks.push(json!({
                            "type": "image",
                            "source": {
                                "type": "base64",
                                "media_type": image.mime_type,
                                "data": STANDARD.encode(&image.data),
                            }
                        }));
                    }
                    rushdino_common::models::UserAttachment::File {
                        mime_type, data, ..
                    } => {
                        blocks.push(json!({
                            "type": "document",
                            "source": {
                                "type": "base64",
                                "media_type": mime_type,
                                "data": STANDARD.encode(data),
                            }
                        }));
                    }
                    rushdino_common::models::UserAttachment::Audio { .. } => {}
                }
            }
            Some(blocks)
        } else {
            None
        };
        if let Some(mut blocks) = native.filter(|blocks| !blocks.is_empty()) {
            if is_bp {
                if let Some(block) = blocks
                    .iter_mut()
                    .rev()
                    .find(|b| !matches!(b["type"].as_str(), Some("thinking" | "redacted_thinking")))
                {
                    block["cache_control"] = rolling_cache_control();
                }
            }
            if let Some(last) = merged
                .last_mut()
                .filter(|last| last["role"].as_str() == Some(role))
            {
                if let Some(text) = last["content"].as_str() {
                    last["content"] = json!([{"type":"text", "text":text}]);
                }
                last["content"].as_array_mut().unwrap().extend(blocks);
                last["_has_blocks"] = json!(true);
            } else {
                merged.push(json!({"role":role,"content":blocks,"_has_blocks":true}));
            }
            continue;
        }
        if let Some(last) = merged.last_mut() {
            if last.get("role").and_then(Value::as_str) == Some(role) {
                if m.is_ephemeral == Some(true)
                    || last
                        .get("_has_blocks")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                {
                    if let Some(prev_str) = last["content"].as_str() {
                        let prev_text = prev_str.to_owned();
                        last["content"] = json!([{"type": "text", "text": prev_text}]);
                        last["_has_blocks"] = json!(true);
                    }
                    let mut block = json!({"type": "text", "text": m.content});
                    if is_bp {
                        block["cache_control"] = rolling_cache_control();
                    }
                    last["content"].as_array_mut().unwrap().push(block);
                    continue;
                } else if is_bp {
                    let prev_str = last["content"].as_str().unwrap_or_default().to_owned();
                    last["content"] = json!([
                        {"type": "text", "text": prev_str},
                        {
                            "type": "text",
                            "text": m.content,
                            "cache_control": rolling_cache_control()
                        }
                    ]);
                    last["_has_blocks"] = json!(true);
                    continue;
                } else {
                    let prev = last["content"].as_str().unwrap_or_default().to_owned();
                    last["content"] = json!(format!("{prev}\n\n{}", m.content));
                    continue;
                }
            }
        }

        if m.is_ephemeral == Some(true) {
            merged.push(json!({
                "role": role,
                "content": [
                    {"type": "text", "text": m.content}
                ],
                "_has_blocks": true
            }));
        } else if is_bp {
            merged.push(json!({
                "role": role,
                "content": [
                    {
                        "type": "text",
                        "text": m.content,
                        "cache_control": rolling_cache_control()
                    }
                ],
                "_has_blocks": true
            }));
        } else {
            merged.push(json!({
                "role": role,
                "content": m.content
            }));
        }
    }

    for msg in &mut merged {
        if let Some(obj) = msg.as_object_mut() {
            obj.remove("_has_blocks");
        }
    }

    if is_oauth && breakpoints_count < 4 {
        if let Some(last) = merged.last_mut() {
            let already_cached = last["content"]
                .as_array()
                .is_some_and(|blocks| blocks.iter().any(|b| b.get("cache_control").is_some()));
            if !already_cached {
                if let Some(text) = last["content"].as_str() {
                    last["content"] = json!([{"type": "text", "text": text}]);
                }
                if let Some(block) = last["content"].as_array_mut().and_then(|blocks| {
                    blocks.iter_mut().rev().find(|block| {
                        !matches!(
                            block["type"].as_str(),
                            Some("thinking" | "redacted_thinking")
                        )
                    })
                }) {
                    block["cache_control"] = rolling_cache_control();
                }
            }
        }
    }

    let messages = merged;

    // Opus 4.6 and Sonnet 4.6 use adaptive thinking (model decides when/how much).
    // Older models use budget-based thinking with an explicit token budget.
    let is_adaptive_model = crate::catalog::is_adaptive_anthropic_model(&model);

    let thinking_level = request.thinking_level.as_ref();
    let thinking_budget = thinking_level.and_then(|l| l.anthropic_budget_tokens());
    let thinking_effort = thinking_level
        .and_then(|l| l.anthropic_effort())
        .map(|effort| {
            // Preserve the legacy mapping for configured overrides on 4.6 models.
            if effort == "xhigh"
                && (model.starts_with("claude-opus-4-6") || model.starts_with("claude-sonnet-4-6"))
            {
                "high"
            } else {
                effort
            }
        });

    // When budget-based thinking is enabled, max_tokens must exceed budget_tokens.
    let max_tokens = if !is_adaptive_model {
        match (request.max_tokens, thinking_budget) {
            (Some(mt), Some(budget)) => mt.max(budget + 1024),
            (None, Some(budget)) => budget + 1024,
            (Some(mt), None) => mt,
            (None, None) => 1024,
        }
    } else {
        request.max_tokens.unwrap_or(16384)
    };

    let mut body = json!({
        "model": model,
        "messages": messages,
        "max_tokens": max_tokens,
        "stream": stream,
    });

    if !system_blocks.is_empty() {
        body["system"] = json!(system_blocks);
    }

    if let Some(tools_vec) = tools {
        if !tools_vec.is_empty() {
            body["tools"] = json!(tools_vec);
            if tools_off {
                body["tool_choice"] = json!({ "type": "none" });
            }
        }
    }

    let thinking_enabled = thinking_level.is_some_and(|l| *l != ThinkingLevel::Off);

    if thinking_enabled {
        if is_adaptive_model {
            // Adaptive thinking: model decides when and how much to think.
            body["thinking"] = json!({ "type": "adaptive" });
            if let Some(effort) = thinking_effort {
                body["output_config"] = json!({ "effort": effort });
            }
        } else if let Some(budget) = thinking_budget {
            // Budget-based thinking for older models.
            body["thinking"] = json!({ "type": "enabled", "budget_tokens": budget });
            body["temperature"] = json!(1);
        }
    } else if let Some(temperature) = request.temperature {
        body["temperature"] = json!(temperature);
    }

    if is_oauth && thinking_enabled {
        body["thinking"]["display"] = json!("summarized");
    }

    body
}
