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
fn fast_is_limited_to_luna_desktop_decisions_and_reviews() {
    let provider = CodexResponsesProvider::new("gpt-6-luna".into(), token());
    for (key, model, fast) in [
        ("computer-use:run", "gpt-6-luna", true),
        ("computer-use:run:review", "gpt-6-luna", true),
        ("computer-use:run", "gpt-5.6-luna", false),
        ("computer-use:", "gpt-6-luna", false),
        ("chat", "gpt-6-luna", false),
    ] {
        let body = provider.request_body(ChatRequest {
            model: Some(model.into()),
            prompt_cache_key: Some(key.into()),
            ..Default::default()
        });
        assert_eq!(
            body.get("service_tier").and_then(Value::as_str),
            fast.then_some("priority")
        );
    }
}

#[test]
fn luna_uses_minimum_effort_only_for_explicit_off_in_computer_sessions() {
    let provider = CodexResponsesProvider::new("gpt-6-luna".into(), token());
    let body = |key: &str, level, model: &str| {
        provider.request_body(ChatRequest {
            prompt_cache_key: Some(key.into()),
            thinking_level: level,
            tools: Some(vec![crate::types::ToolDefinition {
                name: "computer_use".into(),
                description: "Control the desktop".into(),
                parameters: json!({"type":"object"}),
            }]),
            model: Some(model.into()),
            ..Default::default()
        })
    };
    let session = "computer-use:run";
    for model in ["gpt-6-luna", "gpt-5.6-luna"] {
        assert_eq!(
            body(session, Some(ThinkingLevel::Off), model)["reasoning"],
            json!({"effort":"low"})
        );
    }
    let review = provider.request_body(ChatRequest {
        prompt_cache_key: Some("computer-use:run:review".into()),
        thinking_level: Some(ThinkingLevel::Off),
        tools: None,
        ..Default::default()
    });
    assert!(review.get("reasoning").is_none());
    for key in ["ordinary", "computer-use:"] {
        assert!(body(key, Some(ThinkingLevel::Off), "gpt-6-luna")
            .get("reasoning")
            .is_none());
    }
    assert!(body(session, None, "gpt-6-luna").get("reasoning").is_none());
    assert!(body(session, Some(ThinkingLevel::Off), "other")
        .get("reasoning")
        .is_none());
    assert_eq!(
        body(session, Some(ThinkingLevel::High), "gpt-6-luna")["reasoning"]["effort"],
        "high"
    );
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

mod websocket {
    use super::*;
    use futures::{SinkExt, StreamExt};
    use std::time::Duration;
    use tokio::{
        net::{TcpListener, TcpStream},
        time::timeout,
    };
    use tokio_tungstenite::{
        accept_hdr_async,
        tungstenite::{
            handshake::server::{Request, Response},
            Message,
        },
        WebSocketStream,
    };

    async fn setup() -> (CodexResponsesProvider, TcpListener) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut provider = CodexResponsesProvider::new("test".into(), token());
        provider.url = format!("http://{}/responses", listener.local_addr().unwrap());
        (provider, listener)
    }

    fn request(session: &str) -> ChatRequest {
        serde_json::from_value(json!({
            "messages": [],
            "prompt_cache_key": format!("computer-use:{session}")
        }))
        .unwrap()
    }

    // Tungstenite fixes the callback's error type to a complete HTTP response.
    #[allow(clippy::result_large_err)]
    async fn accept(
        listener: &TcpListener,
        session: &str,
        credential: &str,
        expected_hint: &str,
    ) -> WebSocketStream<TcpStream> {
        let (socket, _) = timeout(Duration::from_secs(3), listener.accept())
            .await
            .unwrap()
            .unwrap();
        accept_hdr_async(socket, |req: &Request, response: Response| {
            assert_eq!(
                req.headers()["authorization"],
                format!("Bearer {credential}")
            );
            assert_eq!(req.headers()["chatgpt-account-id"], "acct");
            assert_eq!(
                req.headers()["session_id"],
                format!("computer-use:{session}")
            );
            assert_eq!(req.headers()["originator"], "pi");
            assert_eq!(req.headers()[ROUTING_HINT], expected_hint);
            assert_eq!(
                req.headers()["openai-beta"],
                "responses_websockets=2026-02-06"
            );
            Ok(response)
        })
        .await
        .unwrap()
    }

    async fn complete(
        socket: &mut WebSocketStream<TcpStream>,
        provider: &CodexResponsesProvider,
        session: &str,
    ) {
        let frame = timeout(Duration::from_secs(3), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let mut expected = provider.request_body(request(session));
        expected["type"] = json!("response.create");
        assert_eq!(
            serde_json::from_slice::<Value>(&frame.into_data()).unwrap(),
            expected
        );
        for event in [
            json!({"type":"response.output_text.delta", "delta":"ok"}),
            json!({"type":"response.completed", "response":{"usage":{"input_tokens":5, "output_tokens":1}}}),
        ] {
            socket.send(Message::Text(event.to_string())).await.unwrap();
        }
    }

    #[tokio::test]
    async fn steering_suppresses_pending_actions_and_does_not_replay_images() {
        struct Once(bool);
        #[async_trait::async_trait]
        impl crate::WindowFeed for Once {
            async fn poll(
                &mut self,
            ) -> Result<Option<(String, rushdino_common::models::ToolImage)>> {
                Ok(std::mem::take(&mut self.0).then(|| {
                    (
                        "updated".into(),
                        rushdino_common::models::ToolImage {
                            mime_type: "image/jpeg",
                            data: vec![1, 2, 3].into(),
                            width: 1,
                            height: 1,
                        },
                    )
                }))
            }
        }
        let (mut provider, listener) = setup().await;
        provider.model = "gpt-6-luna".into();
        let rx = provider
            .stream_with_window(request("screen"), Some(Box::new(Once(true))))
            .await
            .unwrap();
        let mut socket = accept(
            &listener,
            "screen",
            &token(),
            "model=gpt-6-luna;tier=priority",
        )
        .await;
        socket.next().await.unwrap().unwrap();
        let event = json!({"type":"response.created","response":{"id":"a"}});
        socket.send(Message::Text(event.to_string())).await.unwrap();
        let msg = timeout(Duration::from_secs(2), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let steer: Value = serde_json::from_slice(&msg.into_data()).unwrap();
        assert_eq!(steer["type"], "response.steer");
        assert_eq!(steer["previous_response_id"], "a");
        assert_eq!(
            steer["input"][0]["content"][1]["image_url"],
            "data:image/jpeg;base64,AQID"
        );
        for event in [
            json!({"type":"response.steer.accepted","steer":{"previous_response_id":"a","id":"update"}}),
            json!({"type":"response.output_item.done","item":{"type":"function_call","name":"computer_use","call_id":"obsolete","arguments":"{}"}}),
            json!({"type":"response.completed","response":{"id":"a"}}),
            json!({"type":"response.steer.pending"}),
        ] {
            socket.send(Message::Text(event.to_string())).await.unwrap();
        }
        let msg = timeout(Duration::from_secs(2), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let reply: Value = serde_json::from_slice(&msg.into_data()).unwrap();
        assert_eq!(reply["input"].as_array().unwrap().len(), 1);
        assert_eq!(reply["input"][0]["call_id"], "obsolete");
        assert_eq!(reply["previous_response_id"], "a");
        for event in [
            json!({"type":"response.created","response":{"id":"b"}}),
            json!({"type":"response.output_text.delta","delta":"fresh"}),
            json!({"type":"response.completed","response":{"id":"b"}}),
        ] {
            socket.send(Message::Text(event.to_string())).await.unwrap();
        }
        let reply = ChatResponse::collect(rx).await.unwrap();
        assert_eq!(reply.content, "fresh");
        assert!(reply.tool_calls.is_empty());
    }

    #[tokio::test]
    async fn reuse_only_for_same_session_and_token() {
        let (mut provider, listener) = setup().await;
        let rx = provider.stream_chat(request("a")).await.unwrap();
        let mut socket = accept(&listener, "a", &token(), "model=test").await;
        complete(&mut socket, &provider, "a").await;
        assert_eq!(ChatResponse::collect(rx).await.unwrap().content, "ok");

        let rx = provider.stream_chat(request("a")).await.unwrap();
        complete(&mut socket, &provider, "a").await;
        assert_eq!(
            ChatResponse::collect(rx)
                .await
                .unwrap()
                .usage
                .unwrap()
                .total_tokens,
            6
        );

        let rx = provider.stream_chat(request("b")).await.unwrap();
        let mut other = accept(&listener, "b", &token(), "model=test").await;
        complete(&mut other, &provider, "b").await;
        ChatResponse::collect(rx).await.unwrap();

        let rotated = format!("{}2", token());
        provider.auth = OpenAIAuth::Codex {
            access_token: rotated.clone(),
        };
        let rx = provider.stream_chat(request("b")).await.unwrap();
        let mut fresh = accept(&listener, "b", &rotated, "model=test").await;
        complete(&mut fresh, &provider, "b").await;
        ChatResponse::collect(rx).await.unwrap();
    }

    #[tokio::test]
    async fn rejected_fast_parameter_retries_once_at_standard_speed() {
        let (mut provider, listener) = setup().await;
        provider.model = "gpt-6-luna".into();
        let rx = provider.stream_chat(request("tier")).await.unwrap();
        reject_upgrade(&listener, "426 Upgrade Required").await;
        for priority in [true, false] {
            let mut http = accept_tier_request(&listener, priority).await;
            if priority {
                http.write_all(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\nUnsupported parameter: service_tier").await.unwrap();
            } else {
                http.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"type\":\"response.completed\"}\n\n").await.unwrap();
            }
        }
        ChatResponse::collect(rx).await.unwrap();
    }

    async fn accept_tier_request(listener: &TcpListener, priority: bool) -> TcpStream {
        let (mut http, _) = timeout(Duration::from_secs(3), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut bytes = Vec::new();
        let body = loop {
            let n = http.read_buf(&mut bytes).await.unwrap();
            assert!(n > 0);
            if let Some(pos) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                if let Ok(body) = serde_json::from_slice::<Value>(&bytes[pos + 4..]) {
                    break body;
                }
            }
        };
        assert!(bytes.starts_with(b"POST /responses "));
        assert!(body.get("type").is_none());
        let expected_hint = if priority {
            "model=gpt-6-luna;tier=priority"
        } else {
            "model=gpt-6-luna"
        };
        let header = format!("{ROUTING_HINT}: {expected_hint}");
        assert!(String::from_utf8_lossy(&bytes)
            .lines()
            .any(|line| line == header));
        assert_eq!(body.get("service_tier").is_some(), priority);
        assert_eq!(body["prompt_cache_key"], "computer-use:tier");
        http
    }

    async fn reject_upgrade(listener: &TcpListener, status: &str) {
        let (mut socket, _) = timeout(Duration::from_secs(3), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            assert!(socket.read_buf(&mut request).await.unwrap() > 0);
        }
        assert!(request.starts_with(b"GET /responses "));
        let response =
            format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        socket.write_all(response.as_bytes()).await.unwrap();
    }

    async fn terminal_failure(
        mut rx: mpsc::Receiver<ChatChunk>,
    ) -> rushdino_common::ProviderFailure {
        let chunk = timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(rx.recv().await.is_none());
        chunk.error.unwrap()
    }

    #[tokio::test]
    async fn rate_limited_upgrade_does_not_retry_over_http() {
        let (provider, listener) = setup().await;
        let rx = provider.stream_chat(request("limited")).await.unwrap();
        reject_upgrade(&listener, "429 Too Many Requests").await;
        assert_eq!(terminal_failure(rx).await.http_status, Some(429));
    }

    #[tokio::test]
    async fn first_error_is_terminal_without_http_replay() {
        let (provider, listener) = setup().await;
        let rx = provider.stream_chat(request("limited")).await.unwrap();
        let mut socket = accept(&listener, "limited", &token(), "model=test").await;
        socket.next().await.unwrap().unwrap();
        let error = json!({"type":"error","status":429,"error":{"message":"quota exhausted"}});
        socket.send(Message::Text(error.to_string())).await.unwrap();
        let failure = terminal_failure(rx).await;
        assert_eq!(failure.http_status, Some(429));
        assert!(failure.message.contains("quota exhausted"));
    }

    #[tokio::test]
    async fn disconnect_after_create_before_first_event_does_not_replay() {
        let (provider, listener) = setup().await;
        let rx = provider.stream_chat(request("disconnect")).await.unwrap();
        let mut socket = accept(&listener, "disconnect", &token(), "model=test").await;
        socket.next().await.unwrap().unwrap();
        drop(socket);
        assert!(terminal_failure(rx).await.message.contains("closed"));
    }

    #[tokio::test]
    async fn websocket_fast_rejection_goes_directly_to_standard_http() {
        let (mut provider, listener) = setup().await;
        provider.model = "gpt-6-luna".into();
        let rx = provider.stream_chat(request("tier")).await.unwrap();
        let mut socket = accept(
            &listener,
            "tier",
            &token(),
            "model=gpt-6-luna;tier=priority",
        )
        .await;
        let frame = socket.next().await.unwrap().unwrap();
        let payload: Value = serde_json::from_slice(&frame.into_data()).unwrap();
        assert_eq!(payload["service_tier"], "priority");
        let error = json!({"type":"error","status":400,"error":{"param":"service_tier","message":"Unsupported parameter"}});
        socket.send(Message::Text(error.to_string())).await.unwrap();
        let mut http = accept_tier_request(&listener, false).await;
        http.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"type\":\"response.completed\"}\n\n").await.unwrap();
        drop(http);
        ChatResponse::collect(rx).await.unwrap();
    }

    #[tokio::test]
    async fn disconnect_after_tool_call_fails_without_replay() {
        let (provider, listener) = setup().await;
        let mut rx = provider.stream_chat(request("tool")).await.unwrap();
        let mut socket = accept(&listener, "tool", &token(), "model=test").await;
        socket.next().await.unwrap().unwrap();
        for kind in ["response.output_item.added", "response.output_item.done"] {
            let event = json!({"type":kind, "item":{"type":"function_call","name":"click","id":"i","call_id":"c","arguments":"{}"}});
            socket.send(Message::Text(event.to_string())).await.unwrap();
        }
        drop(socket);
        assert_eq!(rx.recv().await.unwrap().tool_calls[0].id, "c|i");
        let terminal = timeout(Duration::from_secs(3), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(terminal.error.is_some());
        assert!(rx.recv().await.is_none());
    }

    #[tokio::test]
    async fn cancellation_drops_the_active_socket() {
        let (provider, listener) = setup().await;
        let rx = provider.stream_chat(request("cancel")).await.unwrap();
        let mut socket = accept(&listener, "cancel", &token(), "model=test").await;
        socket.next().await.unwrap().unwrap();
        drop(rx);
        let end = timeout(Duration::from_secs(3), socket.next())
            .await
            .unwrap();
        assert!(matches!(end, None | Some(Err(_) | Ok(Message::Close(_)))));
    }
}
