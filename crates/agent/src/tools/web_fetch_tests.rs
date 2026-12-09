use super::*;

#[test]
fn extract_main_content_selection_cases() {
    let html = r#"<html><body><nav>Menu</nav><main><h1>Article</h1><p>Content</p></main><footer>Foot</footer></body></html>"#;
    let result = extract_main_content(html);
    assert!(result.contains("<h1>Article</h1>"));
    assert!(result.contains("<p>Content</p>"));
    assert!(!result.contains("Menu"), "nav should be excluded");
    assert!(!result.contains("Foot"), "footer should be excluded");

    let html = r#"<html><body><h1>Title</h1><p>Body content</p></body></html>"#;
    let result = extract_main_content(html);
    assert!(result.contains("<h1>Title</h1>"));
    assert!(result.contains("Body content"));

    let html = "<h1>No body or main</h1><p>Just fragments</p>";
    let result = extract_main_content(html);
    assert_eq!(result, html);

    let html = r#"<HTML><BODY><MAIN class="content"><p>Hello</p></MAIN></BODY></HTML>"#;
    let result = extract_main_content(html);
    assert!(result.contains("<p>Hello</p>"));
    assert!(!result.contains("<BODY>"));
}

#[test]
fn strip_html_removes_script_and_style() {
    let html = "<div><script>alert('x')</script><style>.a{}</style><p>Hello</p></div>";
    let plain = strip_html(html);
    assert!(plain.contains("Hello"));
    assert!(!plain.contains("alert"));
    assert!(!plain.contains(".a{}"));
}

#[test]
fn unicode_case_expanding_chars_do_not_panic_html_extraction() {
    let html = "<html><body>İKẞ<main><p>İKẞ Content</p><script>x</script></main></body></html>";
    let main = extract_main_content(html);
    assert!(main.contains("Content"));
    let plain = strip_html(html);
    assert!(plain.contains("Content"));
}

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
    tool.max_response_bytes = 256;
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
