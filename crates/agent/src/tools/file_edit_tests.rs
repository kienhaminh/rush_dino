use serde_json::json;

use super::*;
use crate::tool_contract::Tool;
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
        .execute(json!({"path": "settings.ini", "old_text": old_text, "new_text": "port = 9090"}))
        .await;
    (fixture, result)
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
            {"old_text": "0.0.0.0", "new_text": "127.0.0.1"},
            // Older calls spelled the keys in camelCase.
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
async fn malformed_edit_arguments_are_refused() {
    let fixture = Fixture::new();
    for (args, expected) in [
        (json!({"path": "settings.ini"}), "old_text is required"),
        (
            json!({"path": "settings.ini", "edits": [{"old_text": "a"}]}),
            "new_text",
        ),
        (
            json!({"path": "settings.ini", "edits": [], "old_text": "a", "new_text": "b"}),
            "not both",
        ),
        (json!({"path": "settings.ini", "edits": "x"}), "sequence"),
    ] {
        let error = fixture.edit.execute(args).await.unwrap_err().to_string();
        assert!(error.contains(expected), "{error}");
    }
}

#[tokio::test]
async fn remote_client_tool_dispatches_for_teammates_and_blocks_channels() {
    use std::{sync::Mutex, time::Duration};

    use crate::{
        caller::Turn,
        client_gateway::{ClientGateway, RemoteClientTool},
        tool_contract::ToolContext,
    };
    use rushdino_client_rpc::RemoteToolSpec;

    struct MockGateway(Mutex<Vec<(String, String, serde_json::Value)>>);

    #[async_trait::async_trait]
    impl ClientGateway for MockGateway {
        fn is_client_connected(&self, _client_id: &str) -> bool {
            true
        }

        fn connected_clients(&self) -> Vec<String> {
            vec!["desktop-1".into()]
        }

        async fn invoke_tool(
            &self,
            client_id: &str,
            tool_name: &str,
            arguments: serde_json::Value,
            _timeout: Option<Duration>,
        ) -> rushdino_common::Result<serde_json::Value> {
            self.0
                .lock()
                .unwrap()
                .push((client_id.to_owned(), tool_name.to_owned(), arguments));
            Ok(json!("Edited ~/Code/app.rs (1 edit, 1 replacement)."))
        }
    }

    let gateway = Arc::new(MockGateway(Mutex::new(Vec::new())));
    let tool = RemoteClientTool::new(
        "desktop-1",
        RemoteToolSpec {
            name: "edit".into(),
            description: "Edit local file".into(),
            parameters: json!({"type": "object"}),
            category: Some("files".into()),
            concurrency_safe: false,
            timeout_secs: Some(30),
        },
        gateway.clone(),
    );

    let teammate_ctx = ToolContext {
        turn: Turn::Agent,
        delegation_depth: 1,
        actor_id: "pm".into(),
        ..Default::default()
    };
    let out = tool
        .execute_with_context(
            &teammate_ctx,
            json!({
                "path": "~/Code/app.rs",
                "expected_revision": "rev",
                "old_text": "foo",
                "new_text": "bar"
            }),
        )
        .await
        .unwrap();
    assert!(out.contains("Edited ~/Code/app.rs"));
    assert_eq!(gateway.0.lock().unwrap().len(), 1);

    let channel_ctx = ToolContext {
        channel_group: true,
        ..Default::default()
    };
    let err = tool
        .execute_with_context(
            &channel_ctx,
            json!({
                "path": "~/Code/app.rs",
                "expected_revision": "rev",
                "old_text": "foo",
                "new_text": "bar"
            }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(err.contains("external channels"), "{err}");
}

#[tokio::test]
async fn allowing_absolute_paths_edits_outside_workspace_when_unfenced_and_blocks_sensitive_or_fenced(
) {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("app.rs");
    let env_file = outside.path().join(".env");
    std::fs::write(&target, "let x = 1;\n").unwrap();
    std::fs::write(&env_file, "API_KEY=secret\n").unwrap();

    let states = Arc::new(FileStateStore::default());
    let read = FileReadTool::new(home.path().to_path_buf(), states.clone());
    let edit = FileEditTool::new(home.path().to_path_buf(), states).allowing_absolute_paths();

    read.execute(json!({"path": target.to_str().unwrap()}))
        .await
        .unwrap();

    let out = edit
        .execute(json!({
            "path": target.to_str().unwrap(),
            "old_text": "let x = 1;",
            "new_text": "let x = 2;"
        }))
        .await
        .unwrap();
    assert!(out.contains("1 replacement"), "{out}");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "let x = 2;\n");

    let env_err = edit
        .execute(json!({
            "path": env_file.to_str().unwrap(),
            "old_text": "API_KEY=secret",
            "new_text": "API_KEY=hacked"
        }))
        .await
        .unwrap_err()
        .to_string();
    assert!(env_err.contains("Access denied"), "{env_err}");

    let fenced_ctx = ToolContext {
        workspace_fenced: true,
        workspace_override: Some(home.path().to_path_buf()),
        ..Default::default()
    };
    let fenced_err = edit
        .execute_with_context(
            &fenced_ctx,
            json!({
                "path": target.to_str().unwrap(),
                "old_text": "let x = 2;",
                "new_text": "let x = 3;"
            }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(fenced_err.contains("invalid path"), "{fenced_err}");
}
