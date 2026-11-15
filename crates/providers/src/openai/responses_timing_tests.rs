use std::time::Duration;
use tokio::time::Instant;

use crate::types::ChatResponse;

use super::process_responses_stream;

async fn spawn_sse_server(sse_body: String) -> (String, tokio::task::JoinHandle<()>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = vec![0; 8192];
        let _ = stream.read(&mut request).await;

        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            sse_body.len(),
            sse_body
        );
        stream.write_all(response.as_bytes()).await.unwrap();
    });

    (format!("http://{address}"), server)
}

async fn collect_sse(sse_body: &str, call_start: Instant) -> ChatResponse {
    let (url, server) = spawn_sse_server(sse_body.to_owned()).await;
    let response = reqwest::Client::new().get(url).send().await.unwrap();
    let (tx, rx) = tokio::sync::mpsc::channel(8);

    let ((), collected) = tokio::join!(
        process_responses_stream(response, tx, call_start),
        ChatResponse::collect(rx)
    );

    server.await.unwrap();
    collected.unwrap()
}

#[tokio::test]
async fn incomplete_response_reports_reason() {
    for (reason, expected) in [
        ("max_output_tokens", "length"),
        ("content_filter", "content_filter"),
    ] {
        let sse = format!("data: {{\"type\":\"response.incomplete\",\"response\":{{\"status\":\"incomplete\",\"incomplete_details\":{{\"reason\":\"{reason}\"}}}}}}\n\n");
        let response = collect_sse(&sse, Instant::now()).await;
        assert_eq!(response.finish_reason, expected);
    }
}

#[tokio::test]
async fn output_text_delta_records_ttft_from_call_start_and_done_sentinel() {
    // Model work before the response arrives with an old request-start Instant.
    // This keeps the assertion deterministic without sleeping in the test.
    let call_start = Instant::now() - Duration::from_secs(3);
    let response = collect_sse(
        concat!(
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"\"}\n\n",
            "data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"thinking\"}\n\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"answer\"}\n\n",
            "data: [DONE]\n\n",
        ),
        call_start,
    )
    .await;

    assert_eq!(response.content, "answer");
    let ttft_ms = response.ttft_ms.expect("visible text should set TTFT");
    assert!(
        ttft_ms >= 2_000,
        "TTFT should include time since request start: {ttft_ms}ms"
    );
    let total_ms = response
        .total_ms
        .expect("done sentinel should set total time");
    assert!(total_ms >= ttft_ms, "total time must be at least TTFT");
}

#[tokio::test]
async fn refusal_delta_records_ttft_and_response_done_finishes_the_stream() {
    let response = collect_sse(
        concat!(
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"\"}\n\n",
            "data: {\"type\":\"response.refusal.delta\",\"delta\":\"I cannot help with that.\"}\n\n",
            "data: {\"type\":\"response.done\",\"response\":{\"usage\":{\"input_tokens\":4,\"output_tokens\":5}}}\n\n",
        ),
        Instant::now(),
    )
    .await;

    assert_eq!(response.content, "I cannot help with that.");
    let ttft_ms = response.ttft_ms.expect("visible refusal should set TTFT");
    let total_ms = response
        .total_ms
        .expect("response.done should set total time");
    assert!(total_ms >= ttft_ms, "total time must be at least TTFT");
    assert_eq!(response.usage.unwrap().total_tokens, 9);
}

#[tokio::test]
async fn reasoning_and_tool_only_response_has_no_ttft_when_completed() {
    let response = collect_sse(
        concat!(
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\"}}\n\n",
            "data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"private reasoning\"}\n\n",
            "data: {\"type\":\"response.output_item.added\",\"item\":{\"id\":\"fc_123\",\"type\":\"function_call\",\"call_id\":\"call_123\",\"name\":\"lookup\",\"arguments\":\"\"}}\n\n",
            "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_123\",\"delta\":\"{\\\"query\\\":\\\"x\\\"}\"}\n\n",
            "data: {\"type\":\"response.output_item.done\",\"item\":{\"id\":\"fc_123\",\"type\":\"function_call\",\"call_id\":\"call_123\",\"name\":\"lookup\",\"arguments\":\"{\\\"query\\\":\\\"x\\\"}\"}}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":7,\"output_tokens\":2}}}\n\n",
        ),
        Instant::now(),
    )
    .await;

    assert!(response.content.is_empty());
    assert_eq!(response.thinking.as_deref(), Some("private reasoning"));
    assert_eq!(response.tool_calls.len(), 1);
    assert_eq!(response.tool_calls[0].name, "lookup");
    assert_eq!(
        response.tool_calls[0].arguments,
        serde_json::json!({"query": "x"})
    );
    assert_eq!(
        response.ttft_ms, None,
        "reasoning and tool arguments are not visible text"
    );
    assert!(
        response.total_ms.is_some(),
        "response.completed should finish the stream"
    );
}
