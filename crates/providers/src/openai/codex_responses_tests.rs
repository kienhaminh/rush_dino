use super::*;
use rushdino_common::models::{Message, Role};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A token whose payload names the ChatGPT account, as the sign-in token does.
fn token() -> String {
    let payload = URL_SAFE_NO_PAD
        .encode(json!({JWT_AUTH_CLAIM: {"chatgpt_account_id": "acct"}}).to_string());
    format!("e30.{payload}.sig")
}

/// The raw HTTP request one Codex call sends, read by a server that then fails it.
async fn sent(prompt_cache_key: Option<&str>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut provider = CodexResponsesProvider::new("gpt-6-luna".into(), token());
    provider.url = format!("http://{}/responses", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut raw = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let read = socket.read(&mut buffer).await.unwrap();
            raw.extend_from_slice(&buffer[..read]);
            let text = String::from_utf8_lossy(&raw).to_string();
            if let Some(end) = text.find("\r\n\r\n") {
                let length: usize = text[..end]
                    .lines()
                    .find_map(|line| {
                        line.to_ascii_lowercase()
                            .strip_prefix("content-length:")
                            .map(|n| n.trim().parse().unwrap())
                    })
                    .unwrap_or(0);
                if raw.len() >= end + 4 + length {
                    break;
                }
            }
            if read == 0 {
                break;
            }
        }
        socket
            .write_all(b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\n\r\n")
            .await
            .unwrap();
        String::from_utf8_lossy(&raw).to_string()
    });
    let request = ChatRequest {
        messages: vec![
            Message::new("s", Role::System, "You are Dino."),
            Message::new("u", Role::User, "hi"),
        ],
        tools: None,
        temperature: None,
        max_tokens: None,
        model: None,
        thinking_level: None,
        prompt_cache_key: prompt_cache_key.map(str::to_owned),
        system_layers: None,
    };
    let _ = provider.chat(request).await;
    server.await.unwrap()
}

#[tokio::test]
async fn a_conversation_keeps_its_calls_on_one_prompt_cache() {
    let keyed = sent(Some("conv-1")).await.to_ascii_lowercase();
    assert!(keyed.contains("\r\nsession_id: conv-1\r\n"), "{keyed}");
    assert!(keyed.contains("\"prompt_cache_key\":\"conv-1\""), "{keyed}");

    let unkeyed = sent(None).await.to_ascii_lowercase();
    assert!(!unkeyed.contains("session_id:"), "{unkeyed}");
    assert!(!unkeyed.contains("prompt_cache_key"), "{unkeyed}");
}
