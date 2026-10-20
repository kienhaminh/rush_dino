use serde_json::json;

use super::*;

const SETTINGS: &str = "[server]\nhost = 0.0.0.0\nport = 8080\n";

async fn edit(old_text: &str) -> (tempfile::TempDir, Result<String>) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("settings.ini"), SETTINGS).unwrap();
    let tool = FileEditTool::new(dir.path().to_path_buf());
    let result = tool
        .execute(json!({"path": "settings.ini", "oldText": old_text, "newText": "port = 9090"}))
        .await;
    (dir, result)
}

#[tokio::test]
async fn a_miss_shows_the_line_that_differs_only_in_whitespace() {
    let (dir, result) = edit("port=8080").await;
    let error = result.unwrap_err().to_string();
    assert!(error.contains("3: port = 8080"), "{error}");
    let unchanged = std::fs::read_to_string(dir.path().join("settings.ini")).unwrap();
    assert_eq!(unchanged, SETTINGS);
}

#[tokio::test]
async fn a_miss_with_no_near_line_says_to_read_the_file() {
    let (_dir, result) = edit("timeout = 30").await;
    let error = result.unwrap_err().to_string();
    assert!(error.contains("Read the file"), "{error}");
    assert!(!error.contains("apart from whitespace"), "{error}");
}

#[tokio::test]
async fn an_exact_match_still_edits() {
    let (dir, result) = edit("port = 8080").await;
    result.unwrap();
    let edited = std::fs::read_to_string(dir.path().join("settings.ini")).unwrap();
    assert!(edited.contains("port = 9090"));
}
