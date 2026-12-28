use super::*;
use rushdino_common::models::{Message, Role};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A token whose payload names the ChatGPT account, as the sign-in token does.
fn token() -> String {
    let payload =
        URL_SAFE_NO_PAD.encode(json!({JWT_AUTH_CLAIM: {"chatgpt_account_id": "acct"}}).to_string());
    format!("e30.{payload}.sig")
}

#[test]
fn model_discovery_uses_the_chatgpt_account_and_codex_catalog() {
    let client = Client::new();
    let request = chatgpt_models_request(&client, &token())
        .unwrap()
        .build()
        .unwrap();
    assert_eq!(request.url().host_str(), Some("chatgpt.com"));
    assert_eq!(request.url().path(), "/backend-api/codex/models");
    assert!(request
        .url()
        .query_pairs()
        .any(|(key, value)| key == "client_version" && value == "0.177.1"));
    assert_eq!(request.headers()["chatgpt-account-id"], "acct");
    assert_eq!(
        request.headers()["authorization"],
        format!("Bearer {}", token())
    );
    assert!(chatgpt_models_request(&client, "invalid").is_err());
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
        mcp_bridge: None,
        cli_sandbox: Default::default(),
        tools_off: false,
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

#[test]
fn codex_audio_is_inline_for_user_and_correlated_tool_results() {
    use rushdino_common::models::{ToolCall, ToolImage, UserAttachment};
    use std::sync::Arc;

    let audio = UserAttachment::Audio {
        filename: "clip.mp3".into(),
        format: "mp3",
        mime_type: "audio/mpeg",
        data: Arc::from(&b"aud"[..]),
    };
    let mut user = Message::new("u", Role::User, "Check this edit");
    user.attachments.push(audio.clone());
    let id = "call-join|fc_1";
    let mut assistant = Message::new("a", Role::Assistant, "");
    assistant.tool_calls = Some(vec![ToolCall {
        id: id.into(),
        name: "video".into(),
        arguments: json!({"action": "review_joins"}),
    }]);
    let mut result = Message::new(id, Role::Tool, "join metadata");
    result.attachments.push(audio);
    result.tool_image = Some(ToolImage {
        mime_type: "image/png",
        data: Arc::from(&b"img"[..]),
        width: 1,
        height: 1,
    });
    let mut request: ChatRequest = serde_json::from_value(json!({"messages": []})).unwrap();
    request.model = Some("gpt-6.3-astra".into());
    request.messages = vec![user, assistant, result];
    let body = CodexResponsesProvider::new("gpt-6-luna".into(), token()).request_body(request);
    let input = &body["input"];
    let part = json!({"type":"input_audio", "audio_url":"data:audio/mpeg;base64,YXVk"});
    assert_eq!(input[0]["content"][1], part);
    assert_eq!(input[1]["call_id"], input[2]["call_id"]);
    assert_eq!(input[2]["type"], "function_call_output");
    assert_eq!(
        input[2]["output"],
        json!([
            {"type":"input_text", "text":"join metadata"},
            {"type":"input_image", "image_url":"data:image/png;base64,aW1n"},
            part,
        ])
    );
}

#[test]
fn request_body_prefers_system_layers_over_system_message() {
    let provider = CodexResponsesProvider::new(crate::catalog::DEFAULT_MAIN_MODEL.into(), token());
    let body = provider.request_body(ChatRequest {
        messages: vec![
            Message::new("s", Role::System, "fallback system"),
            Message::new("u", Role::User, "hi"),
        ],
        tools: None,
        temperature: None,
        max_tokens: None,
        model: None,
        thinking_level: Some(crate::types::ThinkingLevel::Max),
        prompt_cache_key: None,
        system_layers: Some(vec!["layer one".into(), "layer two".into()]),
        mcp_bridge: None,
        cli_sandbox: Default::default(),
        tools_off: false,
    });
    assert_eq!(body["model"], "gpt-6.3-astra");
    assert_eq!(body["reasoning"]["effort"], "max");
    assert_eq!(body["instructions"], "layer one\n\nlayer two");
}

#[tokio::test]
async fn codex_profile_resolves_token_from_token_provider() {
    #[derive(Debug)]
    struct StaticProvider(String);

    #[async_trait::async_trait]
    impl crate::types::TokenProvider for StaticProvider {
        async fn valid_token(&self) -> Result<String> {
            Ok(self.0.clone())
        }
    }

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut provider = CodexResponsesProvider::with_auth(
        "gpt-6-luna".into(),
        OpenAIAuth::CodexProfile {
            token_provider: std::sync::Arc::new(StaticProvider(token())),
        },
    );
    provider.url = format!("http://{}/responses", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        socket
            .write_all(b"HTTP/1.1 500 Internal Server Error\r\ncontent-length: 0\r\n\r\n")
            .await
            .unwrap();
        String::from_utf8_lossy(&buf[..n]).to_string()
    });
    let _ = provider
        .chat(ChatRequest {
            messages: vec![Message::new("u", Role::User, "hi")],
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
        .await;
    let raw = server.await.unwrap();
    assert!(raw.to_ascii_lowercase().contains("authorization: bearer "));
}

#[test]
fn extract_account_id_caches_by_token_hash_and_distinguishes_tokens() {
    let payload_a = URL_SAFE_NO_PAD
        .encode(json!({JWT_AUTH_CLAIM: {"chatgpt_account_id": "acct-a"}}).to_string());
    let payload_b = URL_SAFE_NO_PAD
        .encode(json!({JWT_AUTH_CLAIM: {"chatgpt_account_id": "acct-b"}}).to_string());
    let tok_a = format!("e30.{payload_a}.sig");
    let tok_b = format!("e30.{payload_b}.sig");

    assert_eq!(extract_account_id(&tok_a).unwrap(), "acct-a");
    assert_eq!(extract_account_id(&tok_a).unwrap(), "acct-a");
    assert_eq!(extract_account_id(&tok_b).unwrap(), "acct-b");
    assert!(extract_account_id("malformed").is_err());
}

#[test]
fn tools_off_keeps_tools_and_sets_tool_choice_none() {
    let provider = CodexResponsesProvider::new(crate::catalog::DEFAULT_MAIN_MODEL.into(), token());
    let request = |tools_off: bool| ChatRequest {
        messages: vec![Message::new("u", Role::User, "hi")],
        tools: Some(vec![crate::types::ToolDefinition {
            name: "bash".into(),
            description: "Run".into(),
            parameters: serde_json::json!({"type":"object"}),
        }]),
        tools_off,
        ..Default::default()
    };
    let off = provider.request_body(request(true));
    assert_eq!(off["tool_choice"], "none");
    assert_eq!(off["tools"].as_array().map(Vec::len), Some(1));
    assert_eq!(provider.request_body(request(false))["tool_choice"], "auto");
}
