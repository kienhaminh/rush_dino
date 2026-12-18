use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn collected_stream_preserves_anthropic_stop_reason() {
    for reason in ["end_turn", "max_tokens", "tool_use"] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let body = format!("data: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"{reason}\"}}}}\n\ndata: {{\"type\":\"message_stop\"}}\n\n");
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut request = [0; 8192];
            let _ = socket.read(&mut request).await;
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            socket.write_all(response.as_bytes()).await.unwrap();
        });
        let provider = AnthropicProvider::new(
            "model".into(),
            AnthropicAuth::ApiKey {
                api_key: "test".into(),
            },
        )
        .with_base_url(Some(format!("http://{address}")));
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
            .await
            .unwrap();
        let response = ChatResponse::collect(stream).await.unwrap();
        server.await.unwrap();
        assert_eq!(response.finish_reason, reason);
    }
}
