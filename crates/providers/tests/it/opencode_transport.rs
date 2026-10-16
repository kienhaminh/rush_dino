use std::time::Duration;

use rushdino_common::{
    config::{AuthMethod, Provider},
    models::{Message, Role},
};
use rushdino_providers::{
    types::{ChatRequest, ProviderConfig},
    ProviderService,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    sync::oneshot,
    task::JoinHandle,
};

fn opencode(model: &str, base_url: Option<String>) -> rushdino_common::Result<ProviderService> {
    ProviderService::from_config(&ProviderConfig::OpenCode {
        model: model.to_owned(),
        api_key: "opencode-secret".to_owned(),
        base_url,
        routes: Default::default(),
    })
}

fn request(model: Option<&str>) -> ChatRequest {
    ChatRequest {
        messages: vec![Message::new(String::new(), Role::User, "Hello")],
        tools: None,
        temperature: None,
        max_tokens: Some(64),
        model: model.map(str::to_owned),
        thinking_level: None,
        prompt_cache_key: None,
        system_layers: None,
    }
}

#[tokio::test]
async fn zen_is_metered_per_token_and_go_is_a_subscription() {
    let zen = opencode("glm-5.3", None).expect("Zen profile should be accepted");
    assert_eq!(
        zen.kind_and_auth(),
        (Provider::OpenCode, AuthMethod::ApiKey)
    );
    assert_eq!(zen.model(), "glm-5.3");
    assert!(!zen.subscription_auth());

    let go = opencode(
        "kimi-k2.7-code",
        Some("https://opencode.ai/inference/go/".to_owned()),
    )
    .expect("Go profile should be accepted");
    assert!(go.subscription_auth());
}

#[tokio::test]
async fn each_model_family_reaches_its_own_endpoint() {
    for (model, path, auth_header, auth_value) in [
        (
            "glm-5.3",
            "/inference/openai/v1/chat/completions",
            "authorization",
            "bearer opencode-secret",
        ),
        (
            "gpt-5.5",
            "/inference/openai/v1/responses",
            "authorization",
            "bearer opencode-secret",
        ),
        (
            "claude-sonnet-5-5",
            "/inference/anthropic/v1/messages",
            "x-api-key",
            "opencode-secret",
        ),
    ] {
        let (base, server, captured) = spawn_capture_server().await;
        let provider = opencode(model, Some(format!("{base}/inference")))
            .expect("OpenCode profile should be accepted");
        drain(provider.stream_chat(request(None)).await).await;

        let raw = captured_request(server, captured).await;
        let (request_line, headers, body) = split_http_request(&raw);
        assert_eq!(request_line, format!("POST {path} HTTP/1.1"), "{model}");
        assert_eq!(
            headers.get(auth_header).map(String::as_str),
            Some(auth_value),
            "{model}"
        );
        let payload: serde_json::Value = serde_json::from_str(body).expect("JSON body");
        assert_eq!(payload["model"], model);
    }
}

#[tokio::test]
async fn a_request_model_routes_by_its_own_family() {
    let (base, server, captured) = spawn_capture_server().await;
    let provider = opencode("glm-5.3", Some(format!("{base}/inference/go")))
        .expect("Go profile should be accepted");
    drain(provider.stream_chat(request(Some("minimax-m3"))).await).await;

    let raw = captured_request(server, captured).await;
    let (request_line, headers, _) = split_http_request(&raw);
    assert_eq!(
        request_line,
        "POST /inference/go/anthropic/v1/messages HTTP/1.1"
    );
    assert_eq!(
        headers.get("x-api-key").map(String::as_str),
        Some("opencode-secret")
    );
}

#[tokio::test]
async fn unsupported_or_unknown_models_are_refused_before_any_request() {
    for model in ["gemini-3.1-pro", "no-such-model", "jev-1.13"] {
        let error = opencode(model, None)
            .err()
            .unwrap_or_else(|| panic!("{model} should be refused"));
        assert!(error.to_string().contains(model), "{error}");
    }

    let provider = opencode("glm-5.3", None).expect("Zen profile should be accepted");
    let Err(error) = provider.stream_chat(request(Some("gemini-3.1-pro"))).await else {
        panic!("a Gemini request model should be refused");
    };
    assert!(error.to_string().contains("gemini-3.1-pro"), "{error}");
}

#[tokio::test]
async fn base_url_must_be_plain_http() {
    for base in [
        "ftp://opencode.ai/inference",
        "https://user:pass@opencode.ai/inference",
        "https://opencode.ai/inference?x=1",
    ] {
        assert!(
            opencode("glm-5.3", Some(base.to_owned())).is_err(),
            "{base} should be refused"
        );
    }
}

async fn drain(
    stream: rushdino_common::Result<
        tokio::sync::mpsc::Receiver<rushdino_providers::types::ChatChunk>,
    >,
) {
    let Ok(mut stream) = stream else { return };
    while let Ok(Some(_)) = tokio::time::timeout(Duration::from_secs(2), stream.recv()).await {}
}

async fn captured_request(server: JoinHandle<()>, captured: oneshot::Receiver<String>) -> String {
    let raw = tokio::time::timeout(Duration::from_secs(2), captured)
        .await
        .expect("mock server should receive the request")
        .expect("mock server should capture the request");
    server.await.expect("mock server should finish");
    raw
}

async fn spawn_capture_server() -> (String, JoinHandle<()>, oneshot::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("mock server should bind");
    let address = listener.local_addr().expect("mock server address");
    let (request_tx, request_rx) = oneshot::channel();
    let task = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.expect("request should connect");
        let mut request = Vec::new();
        let mut chunk = [0; 4096];
        let body_start = loop {
            let count = stream.read(&mut chunk).await.expect("readable request");
            assert_ne!(count, 0, "request ended before headers were complete");
            request.extend_from_slice(&chunk[..count]);
            if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                break end + 4;
            }
        };
        let content_length = String::from_utf8_lossy(&request[..body_start])
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse::<usize>().ok())
                    .flatten()
            })
            .expect("request should have a content length");
        while request.len() < body_start + content_length {
            let count = stream.read(&mut chunk).await.expect("readable body");
            assert_ne!(count, 0, "request body ended early");
            request.extend_from_slice(&chunk[..count]);
        }
        request.truncate(body_start + content_length);
        let _ = request_tx.send(String::from_utf8(request).expect("UTF-8 request"));
        let body = "data: [DONE]\n\n";
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;
    });
    (format!("http://{address}"), task, request_rx)
}

fn split_http_request(request: &str) -> (&str, std::collections::HashMap<String, String>, &str) {
    let (head, body) = request
        .split_once("\r\n\r\n")
        .expect("request should include HTTP headers");
    let mut lines = head.split("\r\n");
    let request_line = lines.next().expect("request line");
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_ascii_lowercase()))
        .collect();
    (request_line, headers, body)
}
