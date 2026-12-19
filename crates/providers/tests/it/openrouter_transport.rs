use std::time::Duration;

use rushdino_common::{
    config::{AuthMethod, Provider},
    models::{Message, Role},
};
use rushdino_providers::{
    types::{ChatRequest, ProviderConfig, ThinkingLevel, ToolDefinition},
    ProviderService,
};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
    task::JoinHandle,
};

const OPENROUTER_MODEL: &str = "openai/gpt-5.1";

#[tokio::test]
async fn openrouter_defaults_to_its_v1_endpoint_and_api_key_auth() {
    let provider = ProviderService::from_config(&ProviderConfig::OpenRouter {
        model: OPENROUTER_MODEL.to_owned(),
        api_key: "openrouter-secret".to_owned(),
        base_url: None,
    })
    .expect("OpenRouter provider config should be accepted");

    let (kind, auth) = provider.kind_and_auth();
    assert_eq!(kind, Provider::OpenRouter);
    assert_eq!(auth, AuthMethod::ApiKey);
    assert_eq!(provider.model(), OPENROUTER_MODEL);

    let ProviderService::OpenRouter(completions) = provider else {
        panic!("OpenRouter must use its completions transport");
    };
    assert_eq!(completions.base_url, "https://openrouter.ai/api/v1");
    assert_eq!(completions.provider_hint.as_deref(), Some("openrouter"));
}

#[tokio::test]
async fn openrouter_uses_chat_completions_and_openrouter_compatible_fields() {
    let response_body = concat!(
        "data: {\"id\":\"openrouter-stream\",\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_lookup\",\"type\":\"function\",\"function\":{\"name\":\"lookup\",\"arguments\":\"{\\\"query\\\":\\\"dinosaur\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"id\":\"openrouter-stream\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let (base_url, request_task, request_rx) = spawn_sse_server(response_body).await;
    let provider = ProviderService::from_config(&ProviderConfig::OpenRouter {
        model: OPENROUTER_MODEL.to_owned(),
        api_key: "openrouter-secret".to_owned(),
        base_url: Some(format!("{base_url}/v1/")),
    })
    .expect("OpenRouter provider config should be accepted");

    let request = ChatRequest {
        messages: vec![Message::new(String::new(), Role::User, "Find a dinosaur")],
        tools: Some(vec![ToolDefinition {
            name: "lookup".to_owned(),
            description: "Find an item".to_owned(),
            parameters: json!({
                "type": "object",
                "properties": {"query": {"type": "string"}},
                "required": ["query"]
            }),
        }]),
        temperature: None,
        max_tokens: Some(321),
        model: None,
        thinking_level: Some(ThinkingLevel::High),
        prompt_cache_key: None,
        system_layers: Some(vec!["Use the lookup tool when helpful.".to_owned()]),
        mcp_bridge: None,
        cli_sandbox: Default::default(),
        tools_off: false,
    };

    let mut stream = provider
        .stream_chat(request)
        .await
        .expect("OpenRouter stream should start");
    let mut tool_call = None;
    let mut finished = false;
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(2), stream.recv())
        .await
        .expect("OpenRouter stream should make progress")
    {
        assert!(
            chunk.error.is_none(),
            "provider stream failed: {:?}",
            chunk.error
        );
        if let Some(call) = chunk.tool_calls.into_iter().next() {
            tool_call = Some(call);
        }
        finished |= chunk.done;
    }

    let call = tool_call.expect("streamed tool call should be returned");
    assert_eq!(call.name, "lookup");
    assert_eq!(call.arguments, json!({"query": "dinosaur"}));
    assert!(call.id.starts_with("call_lookup_"));
    assert!(finished, "stream should produce a terminal chunk");

    let raw_request = tokio::time::timeout(Duration::from_secs(2), request_rx)
        .await
        .expect("mock server should receive the request")
        .expect("mock server task should return the captured request");
    request_task.await.expect("mock server should finish");
    let (request_line, headers, body) = split_http_request(&raw_request);
    assert_eq!(request_line, "POST /v1/chat/completions HTTP/1.1");
    assert_eq!(
        headers.get("authorization").map(String::as_str),
        Some("bearer openrouter-secret")
    );
    assert!(!headers.contains_key("x-api-key"));

    let payload: Value = serde_json::from_str(body).expect("request body should be JSON");
    assert_eq!(payload["model"], OPENROUTER_MODEL);
    assert_eq!(payload["messages"][0]["role"], "system");
    assert_eq!(
        payload["messages"][0]["content"],
        "Use the lookup tool when helpful."
    );
    assert_eq!(payload["max_tokens"], 321);
    assert!(payload.get("max_completion_tokens").is_none());
    assert!(payload.get("store").is_none());
    assert_eq!(payload["reasoning_effort"], "high");
    assert_eq!(payload["tools"][0]["function"]["name"], "lookup");
    assert!(payload["tools"][0]["function"].get("strict").is_none());
    assert!(payload["tools"][0]["function"]["parameters"]
        .get("additionalProperties")
        .is_none());
}

pub(super) async fn spawn_sse_server(
    response_body: &str,
) -> (String, JoinHandle<()>, oneshot::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("mock server should bind");
    let address = listener
        .local_addr()
        .expect("mock server should have an address");
    let response_body = response_body.to_owned();
    let (request_tx, request_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("request should connect");
        let mut request = Vec::new();
        let mut chunk = [0; 4096];
        let body_start = loop {
            let count = stream
                .read(&mut chunk)
                .await
                .expect("request should be readable");
            assert_ne!(count, 0, "request ended before headers were complete");
            request.extend_from_slice(&chunk[..count]);
            if let Some(header_end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                break header_end + 4;
            }
        };
        let headers_text = String::from_utf8_lossy(&request[..body_start]);
        let content_length = headers_text
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .expect("request should have a content length");
        while request.len() < body_start + content_length {
            let count = stream
                .read(&mut chunk)
                .await
                .expect("request body should be readable");
            assert_ne!(count, 0, "request body ended early");
            request.extend_from_slice(&chunk[..count]);
        }
        request.truncate(body_start + content_length);
        let _ = request_tx.send(String::from_utf8(request).expect("HTTP request should be UTF-8"));

        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            response_body.len(), response_body
        );
        stream
            .write_all(response.as_bytes())
            .await
            .expect("mock response should be writable");
    });
    (format!("http://{address}"), task, request_rx)
}

fn split_http_request(request: &str) -> (&str, std::collections::HashMap<String, String>, &str) {
    let (head, body) = request
        .split_once("\r\n\r\n")
        .expect("request should include HTTP headers");
    let mut lines = head.split("\r\n");
    let request_line = lines.next().expect("request should have a request line");
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_ascii_lowercase()))
        .collect();
    (request_line, headers, body)
}
