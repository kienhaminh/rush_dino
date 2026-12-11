use super::*;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

#[tokio::test]
async fn known_final_answer_is_delivered_before_stream_completion() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (release, wait) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut headers = BufReader::new(&mut socket).lines();
        loop {
            let line = headers.next_line().await.unwrap().expect("request headers");
            if line.is_empty() {
                break;
            }
        }
        socket.write_all(concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"a\",\"type\":\"message\",\"phase\":\"final_answer\"}}\n\n",
            "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"a\",\"delta\":\"live\"}\n\n"
        ).as_bytes()).await.unwrap();
        let _ = wait.await;
        socket
            .write_all(b"data: {\"type\":\"response.completed\"}\n\n")
            .await
            .unwrap();
    });
    let response = reqwest::Client::new()
        .get(format!("http://{address}"))
        .send()
        .await
        .unwrap();
    let (tx, mut rx) = mpsc::channel(8);
    let processor = tokio::spawn(process_responses_stream(response, tx, Instant::now()));
    let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(chunk.delta, "live");
    release.send(()).unwrap();
    assert!(rx.recv().await.unwrap().done);
    processor.await.unwrap();
    server.await.unwrap();
}

#[tokio::test]
async fn failed_response_done_does_not_publish_buffered_text() {
    let body = concat!(
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"a\",\"delta\":\"Working\"}\n\n",
        "data: {\"type\":\"response.done\",\"response\":{\"status\":\"failed\",\"error\":{\"message\":\"failed\"}}}\n\n",
    );
    let response = reqwest::Client::new()
        .get(spawn_sse_server(body.to_owned()).await)
        .send()
        .await
        .unwrap();
    let (tx, mut rx) = mpsc::channel(8);
    process_responses_stream(response, tx, Instant::now()).await;
    let chunk = rx.recv().await.unwrap();
    assert!(chunk.delta.is_empty());
    assert!(chunk.error.is_some());
    assert!(rx.recv().await.is_none());
}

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
async fn resolves_late_phases_and_flushes_unphased_items_at_completion() {
    let body = concat!(
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"a\",\"type\":\"message\"}}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"a\",\"delta\":\"preamble\"}\n\n",
        "data: {\"type\":\"response.output_item.done\",\"output_index\":0,\"item\":{\"id\":\"a\",\"type\":\"message\",\"phase\":\"commentary\"}}\n\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"id\":\"b\",\"type\":\"message\"}}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"b\",\"delta\":\"final\"}\n\n",
        "data: {\"type\":\"response.output_item.done\",\"output_index\":1,\"item\":{\"id\":\"b\",\"type\":\"message\",\"phase\":\"final_answer\"}}\n\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":2,\"item\":{\"id\":\"c\",\"type\":\"message\"}}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"c\",\"delta\":\"legacy\"}\n\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":3,\"item\":{\"id\":\"d\",\"type\":\"message\",\"phase\":\"final_answer\"}}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"d\",\"delta\":\"later\"}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"c\",\"delta\":\" item\"}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"e\",\"output_index\":4,\"delta\":\"working\"}\n\n",
        "data: {\"type\":\"response.output_item.done\",\"output_index\":4,\"item\":{\"id\":\"e\",\"type\":\"message\"}}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"output\":[{\"type\":\"message\",\"id\":\"a\"},{\"type\":\"message\",\"id\":\"b\"},{\"type\":\"message\",\"id\":\"c\"},{\"type\":\"message\",\"id\":\"d\"},{\"type\":\"message\",\"id\":\"e\",\"phase\":\"commentary\"}]}}\n\n",
    );
    let response = reqwest::Client::new()
        .get(spawn_sse_server(body.to_owned()).await)
        .send()
        .await
        .unwrap();
    let (tx, rx) = mpsc::channel(16);
    let ((), result) = tokio::join!(
        process_responses_stream(response, tx, Instant::now()),
        crate::types::ChatResponse::collect(rx)
    );
    assert_eq!(result.unwrap().content, "final\n\nlegacy item\n\nlater");
}

#[tokio::test]
async fn separates_message_phases_by_item_identity_and_preserves_other_output() {
    let body = concat!(
        "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"msg_comment\",\"type\":\"message\",\"phase\":\"commentary\"}}\n\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":1,\"item\":{\"id\":\"msg_final\",\"type\":\"message\",\"phase\":\"final_answer\"}}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"msg_comment\",\"output_index\":0,\"delta\":\"Checking. \"}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"msg_final\",\"output_index\":1,\"delta\":\"Answer. \"}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"output_index\":0,\"delta\":\"Done.\"}\n\n",
        "data: {\"type\":\"response.refusal.delta\",\"item_id\":\"msg_final\",\"delta\":\"Refusal.\"}\n\n",
        "data: {\"type\":\"response.output_item.added\",\"output_index\":2,\"item\":{\"id\":\"msg_unphased\",\"type\":\"message\"}}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"output_index\":2,\"delta\":\"Another\"}\n\n",
        "data: {\"type\":\"response.output_text.delta\",\"item_id\":\"msg_unphased\",\"output_index\":2,\"delta\":\" answer.\"}\n\n",
        "data: {\"type\":\"response.reasoning_summary_text.delta\",\"delta\":\"Reasoning.\"}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":7,\"output_tokens\":3}}}\n\n",
    );
    let url = spawn_sse_server(body.to_owned()).await;
    let response = reqwest::Client::new().get(url).send().await.unwrap();
    let (tx, rx) = mpsc::channel(16);
    let ((), result) = tokio::join!(
        process_responses_stream(response, tx, Instant::now()),
        crate::types::ChatResponse::collect(rx)
    );
    let result = result.unwrap();
    assert_eq!(result.content, "Answer. Refusal.\n\nAnother answer.");
    assert_eq!(result.thinking.as_deref(), Some("Reasoning."));
    assert_eq!(result.usage.unwrap().total_tokens, 10);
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
