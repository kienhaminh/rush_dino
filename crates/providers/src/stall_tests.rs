use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::{
    types::{AnthropicAuth, ChatRequest, ChatResponse, OpenAIAuth, ProviderConfig},
    ProviderService,
};

#[derive(Clone, Copy, Debug)]
enum Protocol {
    Completions,
    Responses,
    Anthropic,
}

impl Protocol {
    fn provider(self, base: String) -> ProviderService {
        let config = match self {
            Self::Completions => ProviderConfig::OpenRouter {
                model: "model".into(),
                api_key: "fixture".into(),
                base_url: Some(base),
            },
            Self::Responses => ProviderConfig::OpenAI {
                model: "gpt-6-test".into(),
                auth: OpenAIAuth::Codex {
                    access_token: "fixture".into(),
                },
                base_url: Some(base),
            },
            Self::Anthropic => ProviderConfig::Anthropic {
                model: "model".into(),
                auth: AnthropicAuth::ApiKey {
                    api_key: "fixture".into(),
                },
                base_url: Some(base),
            },
        };
        ProviderService::from_config(&config).unwrap()
    }

    fn text(self) -> Value {
        match self {
            Self::Completions => json!({"choices":[{"delta":{"content":"partial"}}]}),
            Self::Responses => json!({"type":"response.output_text.delta","delta":"partial"}),
            Self::Anthropic => {
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"partial"}})
            }
        }
    }

    fn tool(self, step: u64) -> Value {
        let part = match step {
            0 => "{",
            1 => "\"x\":",
            _ => "1}",
        };
        match (self, step) {
            (Self::Completions, _) => {
                json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":if step == 0 { "call" } else { "" },"function":{"name":if step == 0 { "lookup" } else { "" },"arguments":part}}]}}]})
            }
            (Self::Responses, 0) => {
                json!({"type":"response.output_item.added","item":{"type":"function_call","id":"item","call_id":"call","name":"lookup"}})
            }
            (Self::Responses, _) => {
                json!({"type":"response.function_call_arguments.delta","item_id":"item","delta":if step == 1 { "{\"x\":" } else { part }})
            }
            (Self::Anthropic, 0) => {
                json!({"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"call","name":"lookup","input":{}}})
            }
            (Self::Anthropic, _) => {
                json!({"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":if step == 1 { "{\"x\":" } else { part }}})
            }
        }
    }

    fn thinking(self) -> Value {
        match self {
            Self::Completions => json!({"choices":[{"delta":{"reasoning_content":"thinking"}}]}),
            Self::Responses => {
                json!({"type":"response.reasoning_summary_text.delta","delta":"thinking"})
            }
            Self::Anthropic => {
                json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"thinking"}})
            }
        }
    }

    fn done(self) -> String {
        match self {
            Self::Completions => "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n".into(),
            Self::Responses => "data: {\"type\":\"response.output_item.done\",\"item\":{\"type\":\"function_call\",\"id\":\"item\",\"call_id\":\"call\",\"arguments\":\"\"}}\n\ndata: {\"type\":\"response.completed\"}\n\n".into(),
            Self::Anthropic => "data: {\"type\":\"content_block_stop\",\"index\":0}\n\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"}}\n\ndata: {\"type\":\"message_stop\"}\n\n".into(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Scenario {
    NoHeaders,
    DelayedHeaders,
    Heartbeats,
    MidStream,
    ToolProgress,
    ThinkingProgress,
}

async fn exercise(protocol: Protocol, scenario: Scenario) {
    // Keep virtual time under test control while real loopback I/O is in flight.
    let busy = tokio::spawn(async {
        loop {
            tokio::task::yield_now().await;
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider = protocol.provider(format!("http://{}", listener.local_addr().unwrap()));
    let upstream = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = [0; 16384];
        let _ = socket.read(&mut bytes).await.unwrap();
        if matches!(scenario, Scenario::NoHeaders) {
            std::future::pending::<()>().await;
        }
        if matches!(scenario, Scenario::DelayedHeaders) {
            tokio::time::sleep(Duration::from_secs(90)).await;
        }
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
        for tick in 0..40 {
            let body = match scenario {
                Scenario::MidStream if tick == 0 => format!("data: {}\n\n", protocol.text()),
                Scenario::ToolProgress if tick % 6 == 0 && tick < 18 => {
                    format!("data: {}\n\n", protocol.tool(tick / 6))
                }
                Scenario::ThinkingProgress if tick % 6 == 0 && tick < 18 => {
                    format!("data: {}\n\n", protocol.thinking())
                }
                Scenario::ToolProgress | Scenario::ThinkingProgress if tick == 18 => {
                    protocol.done()
                }
                _ => {
                    let metadata = match protocol {
                        Protocol::Completions => {
                            json!({"choices":[{"delta":{"role":"assistant"}}]})
                        }
                        Protocol::Responses => json!({"type":"response.in_progress"}),
                        Protocol::Anthropic => {
                            json!({"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"metadata"}})
                        }
                    };
                    format!(": keepalive\n\ndata: {{\"type\":\"ping\"}}\n\ndata: {metadata}\n\n")
                }
            };
            if socket.write_all(body.as_bytes()).await.is_err() {
                break;
            }
            if matches!(
                scenario,
                Scenario::ToolProgress | Scenario::ThinkingProgress
            ) && tick == 18
            {
                // A terminal event ends the model response without waiting for TCP EOF.
                std::future::pending::<()>().await;
            }
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    });
    let start = tokio::time::Instant::now();
    let call = tokio::spawn(async move {
        let stream = provider
            .stream_chat(ChatRequest {
                messages: vec![],
                tools: None,
                temperature: None,
                max_tokens: None,
                model: None,
                thinking_level: None,
                prompt_cache_key: None,
                system_layers: None,
                mcp_bridge: None,
                cli_sandbox: Default::default(),
                tools_off: false,
            })
            .await?;
        ChatResponse::collect(stream).await
    });
    for _ in 0..250 {
        // Let socket readiness and parsers catch up before moving the clock.
        for _ in 0..128 {
            tokio::task::yield_now().await;
        }
        if call.is_finished() {
            break;
        }
        tokio::time::advance(Duration::from_secs(1)).await;
    }
    let finished = call.is_finished();
    upstream.abort();
    busy.abort();
    assert!(
        finished,
        "{protocol:?}/{scenario:?}: provider stayed pending"
    );
    let result = call.await.unwrap();
    if matches!(scenario, Scenario::ThinkingProgress) {
        let response = result.unwrap();
        assert!(response.tool_calls.is_empty());
        assert!(response.total_ms.unwrap() >= 180_000);
    } else if matches!(scenario, Scenario::ToolProgress) {
        let response = result.unwrap();
        assert_eq!(response.tool_calls.len(), 1, "{protocol:?}");
        assert_eq!(response.tool_calls[0].name, "lookup");
        assert_eq!(response.tool_calls[0].arguments, json!({"x":1}));
    } else {
        assert!(
            start.elapsed() <= Duration::from_secs(125),
            "{protocol:?}/{scenario:?}: first-content budget restarted after headers"
        );
        let rushdino_common::AppError::ProviderFailed(failure) = result.unwrap_err() else {
            panic!("untyped failure")
        };
        assert_eq!(
            failure.kind.as_str(),
            if matches!(scenario, Scenario::MidStream) {
                "stream_stalled"
            } else {
                "first_signal_timeout"
            },
            "{protocol:?}/{scenario:?}: {failure:?}"
        );
        assert!(failure.message.contains("not replayed"), "{failure:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn provider_stalls_ignore_heartbeats_but_accept_partial_tool_progress() {
    for protocol in [
        Protocol::Completions,
        Protocol::Responses,
        Protocol::Anthropic,
    ] {
        for scenario in [
            Scenario::NoHeaders,
            Scenario::DelayedHeaders,
            Scenario::Heartbeats,
            Scenario::MidStream,
            Scenario::ToolProgress,
            Scenario::ThinkingProgress,
        ] {
            exercise(protocol, scenario).await;
        }
    }
}
