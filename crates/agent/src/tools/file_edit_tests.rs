use serde_json::json;

use super::*;
use crate::tools::file_read::FileReadTool;

const SETTINGS: &str = "[server]\nhost = 0.0.0.0\nport = 8080\n";

struct Fixture {
    dir: tempfile::TempDir,
    edit: FileEditTool,
    read: FileReadTool,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("settings.ini"), SETTINGS).unwrap();
        let states = Arc::new(FileStateStore::default());
        Self {
            edit: FileEditTool::new(dir.path().to_path_buf(), states.clone()),
            read: FileReadTool::new(dir.path().to_path_buf(), states),
            dir,
        }
    }

    async fn read(&self) {
        let path = self.dir.path().join("settings.ini");
        self.read
            .execute(json!({"path": path.to_str().unwrap()}))
            .await
            .unwrap();
    }

    fn content(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("settings.ini")).unwrap()
    }
}

async fn edit_once(old_text: &str) -> (Fixture, Result<String>) {
    let fixture = Fixture::new();
    fixture.read().await;
    let result = fixture
        .edit
        .execute(json!({"path": "settings.ini", "oldText": old_text, "newText": "port = 9090"}))
        .await;
    (fixture, result)
}

#[tokio::test]
async fn a_miss_shows_the_line_that_differs_only_in_whitespace() {
    let (fixture, result) = edit_once("port=8080").await;
    let error = result.unwrap_err().to_string();
    assert!(error.contains("3: port = 8080"), "{error}");
    assert_eq!(fixture.content(), SETTINGS);
}

#[tokio::test]
async fn a_miss_with_no_near_line_says_to_read_the_file() {
    let (_fixture, result) = edit_once("timeout = 30").await;
    let error = result.unwrap_err().to_string();
    assert!(error.contains("Read the file"), "{error}");
    assert!(!error.contains("apart from whitespace"), "{error}");
}

#[tokio::test]
async fn the_single_edit_shape_still_edits_and_returns_a_diff() {
    let (fixture, result) = edit_once("port = 8080").await;
    let output = result.unwrap();
    assert!(fixture.content().contains("port = 9090"));
    assert!(output.contains("(1 edit, 1 replacement)"), "{output}");
    assert!(output.contains("@@ -1,3 +1,3 @@"), "{output}");
    assert!(output.contains("-port = 8080\n+port = 9090"), "{output}");
}

#[tokio::test]
async fn an_edits_list_applies_every_edit_in_one_write() {
    let fixture = Fixture::new();
    fixture.read().await;
    let output = fixture
        .edit
        .execute(json!({"path": "settings.ini", "edits": [
            {"oldText": "0.0.0.0", "newText": "127.0.0.1"},
            {"oldText": "8080", "newText": "9090"}
        ]}))
        .await
        .unwrap();
    assert_eq!(
        fixture.content(),
        "[server]\nhost = 127.0.0.1\nport = 9090\n"
    );
    assert!(output.contains("(2 edits, 2 replacements)"), "{output}");
}

#[tokio::test]
async fn an_edit_before_any_read_is_refused() {
    let fixture = Fixture::new();
    let error = fixture
        .edit
        .execute(json!({"path": "settings.ini", "oldText": "8080", "newText": "9090"}))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("read it before editing it"), "{error}");
    assert_eq!(fixture.content(), SETTINGS);
}

#[tokio::test]
async fn malformed_edit_arguments_are_refused() {
    let fixture = Fixture::new();
    for (args, expected) in [
        (json!({"path": "settings.ini"}), "oldText is required"),
        (
            json!({"path": "settings.ini", "edits": [{"oldText": "a"}]}),
            "edits[0].newText is required",
        ),
        (
            json!({"path": "settings.ini", "edits": [], "oldText": "a", "newText": "b"}),
            "not both",
        ),
        (
            json!({"path": "settings.ini", "edits": "x"}),
            "must be an array",
        ),
    ] {
        let error = fixture.edit.execute(args).await.unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
}
