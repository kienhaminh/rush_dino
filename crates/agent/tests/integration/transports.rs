use std::{ops::ControlFlow, time::Duration};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use rushdino_agent::provider::{
    CachePolicy, CompactRequest, Provider,
    sse::SseEvent,
    transports::{chat_completions, claude, openai},
    types::{
        AnthropicAuth, ChatRequest, OpenAIAuth, ProviderConfig, ThinkingLevel, ToolDefinition,
    },
};
use rushdino_common::models::{Message, Role};
use serde_json::json;

fn sample_request() -> ChatRequest {
    ChatRequest {
        messages: vec![
            Message::new("s1", Role::System, "Be brief."),
            Message::new("u1", Role::User, "Read a.txt"),
        ],
        tools: Some(vec![ToolDefinition {
            name: "read_file".into(),
            description: "Read a file".into(),
            parameters: json!({
                "type": "object",
                "properties": { "path": { "type": "string" } },
                "required": ["path"]
            }),
        }]),
        temperature: Some(0.2),
        max_tokens: Some(4_096),
        model: None,
        thinking_level: Some(ThinkingLevel::Low),
        prompt_cache_key: Some("sess-1".into()),
        tools_off: false,
    }
}

#[test]
fn chat_completions_builds_body_and_reassembles_streamed_tool_calls() {
    let body = chat_completions::build_request_body(&sample_request(), "openai/gpt-5.1");
    assert_eq!(body["model"], "openai/gpt-5.1");
    assert_eq!(body["stream"], true);
    assert_eq!(body["reasoning_effort"], "low");
    assert_eq!(body["tools"][0]["function"]["name"], "read_file");

    let mut state = chat_completions::StreamState::default();
    let c1 = state.handle_event(&SseEvent {
        event: None,
        data: json!({
            "choices": [{ "delta": { "content": "Checking " }, "finish_reason": null }]
        })
        .to_string(),
    });
    assert!(matches!(c1, ControlFlow::Continue(ref v) if v[0].delta == "Checking "));

    let _ = state.handle_event(&SseEvent {
        event: None,
        data: json!({
            "choices": [{
                "delta": {
                    "tool_calls": [{ "index": 0, "id": "call_1", "function": { "name": "read_file", "arguments": "{\"path\":" } }]
                },
                "finish_reason": null
            }]
        })
        .to_string(),
    });
    let _ = state.handle_event(&SseEvent {
        event: None,
        data: json!({
            "choices": [{
                "delta": {
                    "tool_calls": [{ "index": 0, "function": { "arguments": "\"a.txt\"}" } }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": { "prompt_tokens": 12, "completion_tokens": 8, "total_tokens": 20 }
        })
        .to_string(),
    });

    let done = state.handle_event(&SseEvent {
        event: None,
        data: "[DONE]".into(),
    });
    let ControlFlow::Break(final_chunk) = done else {
        panic!("expected final chunk on [DONE]");
    };
    assert_eq!(final_chunk.tool_calls.len(), 1);
    assert_eq!(final_chunk.tool_calls[0].id, "call_1");
    assert_eq!(final_chunk.tool_calls[0].name, "read_file");
    assert_eq!(
        final_chunk.tool_calls[0].arguments,
        json!({ "path": "a.txt" })
    );
    assert_eq!(final_chunk.usage.unwrap().total_tokens, 20);
}

#[test]
fn claude_builds_oauth_body_and_parses_thinking_text_and_tool_use() {
    let body = claude::build_request_body(&sample_request(), "claude-opus-5-5", true);
    assert_eq!(body["model"], "claude-opus-5-5");
    assert_eq!(body["system"].as_array().unwrap().len(), 2);
    assert!(
        body["system"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Claude Code")
    );
    assert_eq!(body["thinking"]["budget_tokens"], 2048);

    let mut state = claude::StreamState::default();
    let _ = state.handle_event(&SseEvent {
        event: Some("message_start".into()),
        data: json!({ "message": { "usage": { "input_tokens": 100 } } }).to_string(),
    });
    let _ = state.handle_event(&SseEvent {
        event: Some("content_block_start".into()),
        data: json!({ "index": 0, "content_block": { "type": "thinking" } }).to_string(),
    });
    let thinking = state.handle_event(&SseEvent {
        event: Some("content_block_delta".into()),
        data: json!({ "index": 0, "delta": { "type": "thinking_delta", "thinking": "hmm" } })
            .to_string(),
    });
    assert!(
        matches!(thinking, ControlFlow::Continue(ref v) if v[0].thinking_delta.as_deref() == Some("hmm"))
    );

    let _ = state.handle_event(&SseEvent {
        event: Some("content_block_start".into()),
        data: json!({ "index": 1, "content_block": { "type": "tool_use", "id": "tu_1", "name": "read_file" } }).to_string(),
    });
    let _ = state.handle_event(&SseEvent {
        event: Some("content_block_delta".into()),
        data: json!({ "index": 1, "delta": { "type": "input_json_delta", "partial_json": "{\"path\":\"a.txt\"}" } }).to_string(),
    });
    let _ = state.handle_event(&SseEvent {
        event: Some("message_delta".into()),
        data: json!({ "delta": { "stop_reason": "tool_use" }, "usage": { "output_tokens": 25 } })
            .to_string(),
    });

    let ControlFlow::Break(done) = state.handle_event(&SseEvent {
        event: Some("message_stop".into()),
        data: "{}".into(),
    }) else {
        panic!("expected final chunk on message_stop");
    };
    assert_eq!(done.tool_calls.len(), 1);
    assert_eq!(done.tool_calls[0].arguments, json!({ "path": "a.txt" }));
    assert_eq!(done.usage.unwrap().total_tokens, 125);
    assert!(done.anthropic_content.is_some());
}

#[test]
fn openai_extracts_jwt_account_id_and_parses_responses_stream() {
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"RS256"}"#);
    let payload = URL_SAFE_NO_PAD.encode(
        json!({ "https://api.openai.com/auth": { "chatgpt_account_id": "acct_123" } }).to_string(),
    );
    let jwt = format!("{header}.{payload}.sig");
    assert_eq!(openai::extract_account_id(&jwt).unwrap(), "acct_123");
    assert!(openai::extract_account_id("not-a-jwt").is_err());

    let body = openai::build_request_body(&sample_request(), "gpt-6.3-astra");
    assert_eq!(body["instructions"], "Be brief.");
    assert_eq!(body["tools"][0]["name"], "read_file");
    assert_eq!(body["prompt_cache_key"], "sess-1");

    let mut state = openai::StreamState::default();
    let delta = state.handle_event(&SseEvent {
        event: Some("response.output_text.delta".into()),
        data: json!({ "delta": "Hello" }).to_string(),
    });
    assert!(matches!(delta, ControlFlow::Continue(ref v) if v[0].delta == "Hello"));

    let _ = state.handle_event(&SseEvent {
        event: Some("response.output_item.done".into()),
        data: json!({
            "item": {
                "type": "function_call",
                "call_id": "fc_1",
                "name": "read_file",
                "arguments": "{\"path\":\"a.txt\"}"
            }
        })
        .to_string(),
    });
    let ControlFlow::Break(done) = state.handle_event(&SseEvent {
        event: Some("response.completed".into()),
        data: json!({
            "response": { "usage": { "input_tokens": 30, "output_tokens": 10, "total_tokens": 40 } }
        })
        .to_string(),
    }) else {
        panic!("expected final chunk on response.completed");
    };
    assert_eq!(done.tool_calls.len(), 1);
    assert_eq!(done.tool_calls[0].id, "fc_1");
    assert_eq!(done.finish_reason.as_deref(), Some("tool_calls"));
    assert_eq!(done.usage.unwrap().total_tokens, 40);
}

#[test]
fn claude_caps_cache_breakpoints_at_four_and_openrouter_marks_anthropic_models() {
    let marked = |id: &str, role: Role, text: &str| {
        let mut m = Message::new(id, role, text);
        m.cache_breakpoint = Some(true);
        m
    };
    let req = ChatRequest {
        messages: vec![
            marked("sys", Role::System, "System prompt"),
            marked("mem", Role::User, "[Long-term memory]"),
            marked("skills", Role::User, "[Available skills]"),
            marked("sum", Role::User, "[Earlier conversation summary]"),
            marked("u1", Role::User, "Latest question"),
        ],
        tools: Some(vec![ToolDefinition {
            name: "read_file".into(),
            description: "Read a file".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        }]),
        ..Default::default()
    };

    // Anthropic: tools (1) + system (1) + at most 2 message breakpoints <= 4 total.
    let claude_body = claude::build_request_body(&req, "claude-opus-5-5", false);
    let total_cc = claude_body.to_string().matches("\"cache_control\"").count();
    assert!(
        total_cc <= 4,
        "Anthropic rejects > 4 cache_control blocks, got {total_cc}"
    );
    // The trailing user message must retain its sliding cache_control breakpoint.
    let last_msg = claude_body["messages"].as_array().unwrap().last().unwrap();
    assert!(last_msg["content"][0].get("cache_control").is_some());

    // OpenRouter with anthropic/* model passes through cache_control blocks.
    let or_anth = chat_completions::build_request_body(&req, "anthropic/claude-sonnet-4-5");
    assert!(
        or_anth
            .to_string()
            .contains("\"cache_control\":{\"type\":\"ephemeral\"}")
    );

    // OpenRouter with non-Anthropic model keeps plain string messages without cache_control.
    let or_oai = chat_completions::build_request_body(&req, "openai/gpt-5.1");
    assert!(!or_oai.to_string().contains("\"cache_control\""));
}

#[test]
fn provider_cache_policies_match_vendor_and_gateway_model_rules() {
    let p_openai = Provider::from_config(&ProviderConfig::OpenAI {
        auth: OpenAIAuth::Codex {
            access_token: "tok".into(),
        },
        model: "gpt-6.3-astra".into(),
        base_url: None,
    })
    .unwrap();
    let oai = p_openai.cache_policy(None);
    assert_eq!(oai.pre_expiry_idle, Some(Duration::from_secs(510)));
    assert!(oai.compact_tools_off);
    assert!(oai.preserve_thinking_on_compact);
    assert!(!oai.explicit_breakpoints);
    assert!(oai.supports_cache_key);

    let p_ant = Provider::from_config(&ProviderConfig::Anthropic {
        auth: AnthropicAuth::ApiKey {
            api_key: "key".into(),
        },
        model: "claude-opus-5-5".into(),
        base_url: None,
    })
    .unwrap();
    let ant = p_ant.cache_policy(None);
    assert_eq!(ant.pre_expiry_idle, Some(Duration::from_secs(255)));
    assert!(!ant.compact_tools_off);
    assert!(ant.preserve_thinking_on_compact);
    assert!(ant.explicit_breakpoints);
    assert!(!ant.supports_cache_key);

    let p_or = Provider::from_config(&ProviderConfig::OpenRouter {
        model: "anthropic/claude-sonnet-4.5".into(),
        api_key: "key".into(),
        base_url: None,
    })
    .unwrap();
    assert_eq!(p_or.cache_policy(None), CachePolicy::anthropic());
    assert_eq!(
        p_or.cache_policy(Some("openai/gpt-5.1")),
        CachePolicy::openai()
    );

    let p_vercel = Provider::from_config(&ProviderConfig::Vercel {
        model: "openai/gpt-5.1".into(),
        api_key: "key".into(),
        base_url: None,
    })
    .unwrap();
    assert_eq!(p_vercel.cache_policy(None), CachePolicy::openai());
    assert_eq!(
        p_vercel.cache_policy(Some("anthropic/claude-opus-4.5")),
        CachePolicy::anthropic()
    );
}

#[test]
fn compact_request_adapts_per_provider_policy_and_forwards_openai_cache_key() {
    let compact_req = CompactRequest {
        prefix_messages: vec![
            Message::new("s1", Role::System, "Be brief."),
            Message::new("u1", Role::User, "Earlier question"),
            Message::new("a1", Role::Assistant, "Earlier answer"),
        ],
        prompt: "Summarize durable facts.".into(),
        tools: Some(vec![ToolDefinition {
            name: "read_file".into(),
            description: "Read a file".into(),
            parameters: json!({ "type": "object", "properties": {} }),
        }]),
        model: Some("claude-opus-5-5".into()),
        thinking_level: ThinkingLevel::Medium,
        prompt_cache_key: Some("sess-42".into()),
        temperature: Some(0.2),
    };

    // Anthropic: keeps tool_choice untouched, preserves thinking, sets trailing cache_breakpoint.
    let ant_chat = compact_req.to_chat(CachePolicy::anthropic());
    assert!(!ant_chat.tools_off);
    assert_eq!(ant_chat.thinking_level, Some(ThinkingLevel::Medium));
    assert_eq!(ant_chat.prompt_cache_key, None);
    assert_eq!(ant_chat.messages[2].cache_breakpoint, Some(true));
    assert!(
        ant_chat
            .messages
            .last()
            .unwrap()
            .content
            .contains("Do not call any tools")
    );
    let ant_body = claude::build_request_body(&ant_chat, "claude-opus-5-5", false);
    assert!(ant_body.get("tool_choice").is_none());
    assert_eq!(ant_body["thinking"]["budget_tokens"], 8192);

    // OpenAI: keeps tools[] + sets tool_choice="none", preserves reasoning effort, stamps cache key.
    let oai_chat = compact_req.to_chat(CachePolicy::openai());
    assert!(oai_chat.tools_off);
    assert_eq!(oai_chat.thinking_level, Some(ThinkingLevel::Medium));
    assert_eq!(oai_chat.prompt_cache_key.as_deref(), Some("sess-42"));
    assert_eq!(oai_chat.messages[2].cache_breakpoint, None);
    let oai_body = openai::build_request_body(&oai_chat, "gpt-6.3-astra");
    assert_eq!(oai_body["tool_choice"], "none");
    assert_eq!(oai_body["reasoning"]["effort"], "medium");
    assert_eq!(oai_body["prompt_cache_key"], "sess-42");

    // OpenRouter / chat_completions forwards prompt_cache_key for openai/* models only.
    let or_oai_body = chat_completions::build_request_body(&oai_chat, "openai/gpt-5.1");
    assert_eq!(or_oai_body["prompt_cache_key"], "sess-42");
    assert_eq!(or_oai_body["tool_choice"], "none");

    let or_ant_body =
        chat_completions::build_request_body(&ant_chat, "anthropic/claude-sonnet-4.5");
    assert!(or_ant_body.get("prompt_cache_key").is_none());
    assert!(or_ant_body.get("tool_choice").is_none());
}

#[test]
fn usage_normalizes_total_input_and_cache_hit_rate_across_providers() {
    // Anthropic: input_tokens excludes cache_read and cache_creation; normalized prompt_tokens
    // represents total input tokens so cache_hit_rate is consistent across all providers.
    let mut claude_state = claude::StreamState::default();
    let _ = claude_state.handle_event(&SseEvent {
        event: Some("message_start".into()),
        data: json!({
            "message": {
                "usage": {
                    "input_tokens": 200,
                    "cache_read_input_tokens": 1600,
                    "cache_creation_input_tokens": 200
                }
            }
        })
        .to_string(),
    });
    let _ = claude_state.handle_event(&SseEvent {
        event: Some("message_delta".into()),
        data: json!({ "delta": { "stop_reason": "end_turn" }, "usage": { "output_tokens": 50 } })
            .to_string(),
    });
    let ControlFlow::Break(claude_done) = claude_state.handle_event(&SseEvent {
        event: Some("message_stop".into()),
        data: "{}".into(),
    }) else {
        panic!("expected message_stop break");
    };
    let cu = claude_done.usage.unwrap();
    assert_eq!(cu.prompt_tokens, 2000);
    assert_eq!(cu.completion_tokens, 50);
    assert_eq!(cu.total_tokens, 2050);
    assert_eq!(cu.cache_read_tokens, Some(1600));
    assert_eq!(cu.cache_write_tokens, Some(200));
    assert!((cu.cache_hit_rate().unwrap() - 0.8).abs() < 1e-6);

    // OpenAI Responses API: input_tokens already includes cached_tokens.
    let mut oai_state = openai::StreamState::default();
    let ControlFlow::Break(oai_done) = oai_state.handle_event(&SseEvent {
        event: Some("response.completed".into()),
        data: json!({
            "response": {
                "usage": {
                    "input_tokens": 1000,
                    "output_tokens": 100,
                    "total_tokens": 1100,
                    "input_tokens_details": { "cached_tokens": 750 }
                }
            }
        })
        .to_string(),
    }) else {
        panic!("expected response.completed break");
    };
    let ou = oai_done.usage.unwrap();
    assert_eq!(ou.prompt_tokens, 1000);
    assert_eq!(ou.cache_read_tokens, Some(750));
    assert!((ou.cache_hit_rate().unwrap() - 0.75).abs() < 1e-6);

    // OpenRouter Chat Completions: parses both cached_tokens and cache_write_tokens.
    let mut or_state = chat_completions::StreamState::default();
    let _ = or_state.handle_event(&SseEvent {
        event: None,
        data: json!({
            "choices": [{ "delta": { "content": "ok" }, "finish_reason": "stop" }],
            "usage": {
                "prompt_tokens": 500,
                "completion_tokens": 20,
                "total_tokens": 520,
                "prompt_tokens_details": { "cached_tokens": 400, "cache_write_tokens": 50 }
            }
        })
        .to_string(),
    });
    let ControlFlow::Break(or_done) = or_state.handle_event(&SseEvent {
        event: None,
        data: "[DONE]".into(),
    }) else {
        panic!("expected [DONE] break");
    };
    let oru = or_done.usage.unwrap();
    assert_eq!(oru.cache_read_tokens, Some(400));
    assert_eq!(oru.cache_write_tokens, Some(50));
    assert!((oru.cache_hit_rate().unwrap() - 0.8).abs() < 1e-6);
}
