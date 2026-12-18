//! A rate-limited or briefly failing provider is retried before a turn fails.
//!
//! Failure modes this guards:
//! - a single 429 or 503 fails the turn although the provider asked to retry;
//! - a retry ignores Retry-After or retries forever.

use std::time::Duration;

use rushdino_common::models::{Message, Role};
use rushdino_providers::{
    types::{ChatRequest, ProviderConfig},
    ProviderService,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

const SSE_OK: &str = concat!(
    "data: {\"id\":\"r\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"r\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n",
);

/// Answers each connection with the next canned status; returns how many requests arrived.
async fn serve(statuses: Vec<u16>) -> (String, tokio::task::JoinHandle<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        let mut served = 0;
        for status in statuses {
            let Ok(Ok((mut socket, _))) =
                tokio::time::timeout(Duration::from_secs(5), listener.accept()).await
            else {
                break;
            };
            let mut buffer = vec![0u8; 65536];
            let _ = socket.read(&mut buffer).await;
            served += 1;
            let response = if status == 200 {
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{SSE_OK}",
                    SSE_OK.len()
                )
            } else {
                format!("HTTP/1.1 {status} Busy\r\nretry-after: 0\r\ncontent-length: 4\r\nconnection: close\r\n\r\nbusy")
            };
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
        served
    });
    (base, task)
}

fn provider(base: &str) -> ProviderService {
    ProviderService::from_config(&ProviderConfig::OpenRouter {
        model: "test-model".to_owned(),
        api_key: "key".to_owned(),
        base_url: Some(format!("{base}/v1/")),
    })
    .unwrap()
}

fn request() -> ChatRequest {
    ChatRequest {
        messages: vec![Message::new(String::new(), Role::User, "hi")],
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

async fn streamed_text(provider: &ProviderService) -> Result<String, String> {
    let mut stream = provider
        .stream_chat(request())
        .await
        .map_err(|e| e.to_string())?;
    let mut text = String::new();
    while let Some(chunk) = tokio::time::timeout(Duration::from_secs(10), stream.recv())
        .await
        .expect("stream makes progress")
    {
        if let Some(error) = chunk.error {
            return Err(format!("{error:?}"));
        }
        text.push_str(&chunk.delta);
    }
    Ok(text)
}

#[tokio::test]
async fn a_rate_limit_then_an_outage_are_retried_until_the_provider_answers() {
    let (base, served) = serve(vec![429, 503, 200]).await;
    let text = streamed_text(&provider(&base))
        .await
        .expect("retried stream");
    assert_eq!(text, "hello");
    assert_eq!(served.await.unwrap(), 3);
}

#[tokio::test]
async fn retries_stop_after_two_more_tries() {
    let (base, served) = serve(vec![429, 429, 429, 200]).await;
    let failed = streamed_text(&provider(&base)).await;
    assert!(failed.is_err(), "{failed:?}");
    assert_eq!(served.await.unwrap(), 3, "a fourth request was sent");
}
