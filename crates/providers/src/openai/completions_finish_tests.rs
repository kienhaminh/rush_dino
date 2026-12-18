use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn chat_preserves_sse_finish_reason_and_tool_calls() {
    for reason in ["stop", "length", "content_filter", "tool_calls", "unknown"] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let tool_delta = if reason == "tool_calls" {
            r#"{"tool_calls":[{"index":0,"id":"call_1","function":{"name":"lookup","arguments":"{\"q\":\"x\"}"}}]}"#
        } else {
            r#"{"content":"answer"}"#
        };
        let terminal = if reason == "unknown" {
            "null".to_owned()
        } else {
            format!("\"{reason}\"")
        };
        let body = format!(
            "data: {{\"choices\":[{{\"delta\":{tool_delta},\"finish_reason\":null}}]}}\n\ndata: {{\"choices\":[{{\"delta\":{{}},\"finish_reason\":{terminal}}}]}}\n\ndata: [DONE]\n\n"
        );
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 8192];
            let _ = socket.read(&mut request).await;
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        let provider =
            CompletionsProvider::new(format!("http://{address}"), "model".into(), None, None);
        let response = provider
            .chat(ChatRequest {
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
            .await
            .unwrap();
        server.await.unwrap();
        assert_eq!(response.finish_reason, reason);
        if reason == "tool_calls" {
            assert_eq!(response.tool_calls.len(), 1);
            assert_eq!(response.tool_calls[0].name, "lookup");
            assert_eq!(
                response.tool_calls[0].arguments,
                serde_json::json!({"q":"x"})
            );
        } else {
            assert_eq!(response.content, "answer");
        }
    }
}
