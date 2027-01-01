mod common;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use common::TempDir;
use rushdino_agent::{
    tool_registry::Tool,
    tools::{BashTool, MAX_STATUS_CHARS, ReadFileTool, StatusTool, WebFetchTool, WriteFileTool},
};
use serde_json::json;

#[tokio::test]
async fn write_and_read_file_handle_subdirs_paging_and_traversal() {
    let tmp = TempDir::new("fs");
    let writer = WriteFileTool::new(&tmp.0);
    let reader = ReadFileTool::new(&tmp.0);

    let write_out = writer
        .execute(json!({
            "path": "a/b/sample.txt",
            "content": "line1\nline2\nline3\nline4\nline5"
        }))
        .await;
    assert!(!write_out.is_error, "{}", write_out.content);
    assert!(write_out.content.contains("a/b/sample.txt"));

    let read_out = reader
        .execute(json!({ "path": "a/b/sample.txt", "offset": 2, "limit": 2 }))
        .await;
    assert!(!read_out.is_error, "{}", read_out.content);
    assert!(read_out.content.contains("2: line2\n3: line3"));
    assert!(
        read_out
            .content
            .contains("truncated (2 more lines; next offset: 4)")
    );

    let missing = reader.execute(json!({ "path": "missing.txt" })).await;
    assert!(missing.is_error);

    let escape_write = writer
        .execute(json!({ "path": "../escape.txt", "content": "nope" }))
        .await;
    assert!(escape_write.is_error);
    assert!(escape_write.content.contains("escapes"));

    let escape_read = reader.execute(json!({ "path": "../escape.txt" })).await;
    assert!(escape_read.is_error);
}

#[tokio::test]
async fn bash_handles_success_nonzero_timeout_and_blank_command() {
    let tmp = TempDir::new("bash");
    let bash = BashTool::new(&tmp.0).with_timeout(Duration::from_millis(200));

    let ok = bash.execute(json!({ "command": "echo hello" })).await;
    assert!(!ok.is_error, "{}", ok.content);
    assert_eq!(ok.content.trim(), "hello");

    let fail = bash
        .execute(json!({ "command": "echo out; echo err >&2; exit 7" }))
        .await;
    assert!(fail.is_error);
    assert!(fail.content.contains("exit_code: 7"));
    assert!(fail.content.contains("out"));
    assert!(fail.content.contains("err"));

    let timed = bash.execute(json!({ "command": "sleep 2" })).await;
    assert!(timed.is_error);
    assert!(timed.content.contains("timed out"));

    let blank = bash.execute(json!({ "command": "   " })).await;
    assert!(blank.is_error);
}

#[tokio::test]
async fn web_fetch_rejects_invalid_or_non_http_or_private_urls() {
    let tool = WebFetchTool::new().with_timeout(Duration::from_secs(5));

    let bad_scheme = tool.execute(json!({ "url": "file:///etc/passwd" })).await;
    assert!(bad_scheme.is_error);
    assert!(bad_scheme.content.contains("URL rejected"));

    let ssrf = tool
        .execute(json!({ "url": "http://127.0.0.1/secret" }))
        .await;
    assert!(ssrf.is_error);
    assert!(ssrf.content.contains("SSRF"));

    let invalid = tool.execute(json!({ "url": "not a url" })).await;
    assert!(invalid.is_error);
    assert!(invalid.content.contains("URL rejected"));
}

#[tokio::test]
async fn update_status_normalizes_and_validates_length() {
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let seen_cb = Arc::clone(&seen);
    let tool = StatusTool::new(Some(Arc::new(move |text| {
        seen_cb.lock().unwrap().push(text);
    })));

    let ok = tool
        .execute(json!({ "status": "  Checking   config\tfiles  " }))
        .await;
    assert!(!ok.is_error, "{}", ok.content);
    assert_eq!(seen.lock().unwrap().as_slice(), ["Checking config files"]);

    let empty = tool.execute(json!({ "status": "   " })).await;
    assert!(empty.is_error);

    let too_long = "a".repeat(MAX_STATUS_CHARS + 1);
    let rejected = tool.execute(json!({ "status": too_long })).await;
    assert!(rejected.is_error);
}
