use super::*;
use rushdino_common::models::ToolCall;
use serde_json::json;

#[test]
fn tool_result_image_is_nested_with_metadata_and_preserves_ids() {
    use rushdino_common::models::{Message, Role, ToolImage};
    use std::sync::Arc;
    let mut image = Message::new("call-a", Role::Tool, "image metadata");
    image.tool_image = Some(ToolImage {
        data: Arc::from(&b"abc"[..]),
        mime_type: "image/png",
        width: 2,
        height: 3,
    });
    let plain = Message::new("call-b", Role::Tool, "plain result");
    let req = ChatRequest {
        messages: vec![image, plain],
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
    };
    for oauth in [false, true] {
        let body = to_anthropic_body(req.clone(), "claude-sonnet-4-6".into(), false, oauth);
        let blocks = body["messages"][0]["content"].as_array().unwrap();
        assert_eq!(blocks[0]["tool_use_id"], "call-a");
        assert_eq!(
            blocks[0]["content"],
            json!([
                {"type":"text", "text":"image metadata"},
                {"type":"image", "source":{"type":"base64", "media_type":"image/png", "data":"YWJj"}}
            ])
        );
        assert_eq!(blocks[1]["tool_use_id"], "call-b");
        assert_eq!(blocks[1]["content"], "plain result");
    }
}

#[test]
fn user_message_attachments_emit_image_and_document_blocks() {
    use rushdino_common::models::{Message, Role, ToolImage, UserAttachment};
    use std::sync::Arc;
    let mut user = Message::new("u1", Role::User, "check these");
    user.attachments = vec![
        UserAttachment::Image(ToolImage {
            data: Arc::from(&b"img"[..]),
            mime_type: "image/png",
            width: 2,
            height: 2,
        }),
        UserAttachment::File {
            filename: "doc.pdf".into(),
            mime_type: "application/pdf",
            data: Arc::from(&b"pdf"[..]),
        },
    ];
    let req = ChatRequest {
        messages: vec![user],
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
    };
    let body = to_anthropic_body(req, "claude-sonnet-4-6".into(), false, false);
    assert_eq!(
        body["messages"][0]["content"],
        json!([
            {"type": "text", "text": "check these"},
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "aW1n"}},
            {"type": "document", "source": {"type": "base64", "media_type": "application/pdf", "data": "cGRm"}}
        ])
    );
}

#[test]
fn append_tool_partial_routes_by_slot() {
    // Two pending tool calls
    let mut tools: Vec<ToolCall> = vec![
        ToolCall {
            id: "t1".into(),
            name: "tool_a".into(),
            arguments: json!(""),
        },
        ToolCall {
            id: "t2".into(),
            name: "tool_b".into(),
            arguments: json!(""),
        },
    ];

    // slot 0 → tool_a gets partial `{"k`
    append_tool_partial(&mut tools, 0, r#"{"k"#);
    // slot 1 → tool_b gets partial `{"x`
    append_tool_partial(&mut tools, 1, r#"{"x"#);
    // slot 0 → tool_a gets closing `":1}`
    append_tool_partial(&mut tools, 0, r#"":1}"#);
    // slot 1 → tool_b gets closing `":2}`
    append_tool_partial(&mut tools, 1, r#"":2}"#);

    assert_eq!(tools[0].arguments.as_str().unwrap(), r#"{"k":1}"#);
    assert_eq!(tools[1].arguments.as_str().unwrap(), r#"{"x":2}"#);
}

#[test]
fn anthropic_body_system_layers_forward_merging() {
    let l1 = "small static layer. ".repeat(10); // ~50 tokens (< 1024)
    let l2 = "large slow layer with lots of skills and documentation. ".repeat(100); // > 1024 tokens
    let l3 = "user preferences summary.".to_owned();

    let req = ChatRequest {
        messages: vec![rushdino_common::models::Message::new(
            "u1",
            rushdino_common::models::Role::User,
            "hello",
        )],
        tools: None,
        temperature: None,
        max_tokens: None,
        model: None,
        thinking_level: None,
        prompt_cache_key: None,
        system_layers: Some(vec![l1, l2, l3]),
        mcp_bridge: None,
        cli_sandbox: Default::default(),
        tools_off: false,
    };

    let body = to_anthropic_body(req, "claude-3-7-sonnet".into(), false, false);
    let system = body["system"].as_array().expect("system blocks array");
    // l1 (< 1024) merged forward into l2 (combined >= 1024)
    // l3 remains as its own block
    assert_eq!(system.len(), 2);
    // Breakpoint placed on the last layer >= 1024 (the merged l1+l2 block)
    assert_eq!(system[0]["cache_control"]["type"], "ephemeral");
    assert!(system[1].get("cache_control").is_none());
}

#[test]
fn anthropic_body_rolling_history_and_ephemeral() {
    let mut msg_sys = rushdino_common::models::Message::new(
        "s1",
        rushdino_common::models::Role::System,
        "system prompt layer ".repeat(300), // > 1024 tokens
    );
    msg_sys.cache_breakpoint = Some(true);

    let msg_u1 = rushdino_common::models::Message::new(
        "u1",
        rushdino_common::models::Role::User,
        "turn 1 user",
    );
    let mut msg_a1 = rushdino_common::models::Message::new(
        "a1",
        rushdino_common::models::Role::Assistant,
        "turn 1 assistant",
    );
    msg_a1.cache_breakpoint = Some(true);

    let mut msg_ephem = rushdino_common::models::Message::new(
        "e1",
        rushdino_common::models::Role::User,
        "graph context block",
    );
    msg_ephem.is_ephemeral = Some(true);

    let msg_u2 = rushdino_common::models::Message::new(
        "u2",
        rushdino_common::models::Role::User,
        "turn 2 user",
    );

    let req = ChatRequest {
        messages: vec![msg_sys, msg_u1, msg_a1, msg_ephem, msg_u2],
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
    };

    let body = to_anthropic_body(req, "claude-3-7-sonnet".into(), false, false);
    let messages = body["messages"].as_array().expect("messages");
    assert_eq!(messages.len(), 3); // User 1, Assistant 1, (Ephemeral + User 2)

    // Assistant 1 has rolling cache breakpoint
    let a1_content = messages[1]["content"]
        .as_array()
        .expect("a1 content blocks");
    assert_eq!(a1_content[0]["cache_control"]["type"], "ephemeral");

    // Turn 2 User message combines Ephemeral block + Latest user input
    let u2_content = messages[2]["content"]
        .as_array()
        .expect("u2 content blocks");
    assert_eq!(u2_content.len(), 2);
    assert_eq!(u2_content[0]["text"], "graph context block");
    assert_eq!(u2_content[1]["text"], "turn 2 user");
    assert!(u2_content[0].get("cache_control").is_none());
    assert!(u2_content[1].get("cache_control").is_none());
}

#[test]
fn anthropic_body_haiku_threshold_2048() {
    // ~1200 tokens: >= 1024 but < 2048
    let l1 = "text for haiku layer. ".repeat(250);
    let req = ChatRequest {
        messages: vec![rushdino_common::models::Message::new(
            "u1",
            rushdino_common::models::Role::User,
            "hello",
        )],
        tools: None,
        temperature: None,
        max_tokens: None,
        model: None,
        thinking_level: None,
        prompt_cache_key: None,
        system_layers: Some(vec![l1]),
        mcp_bridge: None,
        cli_sandbox: Default::default(),
        tools_off: false,
    };

    // For sonnet (min 1024), gets breakpoint
    let body_sonnet = to_anthropic_body(req.clone(), "claude-3-7-sonnet".into(), false, false);
    assert_eq!(
        body_sonnet["system"][0]["cache_control"]["type"],
        "ephemeral"
    );

    // For haiku (min 2048), does not get breakpoint because < 2048 tokens
    let body_haiku = to_anthropic_body(req, "claude-3-5-haiku".into(), false, false);
    assert!(body_haiku["system"][0].get("cache_control").is_none());
}

#[tokio::test]
async fn stream_chat_emits_http_errors_as_failed_stream_chunk() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        let _ = socket.read(&mut request).await;
        socket
            .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 12\r\nConnection: close\r\n\r\nunauthorized")
            .await
            .unwrap();
    });

    let provider = AnthropicProvider::new(
        "claude-sonnet-4-6".into(),
        AnthropicAuth::ApiKey {
            api_key: "bad".into(),
        },
    )
    .with_base_url(Some(format!("http://{address}")));

    let mut rx = provider
        .stream_chat(ChatRequest {
            messages: vec![rushdino_common::models::Message::new(
                "u1",
                rushdino_common::models::Role::User,
                "hi",
            )],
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
        .expect("stream_chat should return receiver and emit HTTP error on stream");
    let chunk = rx.recv().await.expect("expected error chunk");
    assert!(chunk.done);
    assert!(chunk.error.is_some());
    server.await.unwrap();
}

#[tokio::test]
async fn stream_handles_split_utf8_chunks_and_multi_delta_accumulation() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let sse = concat!(
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\",\"signature\":\"\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"step 1 \"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"🦀\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"sig-a\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"-b\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello \"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"世界\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "data: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"call-1\",\"name\":\"echo\",\"input\":{}}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"msg\\\":\"}}\n\n",
        "data: {\"type\":\"content_block_delta\",\"index\":2,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"hi🦀\\\"}\"}}\n\n",
        "data: {\"type\":\"content_block_stop\",\"index\":2}\n\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":7}}\n\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 4096];
        let _ = socket.read(&mut request).await;
        let bytes = sse.as_bytes();
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            bytes.len()
        );
        socket.write_all(header.as_bytes()).await.unwrap();
        // Split into 7-byte chunks so multi-byte UTF-8 sequences span TCP reads.
        for piece in bytes.chunks(7) {
            socket.write_all(piece).await.unwrap();
            socket.flush().await.unwrap();
            tokio::task::yield_now().await;
        }
    });

    let provider = AnthropicProvider::new(
        "claude-sonnet-4-6".into(),
        AnthropicAuth::ApiKey {
            api_key: "test".into(),
        },
    )
    .with_base_url(Some(format!("http://{address}")));

    let rx = provider
        .stream_chat(ChatRequest {
            messages: vec![rushdino_common::models::Message::new(
                "u1",
                rushdino_common::models::Role::User,
                "hi",
            )],
            ..Default::default()
        })
        .await
        .unwrap();

    let response = crate::types::ChatResponse::collect(rx).await.unwrap();
    server.await.unwrap();

    assert_eq!(response.thinking.as_deref(), Some("step 1 🦀"));
    assert_eq!(response.content, "Hello 世界");
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].arguments, json!({"msg": "hi🦀"}));
    assert_eq!(
        response.anthropic_content.unwrap(),
        vec![
            json!({"type":"thinking","thinking":"step 1 🦀","signature":"sig-a-b"}),
            json!({"type":"text","text":"Hello 世界"}),
            json!({"type":"tool_use","id":"call-1","name":"echo","input":{"msg":"hi🦀"}}),
        ]
    );
}

#[test]
fn oauth_preserves_four_breakpoints_without_wasting_identity_block() {
    use crate::types::ToolDefinition;

    let mut msg_a1 = rushdino_common::models::Message::new(
        "a1",
        rushdino_common::models::Role::Assistant,
        "prior turn",
    );
    msg_a1.cache_breakpoint = Some(true);

    let req = ChatRequest {
        messages: vec![
            rushdino_common::models::Message::new(
                "u1",
                rushdino_common::models::Role::User,
                "first",
            ),
            msg_a1,
            rushdino_common::models::Message::new(
                "u2",
                rushdino_common::models::Role::User,
                "latest",
            ),
        ],
        tools: Some(vec![ToolDefinition {
            name: "read".into(),
            description: "Read a file".into(),
            parameters: json!({"type":"object"}),
        }]),
        system_layers: Some(vec!["Rule 1".into(), "Rule 2".into()]),
        ..Default::default()
    };

    let body = to_anthropic_body(req, "claude-sonnet-4-6".into(), true, true);
    assert!(body["system"][0].get("cache_control").is_none());
    assert_eq!(body["system"][1]["cache_control"]["type"], "ephemeral");
    assert_eq!(body["system"][1]["cache_control"]["ttl"], "1h");
    assert_eq!(body["tools"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(body["tools"][0]["cache_control"]["ttl"], "1h");

    let messages = body["messages"].as_array().unwrap();
    assert_eq!(
        messages[1]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
    assert_eq!(
        messages[2]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
}

#[test]
fn oauth_preserves_four_breakpoints_when_prior_and_last_both_marked() {
    use crate::types::ToolDefinition;

    let mut msg_a1 = rushdino_common::models::Message::new(
        "a1",
        rushdino_common::models::Role::Assistant,
        "prior turn",
    );
    msg_a1.cache_breakpoint = Some(true);

    let mut msg_u2 =
        rushdino_common::models::Message::new("u2", rushdino_common::models::Role::User, "latest");
    msg_u2.cache_breakpoint = Some(true);

    let req = ChatRequest {
        messages: vec![
            rushdino_common::models::Message::new(
                "u1",
                rushdino_common::models::Role::User,
                "first",
            ),
            msg_a1,
            msg_u2,
        ],
        tools: Some(vec![ToolDefinition {
            name: "read".into(),
            description: "Read a file".into(),
            parameters: json!({"type":"object"}),
        }]),
        system_layers: Some(vec!["Rule 1".into(), "Rule 2".into()]),
        ..Default::default()
    };

    let body = to_anthropic_body(req, "claude-sonnet-4-6".into(), true, true);
    assert!(body["system"][0].get("cache_control").is_none());
    assert_eq!(body["system"][1]["cache_control"]["type"], "ephemeral");
    assert_eq!(body["tools"][0]["cache_control"]["type"], "ephemeral");

    let messages = body["messages"].as_array().unwrap();
    assert!(messages[0]["content"].is_string());
    assert_eq!(
        messages[1]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
    assert_eq!(
        messages[2]["content"][0]["cache_control"]["type"],
        "ephemeral"
    );
}

#[test]
fn non_oauth_attaches_ttl_cache_control_to_tools_and_system() {
    use crate::types::ToolDefinition;

    let req = ChatRequest {
        messages: vec![rushdino_common::models::Message::new(
            "u1",
            rushdino_common::models::Role::User,
            "hello",
        )],
        tools: Some(vec![
            ToolDefinition {
                name: "t1".into(),
                description: "First".into(),
                parameters: json!({"type":"object"}),
            },
            ToolDefinition {
                name: "t2".into(),
                description: "Second".into(),
                parameters: json!({"type":"object"}),
            },
        ]),
        system_layers: Some(vec!["large system prompt ".repeat(250)]),
        ..Default::default()
    };

    let body = to_anthropic_body(req, "claude-sonnet-4-6".into(), true, false);
    assert!(body["tools"][0].get("cache_control").is_none());
    assert_eq!(body["tools"][1]["cache_control"]["type"], "ephemeral");
    assert_eq!(body["tools"][1]["cache_control"]["ttl"], "1h");
    assert_eq!(body["system"][0]["cache_control"]["type"], "ephemeral");
    assert_eq!(body["system"][0]["cache_control"]["ttl"], "1h");
}

#[test]
fn tools_off_keeps_tools_and_sets_tool_choice_none() {
    use crate::types::ToolDefinition;

    let request = |tools_off: bool| ChatRequest {
        messages: vec![rushdino_common::models::Message::new(
            "u1",
            rushdino_common::models::Role::User,
            "hello",
        )],
        tools: Some(vec![ToolDefinition {
            name: "bash".into(),
            description: "Run".into(),
            parameters: json!({"type":"object"}),
        }]),
        tools_off,
        ..Default::default()
    };
    let off = to_anthropic_body(request(true), "claude-sonnet-4-6".into(), true, false);
    assert_eq!(off["tools"][0]["name"], "bash");
    assert_eq!(off["tool_choice"], json!({"type": "none"}));
    let on = to_anthropic_body(request(false), "claude-sonnet-4-6".into(), true, false);
    assert!(on.get("tool_choice").is_none(), "{on}");
}
