use super::*;
use crate::types::ToolDefinition;
use rushdino_common::models::{Message, Role};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Spawn a minimal HTTP/SSE mock server on a random port.
/// Returns the base URL (e.g. "http://127.0.0.1:PORT").
async fn spawn_sse_server(sse_body: String) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let _ = stream.read(&mut buf).await;
        let content_length = sse_body.len();
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {content_length}\r\nConnection: close\r\n\r\n{sse_body}"
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    });
    format!("http://127.0.0.1:{port}")
}

fn user_message(content: &str) -> Message {
    Message::new(String::new(), Role::User, content)
}

fn simple_request(content: &str) -> ChatRequest {
    ChatRequest {
        messages: vec![user_message(content)],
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
    }
}

#[tokio::test]
async fn stream_chat_captures_usage_from_sse_usage_event() {
    let sse_body = concat!(
        "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hi\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5,\"total_tokens\":15}}\n\n",
        "data: [DONE]\n\n",
    ).to_owned();

    let base_url = spawn_sse_server(sse_body).await;
    let provider = CompletionsProvider::new(base_url, "gpt-4o".to_owned(), None, None);

    let response = provider.chat(simple_request("Hello")).await.unwrap();

    assert_eq!(response.content, "Hi");
    let usage = response
        .usage
        .expect("usage must be populated when provided in SSE stream");
    assert_eq!(usage.prompt_tokens, 10);
    assert_eq!(usage.completion_tokens, 5);
    assert_eq!(usage.total_tokens, 15);
}

#[test]
fn action_variant_tool_schemas_use_non_strict_conversion() {
    let tool = ToolDefinition {
        name: "agent_team".into(),
        description: "Manage teammates".into(),
        parameters: json!({"type":"object","properties":{"action":{"type":"string"}},"oneOf":[{"required":["action"]}]}),
    };
    let compat = CompletionsProvider::new(
        "https://api.openai.com/v1".into(),
        "gpt-4o".into(),
        None,
        None,
    )
    .detect_compat();
    let converted =
        crate::openai::completions_body::convert_tools(std::slice::from_ref(&tool), &compat);
    assert_eq!(converted[0]["function"]["strict"], false);
    assert_eq!(converted[0]["function"]["parameters"], tool.parameters);
}

#[tokio::test]
async fn stream_chat_preserves_utf8_across_chunk_splits_and_accumulates_tool_args() {
    let sse_body = concat!(
        "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hello 🦀\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\" 世界\"},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"echo\",\"arguments\":\"{\\\"text\\\":\\\"\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"x\",\"object\":\"chat.completion.chunk\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"🦀\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n",
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0u8; 8192];
        let _ = stream.read(&mut buf).await;
        let bytes = sse_body.as_bytes();
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
        );
        stream.write_all(header.as_bytes()).await.unwrap();
        for piece in bytes.chunks(5) {
            stream.write_all(piece).await.unwrap();
            stream.flush().await.unwrap();
            tokio::task::yield_now().await;
        }
    });

    let provider = CompletionsProvider::new(
        format!("http://127.0.0.1:{port}"),
        "gpt-4o".to_owned(),
        None,
        None,
    );
    let response = provider.chat(simple_request("Hello")).await.unwrap();
    server.await.unwrap();

    assert_eq!(response.content, "Hello 🦀 世界");
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].name, "echo");
    assert_eq!(response.tool_calls[0].arguments, json!({"text": "🦀"}));
}
