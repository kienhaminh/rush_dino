use super::*;
use rushdino_common::models::{Message, Role};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn custom_responses_endpoint_receives_requested_temperature() {
    for model in ["gpt-6.1-terra", "gpt-4.1"] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let body_start = loop {
                let mut buffer = [0; 4096];
                let n = stream.read(&mut buffer).await.unwrap();
                assert_ne!(n, 0, "request ended before headers");
                request.extend_from_slice(&buffer[..n]);
                if let Some(start) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                    break start + 4;
                }
            };
            let headers = String::from_utf8_lossy(&request[..body_start]);
            let length: usize = headers
                .lines()
                .find_map(|line| {
                    let (key, value) = line.split_once(':')?;
                    key.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().unwrap())
                })
                .expect("content length");
            while request.len() - body_start < length {
                let mut buffer = [0; 4096];
                let n = stream.read(&mut buffer).await.unwrap();
                assert_ne!(n, 0, "request ended before body");
                request.extend_from_slice(&buffer[..n]);
            }
            let body: serde_json::Value =
                serde_json::from_slice(&request[body_start..body_start + length]).unwrap();
            let response_body = concat!(
                "data: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\n",
                "data: {\"type\":\"response.completed\"}\n\n",
            );
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response_body.len(), response_body
            );
            stream.write_all(response.as_bytes()).await.unwrap();
            body
        });
        let provider = ResponsesProvider::new(
            format!("http://127.0.0.1:{port}"),
            "gpt-4.1".into(),
            None,
            Some("openai".into()),
            false,
        );
        let response = provider
            .chat(ChatRequest {
                messages: vec![Message::new("user", Role::User, "Hello")],
                tools: None,
                temperature: Some(0.2),
                max_tokens: None,
                model: Some(model.into()),
                thinking_level: None,
                prompt_cache_key: None,
                system_layers: None,
                mcp_bridge: None,
                cli_sandbox: Default::default(),
                tools_off: false,
            })
            .await
            .unwrap();
        assert_eq!(response.content, "ok");
        let body = server.await.unwrap();
        assert_eq!(body["model"], model);
        assert!((body["temperature"].as_f64().unwrap() - 0.2).abs() < 0.000_001);
    }
}
