use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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

#[tokio::test]
async fn process_responses_stream_collects_function_call_arguments_from_item_id_deltas() {
    let sse_body = concat!(
        "data: {\"type\":\"response.output_item.added\",\"item\":{\"id\":\"fc_123\",\"type\":\"function_call\",\"call_id\":\"call_123\",\"name\":\"file_write\",\"arguments\":\"\"}}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_123\",\"output_index\":0,\"delta\":\"{\\\"path\\\":\\\"note.md\\\",\\\"content\\\":\\\"hello\\\"}\"}\n\n",
        "data: {\"type\":\"response.output_item.done\",\"item\":{\"id\":\"fc_123\",\"type\":\"function_call\",\"call_id\":\"call_123\",\"name\":\"file_write\",\"arguments\":\"{\\\"path\\\":\\\"note.md\\\",\\\"content\\\":\\\"hello\\\"}\"}}\n\n",
        "data: {\"type\":\"response.completed\"}\n\n",
    )
    .to_owned();

    let url = spawn_sse_server(sse_body).await;
    let response = reqwest::Client::new().get(&url).send().await.unwrap();
    let (tx, mut rx) = mpsc::channel(8);

    process_responses_stream(response, tx, Instant::now()).await;

    let mut tool_calls = Vec::new();
    while let Some(chunk) = rx.recv().await {
        tool_calls.extend(chunk.tool_calls);
        if chunk.done {
            break;
        }
    }

    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].name, "file_write");
    assert_eq!(
        tool_calls[0].arguments,
        json!({
            "path": "note.md",
            "content": "hello"
        })
    );
}

#[tokio::test]
async fn process_responses_stream_handles_split_utf8_chunks_and_multi_delta_args() {
    let sse_body = concat!(
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hello 🦀\"}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\" 世界\"}\n\n",
        "data: {\"type\":\"response.output_item.added\",\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"echo\",\"arguments\":\"\"}}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"delta\":\"{\\\"msg\\\":\\\"\"}\n\n",
        "data: {\"type\":\"response.function_call_arguments.delta\",\"item_id\":\"fc_1\",\"delta\":\"🦀\\\"}\"}\n\n",
        "data: {\"type\":\"response.output_item.done\",\"item\":{\"id\":\"fc_1\",\"type\":\"function_call\",\"call_id\":\"call_1\",\"name\":\"echo\",\"arguments\":\"{\\\"msg\\\":\\\"🦀\\\"}\"}}\n\n",
        "data: {\"type\":\"response.completed\"}\n\n",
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

    let response = reqwest::Client::new()
        .get(format!("http://127.0.0.1:{port}"))
        .send()
        .await
        .unwrap();
    let (tx, rx) = mpsc::channel(16);
    let ((), collected) = tokio::join!(
        process_responses_stream(response, tx, Instant::now()),
        crate::types::ChatResponse::collect(rx)
    );
    server.await.unwrap();

    let collected = collected.unwrap();
    assert_eq!(collected.content, "Hello 🦀 世界");
    assert_eq!(collected.tool_calls.len(), 1);
    assert_eq!(collected.tool_calls[0].arguments, json!({"msg": "🦀"}));
}
