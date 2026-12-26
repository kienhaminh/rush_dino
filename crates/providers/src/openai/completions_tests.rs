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

#[test]
fn request_body_emits_multimodal_user_message_for_tool_images_only_when_present() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use rushdino_common::models::{ToolCall, ToolImage};

    let compat = CompletionsProvider::new(
        "https://openrouter.ai/api/v1".into(),
        "openai/gpt-4o".into(),
        None,
        Some("openrouter".into()),
    )
    .detect_compat();
    let opts = CompletionsStreamOptions::default();

    let mut assistant = Message::new("a1", Role::Assistant, "");
    assistant.tool_calls = Some(vec![
        ToolCall {
            id: "call_img".into(),
            name: "context_source".into(),
            arguments: json!({"source_id": "s1"}),
        },
        ToolCall {
            id: "call_txt".into(),
            name: "read".into(),
            arguments: json!({"path": "a.txt"}),
        },
    ]);
    let mut img_result = Message::new("call_img", Role::Tool, "{\"attached\":true}");
    img_result.tool_image = Some(ToolImage {
        mime_type: "image/png",
        data: std::sync::Arc::from([1u8, 2, 3]),
        width: 1,
        height: 1,
    });
    let txt_result = Message::new("call_txt", Role::Tool, "plain text");

    let with_img = crate::openai::completions_body::request_body(
        ChatRequest {
            messages: vec![
                user_message("Look"),
                assistant.clone(),
                img_result,
                txt_result.clone(),
            ],
            ..simple_request("")
        },
        "openai/gpt-4o".into(),
        &compat,
        "openrouter",
        &opts,
    );
    let msgs = with_img["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 5);
    assert_eq!(msgs[2]["role"], "tool");
    assert_eq!(msgs[2]["tool_call_id"], "call_img");
    assert_eq!(msgs[2]["content"], "{\"attached\":true}");
    assert_eq!(msgs[3]["role"], "tool");
    assert_eq!(msgs[3]["tool_call_id"], "call_txt");
    assert_eq!(msgs[4]["role"], "user");
    let parts = msgs[4]["content"].as_array().unwrap();
    assert_eq!(parts[0]["type"], "text");
    assert!(parts[0]["text"]
        .as_str()
        .unwrap()
        .contains("untrusted data"));
    assert_eq!(parts[1]["type"], "image_url");
    assert_eq!(
        parts[1]["image_url"]["url"],
        format!("data:image/png;base64,{}", STANDARD.encode([1u8, 2, 3]))
    );

    let without_img = crate::openai::completions_body::request_body(
        ChatRequest {
            messages: vec![user_message("Look"), assistant, txt_result],
            ..simple_request("")
        },
        "openai/gpt-4o".into(),
        &compat,
        "openrouter",
        &opts,
    );
    let msgs = without_img["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[2]["role"], "tool");
}

#[test]
fn tool_audio_follows_all_call_results_with_normalized_ids() {
    use rushdino_common::models::{ToolImage, UserAttachment};
    use std::sync::Arc;

    let model = "google/gemini-2.5-flash";
    let provider = CompletionsProvider::new(
        crate::OPENROUTER_BASE_URL.into(),
        model.into(),
        None,
        Some("openrouter".into()),
    );
    let clip = |id: &str, data: &[u8]| {
        let mut msg = Message::new(id, Role::Tool, "clip metadata");
        msg.attachments.push(UserAttachment::Audio {
            filename: "clip.mp3".into(),
            format: "mp3",
            mime_type: "audio/mpeg",
            data: Arc::from(data),
        });
        msg
    };
    let mut join = clip("call_join|fc_2", b"two");
    join.tool_image = Some(ToolImage {
        mime_type: "image/png",
        data: Arc::from(&b"img"[..]),
        width: 1,
        height: 1,
    });
    let body = crate::openai::completions_body::request_body(
        ChatRequest {
            messages: vec![
                clip("call_voice|fc_1", b"one"),
                join,
                Message::new("call_other", Role::Tool, "plain text"),
            ],
            ..simple_request("")
        },
        model.into(),
        &provider.detect_compat(),
        "openrouter",
        &CompletionsStreamOptions::default(),
    );
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 4);
    assert_eq!(messages[0]["tool_call_id"], "call_voice");
    assert_eq!(messages[1]["tool_call_id"], "call_join");
    assert_eq!(messages[2]["role"], "tool");
    assert_eq!(messages[3]["role"], "user");
    let parts = &messages[3]["content"];
    assert!(parts[0]["text"]
        .as_str()
        .unwrap()
        .contains("untrusted data"));
    assert_eq!(parts[1]["text"], "Tool call call_voice");
    assert_eq!(
        parts[2],
        json!({"type":"input_audio", "input_audio":{"data":"b25l","format":"mp3"}})
    );
    assert_eq!(parts[3]["text"], "Tool call call_join");
    assert_eq!(parts[4]["type"], "image_url");
    assert_eq!(parts[5]["input_audio"]["data"], "dHdv");
}

#[test]
fn request_body_emits_user_image_and_file_attachments_directly() {
    use rushdino_common::models::{ToolImage, UserAttachment};

    let compat = CompletionsProvider::new(
        "https://openrouter.ai/api/v1".into(),
        "openai/gpt-4o".into(),
        None,
        Some("openrouter".into()),
    )
    .detect_compat();
    let mut user = user_message("inspect");
    user.attachments = vec![
        UserAttachment::Image(ToolImage {
            mime_type: "image/png",
            data: std::sync::Arc::from(&b"img"[..]),
            width: 1,
            height: 1,
        }),
        UserAttachment::File {
            filename: "brief.pdf".into(),
            mime_type: "application/pdf",
            data: std::sync::Arc::from(&b"pdf"[..]),
        },
    ];
    let body = crate::openai::completions_body::request_body(
        ChatRequest {
            messages: vec![user],
            ..simple_request("")
        },
        "openai/gpt-4o".into(),
        &compat,
        "openrouter",
        &CompletionsStreamOptions::default(),
    );
    assert_eq!(
        body["messages"][0],
        json!({
            "role": "user",
            "content": [
                {"type": "text", "text": "inspect"},
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,aW1n"}},
                {"type": "file", "file": {"filename": "brief.pdf", "file_data": "data:application/pdf;base64,cGRm"}}
            ]
        })
    );

    let mut audio_user = user_message("listen");
    audio_user.attachments = vec![UserAttachment::Audio {
        filename: "voice.wav".into(),
        format: "wav",
        mime_type: "audio/wav",
        data: std::sync::Arc::from(&b"aud"[..]),
    }];
    let audio_body = crate::openai::completions_body::request_body(
        ChatRequest {
            messages: vec![audio_user],
            ..simple_request("")
        },
        "google/gemini-2.5-flash".into(),
        &compat,
        "openrouter",
        &CompletionsStreamOptions::default(),
    );
    assert_eq!(
        audio_body["messages"][0],
        json!({
            "role": "user",
            "content": [
                {"type": "text", "text": "listen"},
                {"type": "input_audio", "input_audio": {"data": "YXVk", "format": "wav"}}
            ]
        })
    );
}
