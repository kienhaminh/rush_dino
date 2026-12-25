use super::*;
use crate::types::ChatRequest;
use rushdino_common::models::{Message, Role};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn user_message(text: &str) -> Message {
    Message::new("user-1", Role::User, text)
}

fn system_message(text: &str) -> Message {
    Message::new("system-1", Role::System, text)
}

// -----------------------------------------------------------------------
// Empty-input guard
// -----------------------------------------------------------------------

/// Captures the full HTTP JSON body sent to the mock Responses endpoint.
async fn capture_responses_request_body(request: ChatRequest) -> serde_json::Value {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (body_tx, mut body_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(1);
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut chunk).await.expect("read request headers");
            assert!(n > 0, "client closed before sending HTTP headers");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_ascii_lowercase();
        let content_length: usize = headers
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse().ok())
            .expect("HTTP request must include Content-Length");
        while buf.len() - header_end < content_length {
            let n = stream.read(&mut chunk).await.expect("read request body");
            assert!(n > 0, "client closed before sending full request body");
            buf.extend_from_slice(&chunk[..n]);
        }
        let _ = body_tx
            .send(buf[header_end..header_end + content_length].to_vec())
            .await;
        let response_body = concat!(
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"ok\"}\n\n",
            "data: {\"type\":\"response.completed\"}\n\n",
        );
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response_body.len(),
            response_body
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    });

    let provider = ResponsesProvider::new(
        format!("http://127.0.0.1:{port}"),
        "gpt-4o".to_owned(),
        None,
        None,
        false,
    );
    let _ = provider.chat(request).await;

    let raw = body_rx.recv().await.expect("should receive request body");
    serde_json::from_slice(&raw).expect("request body must be valid JSON")
}

/// Responses API does not reject empty conversations, and normal ones do not get a synthetic turn.
#[tokio::test]
async fn empty_input_guard_only_injects_continue_when_input_is_empty() {
    let empty_body = capture_responses_request_body(ChatRequest::default()).await;
    let empty_input = empty_body["input"]
        .as_array()
        .expect("input must be an array");
    assert!(
        !empty_input.is_empty(),
        "input must not be empty — guard should inject a user turn"
    );
    assert_eq!(empty_input[0]["role"], "user");
    assert_eq!(empty_input[0]["content"][0]["text"], "Continue.");

    let normal_body = capture_responses_request_body(ChatRequest {
        messages: vec![
            system_message("You are helpful."),
            user_message("What is 2+2?"),
        ],
        ..Default::default()
    })
    .await;
    let normal_input = normal_body["input"]
        .as_array()
        .expect("input must be an array");
    let has_continue = normal_input.iter().any(|entry| {
        entry["content"]
            .as_array()
            .and_then(|c| c.first())
            .and_then(|b| b["text"].as_str())
            == Some("Continue.")
    });
    assert!(
        !has_continue,
        "real conversation must not contain synthetic Continue. turn"
    );
}
