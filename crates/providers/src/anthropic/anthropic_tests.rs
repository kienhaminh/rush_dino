use super::*;
use rushdino_common::models::ToolCall;
use serde_json::json;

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
        })
        .await
        .expect("stream_chat should return receiver and emit HTTP error on stream");
    let chunk = rx.recv().await.expect("expected error chunk");
    assert!(chunk.done);
    assert!(chunk.error.is_some());
    server.await.unwrap();
}
