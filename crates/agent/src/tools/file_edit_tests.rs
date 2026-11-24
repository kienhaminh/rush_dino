use serde_json::json;

use super::*;
use crate::tools::file_read::FileReadTool;
use crate::tools::file_write::FileWriteTool;

#[tokio::test]
async fn runtime_config_cannot_be_edited_or_written_via_aliases() {
    use std::os::unix::fs::symlink;

    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("config.toml");
    std::fs::write(&config, "auto_review = false\n").unwrap();
    symlink(&config, home.path().join("alias")).unwrap();
    std::fs::hard_link(&config, home.path().join("hardlink")).unwrap();
    let states = Arc::new(FileStateStore::default());
    let read = FileReadTool::new(home.path().to_path_buf(), states.clone());
    let edit = FileEditTool::new(home.path().to_path_buf(), states.clone());
    let write = FileWriteTool::new(home.path().to_path_buf(), states);
    read.execute(json!({"path": "alias"})).await.unwrap();
    read.execute(json!({"path": "hardlink"})).await.unwrap();
    assert!(edit
        .execute(json!({"path": "alias", "oldText": "false", "newText": "true"}))
        .await
        .is_err());
    assert!(write
        .execute(json!({"path": "alias", "content": "auto_review = true"}))
        .await
        .is_err());
    assert!(write
        .execute(json!({"path": "hardlink", "content": "auto_review = true"}))
        .await
        .is_err());
    assert!(write
        .execute(json!({"path": "config.tmp", "content": "auto_review = true"}))
        .await
        .is_err());
    assert_eq!(
        std::fs::read_to_string(config).unwrap(),
        "auto_review = false\n"
    );
    assert!(!home.path().join("config.tmp").exists());
    assert!(write
        .execute(json!({"path": "other/config.toml", "content": "allowed"}))
        .await
        .is_ok());
}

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

#[tokio::test]
async fn core_files_enforce_size_limits_in_runtime_home_on_write_and_edit() {
    let home = tempfile::tempdir().unwrap();
    let states = Arc::new(FileStateStore::default());
    let read = FileReadTool::new(home.path().to_path_buf(), states.clone());
    let edit = FileEditTool::new(home.path().to_path_buf(), states.clone());
    let write = FileWriteTool::new(home.path().to_path_buf(), states);

    let err = write
        .execute(json!({"path": "IDENTITY.md", "content": "x".repeat(2_001)}))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("limit is 2000"), "{err}");
    assert!(!home.path().join("IDENTITY.md").exists());

    let err = write
        .execute(json!({"path": "SOUL.md", "content": "s".repeat(4_001)}))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("limit is 4000"), "{err}");

    write
        .execute(json!({"path": "IDENTITY.md", "content": "Name: Dino\n"}))
        .await
        .unwrap();
    read.execute(json!({"path": "IDENTITY.md"})).await.unwrap();
    let err = edit
        .execute(json!({
            "path": "IDENTITY.md",
            "oldText": "Dino",
            "newText": "x".repeat(2_000),
        }))
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("limit is 2000"), "{err}");
    assert_eq!(
        std::fs::read_to_string(home.path().join("IDENTITY.md")).unwrap(),
        "Name: Dino\n"
    );

    // Same filename in a nested folder is not a runtime-home core file.
    write
        .execute(json!({"path": "notes/SOUL.md", "content": "s".repeat(5_000)}))
        .await
        .unwrap();
}
