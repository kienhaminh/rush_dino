use std::time::Duration;

use rushdino_common::models::{Message, Role};
use rushdino_providers::{
    types::{AnthropicAuth, ChatRequest, ProviderConfig, ThinkingLevel, ToolDefinition},
    ProviderService,
};
use serde_json::Value;

// Reject an obsolete OAuth client on either transport, without leaking OAuth
// identity headers into API-key requests or losing the explicit model/effort.
#[tokio::test]
async fn claude_oauth_supports_current_models_on_chat_and_streaming() {
    for oauth in [true, false] {
        for streaming in [false, true] {
            let response = concat!(
                "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
                "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\n",
                "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"read-1\",\"name\":\"Read\"}}\n\n",
                "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"path\\\":\\\"config.json\\\"}\"}}\n\n",
                "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
                "data: {\"type\":\"message_stop\"}\n\n",
            );
            let (base, task, received) =
                super::openrouter_transport::spawn_sse_server(response).await;
            let auth = if oauth {
                AnthropicAuth::OAuth {
                    access_token: "test-token".into(),
                }
            } else {
                AnthropicAuth::ApiKey {
                    api_key: "test-key".into(),
                }
            };
            let provider = ProviderService::from_config(&ProviderConfig::Anthropic {
                model: "claude-opus-5-5".into(),
                auth,
                base_url: Some(base),
            })
            .unwrap();
            let request = ChatRequest {
                messages: vec![Message::new(String::new(), Role::User, "hi")],
                tools: Some(vec![ToolDefinition {
                    name: "read".into(),
                    description: "Read the requested file".into(),
                    parameters: serde_json::json!({"type":"object","properties":{"path":{"type":"string"}},"required":["path"]}),
                }]),
                temperature: None,
                max_tokens: Some(256),
                model: Some("claude-fable-5-2".into()),
                thinking_level: Some(ThinkingLevel::Low),
                prompt_cache_key: None,
                system_layers: Some(vec![
                    "Keep all safety rules.".into(),
                    "Keep AGENTS instructions.".into(),
                ]),
                mcp_bridge: None,
                cli_sandbox: Default::default(),
                tools_off: false,
            };
            let text = if streaming {
                let mut stream = provider.stream_chat(request).await.unwrap();
                let mut text = String::new();
                while let Some(chunk) = tokio::time::timeout(Duration::from_secs(5), stream.recv())
                    .await
                    .unwrap()
                {
                    assert!(chunk.error.is_none(), "{:?}", chunk.error);
                    for call in &chunk.tool_calls {
                        assert_eq!(call.name, if oauth { "read" } else { "Read" });
                        assert_eq!(call.arguments, serde_json::json!({"path":"config.json"}));
                    }
                    text.push_str(&chunk.delta);
                }
                text
            } else {
                let reply = provider.chat(request).await.unwrap();
                assert_eq!(reply.tool_calls.len(), 1);
                assert_eq!(
                    reply.tool_calls[0].name,
                    if oauth { "read" } else { "Read" }
                );
                assert_eq!(reply.tool_calls[0].id, "read-1");
                reply.content
            };
            assert_eq!(text, "hello");
            let raw = received.await.unwrap();
            task.await.unwrap();
            let (head, body) = raw.split_once("\r\n\r\n").unwrap();
            assert!(head.starts_with(if oauth {
                "POST /v1/messages?beta=true "
            } else {
                "POST /v1/messages "
            }));
            let headers: std::collections::HashMap<_, _> = head
                .lines()
                .filter_map(|line| line.split_once(':'))
                .map(|(key, value)| (key.to_ascii_lowercase(), value.trim()))
                .collect();
            assert_eq!(headers["anthropic-version"], "2023-06-01");
            if oauth {
                assert_eq!(headers["authorization"], "Bearer test-token");
                assert!(!headers.contains_key("x-api-key"));
                assert_eq!(headers["x-app"], "cli");
                assert!(headers["anthropic-beta"].contains("oauth-2025-04-20"));
                let version: Vec<u32> = headers["user-agent"]
                    .strip_prefix("claude-cli/")
                    .unwrap()
                    .split('.')
                    .map(|part| part.parse().unwrap())
                    .collect();
                assert!(
                    version.as_slice() >= [2, 1, 322].as_slice(),
                    "Opus/Fable reject this OAuth client: {}",
                    headers["user-agent"]
                );
            } else {
                assert_eq!(headers["x-api-key"], "test-key");
                for key in ["authorization", "anthropic-beta", "x-app", "user-agent"] {
                    assert!(!headers.contains_key(key), "unexpected OAuth header {key}");
                }
            }
            let body: Value = serde_json::from_str(body).unwrap();
            assert_eq!(body["model"], "claude-fable-5-2");
            assert_eq!(body["stream"], true);
            assert_eq!(body["thinking"]["type"], "adaptive");
            assert_eq!(body["output_config"]["effort"], "low");
            assert_eq!(
                body["tools"][0]["name"],
                if oauth { "Read" } else { "read" }
            );
            if oauth {
                assert_eq!(body["system"].as_array().unwrap().len(), 2);
                assert_eq!(
                    body["system"][1]["text"],
                    "Keep all safety rules.\n\nKeep AGENTS instructions."
                );
                assert_eq!(body["thinking"]["display"], "summarized");
                assert!(body["system"][0].get("cache_control").is_none());
                for block in [
                    &body["system"][1],
                    &body["tools"][0],
                    &body["messages"][0]["content"][0],
                ] {
                    assert_eq!(block["cache_control"]["type"], "ephemeral");
                }
                assert_eq!(body["system"][1]["cache_control"]["ttl"], "1h");
                assert_eq!(body["tools"][0]["cache_control"]["ttl"], "1h");
                assert_eq!(body["tools"][0]["eager_input_streaming"], true);
            } else {
                assert_eq!(body["tools"][0]["cache_control"]["type"], "ephemeral");
                assert_eq!(body["tools"][0]["cache_control"]["ttl"], "1h");
            }
        }
    }
}

#[tokio::test]
async fn tool_round_preserves_native_blocks_and_result_ids() {
    use rushdino_common::models::ToolCall;
    use serde_json::json;
    let native = json!([
        {"type":"thinking","thinking":"","signature":"opaque-signature"},
        {"type":"redacted_thinking","data":"opaque-redacted"},
        {"type":"text","text":"Checking."},
        {"type":"tool_use","id":"call-a","name":"Read","input":{"path":"a"}},
        {"type":"tool_use","id":"call-b","name":"Read","input":{"path":"b"}}
    ]);
    let mut assistant =
        serde_json::to_value(Message::new("assistant", Role::Assistant, "Checking.")).unwrap();
    assistant["anthropic_content"] = native.clone();
    let mut assistant: Message = serde_json::from_value(assistant).unwrap();
    assistant.tool_calls = Some(vec![
        ToolCall {
            id: "call-a".into(),
            name: "read".into(),
            arguments: json!({"path":"a"}),
        },
        ToolCall {
            id: "call-b".into(),
            name: "read".into(),
            arguments: json!({"path":"b"}),
        },
    ]);
    for native_history in [true, false] {
        let mut assistant = assistant.clone();
        if !native_history {
            let mut value = serde_json::to_value(&assistant).unwrap();
            value.as_object_mut().unwrap().remove("anthropic_content");
            assistant = serde_json::from_value(value).unwrap();
        }
        let (base, task, received) =
            super::openrouter_transport::spawn_sse_server("data: {\"type\":\"message_stop\"}\n\n")
                .await;
        let provider = ProviderService::from_config(&ProviderConfig::Anthropic {
            model: "claude-sonnet-4-6".into(),
            auth: AnthropicAuth::OAuth {
                access_token: "fixture".into(),
            },
            base_url: Some(base),
        })
        .unwrap();
        provider
            .chat(ChatRequest {
                messages: vec![
                    Message::new("u", Role::User, "Read both"),
                    assistant,
                    Message::new("call-a", Role::Tool, "alpha"),
                    Message::new("call-b", Role::Tool, "beta"),
                ],
                tools: None,
                temperature: None,
                max_tokens: Some(256),
                model: None,
                thinking_level: Some(ThinkingLevel::Low),
                prompt_cache_key: None,
                system_layers: None,
                mcp_bridge: None,
                cli_sandbox: Default::default(),
                tools_off: false,
            })
            .await
            .unwrap();
        let raw = received.await.unwrap();
        task.await.unwrap();
        let body: Value = serde_json::from_str(raw.split_once("\r\n\r\n").unwrap().1).unwrap();
        if native_history {
            assert_eq!(body["messages"][1]["content"], native);
        } else {
            assert_eq!(body["messages"][1]["content"][1], native[3]);
            assert_eq!(body["messages"][1]["content"][2], native[4]);
        }
        assert_eq!(
            body["messages"][2]["content"][0],
            json!({"type":"tool_result","tool_use_id":"call-a","content":"alpha"})
        );
        assert_eq!(body["messages"][2]["content"][1]["tool_use_id"], "call-b");
        assert_eq!(body["messages"][2]["content"][1]["content"], "beta");
    }
}

#[tokio::test]
async fn streaming_retains_empty_signed_and_redacted_thinking_in_provider_order() {
    use serde_json::json;
    let events = [
        json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig-"}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"part2"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"content_block_start","index":1,"content_block":{"type":"redacted_thinking","data":"opaque-data"}}),
        json!({"type":"content_block_stop","index":1}),
        json!({"type":"content_block_start","index":2,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":"Checking."}}),
        json!({"type":"content_block_stop","index":2}),
        json!({"type":"content_block_start","index":3,"content_block":{"type":"thinking","thinking":"","signature":""}}),
        json!({"type":"content_block_delta","index":3,"delta":{"type":"thinking_delta","thinking":"summary"}}),
        json!({"type":"content_block_delta","index":3,"delta":{"type":"signature_delta","signature":"second"}}),
        json!({"type":"content_block_stop","index":3}),
        json!({"type":"content_block_start","index":4,"content_block":{"type":"tool_use","id":"call-4","name":"Read","input":{}}}),
        json!({"type":"content_block_delta","index":4,"delta":{"type":"input_json_delta","partial_json":"{\"path\":"}}),
        json!({"type":"content_block_delta","index":4,"delta":{"type":"input_json_delta","partial_json":"\"fixture\"}"}}),
        json!({"type":"content_block_stop","index":4}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
        json!({"type":"message_stop"}),
    ];
    let sse = events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect::<String>();
    let (base, task, received) = super::openrouter_transport::spawn_sse_server(&sse).await;
    let provider = ProviderService::from_config(&ProviderConfig::Anthropic {
        model: "claude-sonnet-4-6".into(),
        auth: AnthropicAuth::OAuth {
            access_token: "fixture".into(),
        },
        base_url: Some(base),
    })
    .unwrap();
    let request =
        serde_json::from_value(json!({"messages":[Message::new("u",Role::User,"inspect")]}))
            .unwrap();
    let response = provider.chat(request).await.unwrap();
    received.await.unwrap();
    task.await.unwrap();
    assert_eq!(response.thinking.as_deref(), Some("summary"));
    assert_eq!(response.content, "Checking.");
    assert_eq!(
        response.anthropic_content.unwrap(),
        vec![
            json!({"type":"thinking","thinking":"","signature":"sig-part2"}),
            json!({"type":"redacted_thinking","data":"opaque-data"}),
            json!({"type":"text","text":"Checking."}),
            json!({"type":"thinking","thinking":"summary","signature":"second"}),
            json!({"type":"tool_use","id":"call-4","name":"Read","input":{"path":"fixture"}}),
        ]
    );
}

#[tokio::test]
async fn incomplete_streamed_tool_json_recovers_only_at_output_limit() {
    use serde_json::json;
    for reason in ["max_tokens", "tool_use"] {
        let events = [
            json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"call-0","name":"Read","input":{}}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\":"}}),
            json!({"type":"content_block_stop","index":0}),
            json!({"type":"message_delta","delta":{"stop_reason":reason}}),
            json!({"type":"message_stop"}),
        ];
        let sse = events
            .iter()
            .map(|event| format!("data: {event}\n\n"))
            .collect::<String>();
        let (base, task, received) = super::openrouter_transport::spawn_sse_server(&sse).await;
        let provider = ProviderService::from_config(&ProviderConfig::Anthropic {
            model: "claude-sonnet-4-6".into(),
            auth: AnthropicAuth::OAuth {
                access_token: "fixture".into(),
            },
            base_url: Some(base),
        })
        .unwrap();
        let result = provider
            .chat(
                serde_json::from_value(
                    json!({"messages":[Message::new("u",Role::User,"inspect")]}),
                )
                .unwrap(),
            )
            .await;
        received.await.unwrap();
        task.await.unwrap();
        if reason == "max_tokens" {
            let response = result.expect("output limit must reach the agent continuation path");
            assert_eq!(response.finish_reason, "max_tokens");
            assert!(response
                .anthropic_content
                .unwrap()
                .iter()
                .all(|block| block["type"] != "tool_use"));
        } else {
            assert!(result
                .unwrap_err()
                .to_string()
                .contains("invalid Anthropic tool input"));
        }
    }
}
