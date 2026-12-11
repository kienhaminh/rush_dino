use super::*;

#[tokio::test]
async fn web_fetch_streams_and_truncates_oversized_response_without_buffering_all() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut req_buf = [0u8; 2048];
        let _ = socket.read(&mut req_buf).await;
        let headers =
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\n\r\n";
        let _ = socket.write_all(headers.as_bytes()).await;
        let chunk = "a".repeat(200);
        let frame = format!("{:x}\r\n{chunk}\r\n", chunk.len());
        for _ in 0..10 {
            if socket.write_all(frame.as_bytes()).await.is_err() {
                break;
            }
        }
        let _ = socket.write_all(b"0\r\n\r\n").await;
    });

    let mut tool = WebFetchTool::new().with_allowed_hosts(vec!["127.0.0.1".to_owned()]);
    tool.fetcher.max_response_bytes = 256;
    let out = tool
        .call(
            &ToolContext::default(),
            WebFetchArgs {
                url: format!("http://{addr}/"),
                max_chars: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(out["truncated"], true, "{out}");
    assert!(out["error"]
        .as_str()
        .unwrap_or("")
        .contains("exceeded max 256 bytes"));
    let _ = server.await;
}
