use std::{fs, io::Write};

use tempfile::NamedTempFile;

use serde_json::json;

use super::*;
use crate::tool_contract::Tool;

fn make_tool(home_dir: PathBuf) -> FileReadTool {
    FileReadTool::new(home_dir, Arc::default())
}

#[tokio::test]
async fn sensitive_files_are_denied_for_absolute_and_relative_paths() {
    let home_dir = tempfile::tempdir().unwrap();
    // Create the file so the path exists (denial should happen before open).
    let creds_path = home_dir.path().join("credentials.toml");
    fs::write(&creds_path, "tinyfish_api_key = \"sk-secret\"").unwrap();

    let tool = make_tool(home_dir.path().to_path_buf());
    let result = tool
        .execute(json!({"path": creds_path.to_str().unwrap()}))
        .await;

    assert!(result.is_err(), "credentials.toml must be denied");
    assert!(result.unwrap_err().to_string().contains("Access denied"));

    let home_dir = tempfile::tempdir().unwrap();
    fs::write(home_dir.path().join("credentials.toml"), "secret = \"x\"").unwrap();

    let tool = make_tool(home_dir.path().to_path_buf());
    let result = tool.execute(json!({"path": "credentials.toml"})).await;

    assert!(
        result.is_err(),
        "credentials.toml must be denied via relative path"
    );
    assert!(result.unwrap_err().to_string().contains("Access denied"));

    let home_dir = tempfile::tempdir().unwrap();
    let env_path = home_dir.path().join(".env");
    fs::write(&env_path, "SECRET=value").unwrap();

    let tool = make_tool(home_dir.path().to_path_buf());
    let result = tool
        .execute(json!({"path": env_path.to_str().unwrap()}))
        .await;

    assert!(result.is_err(), ".env must be denied");
    assert!(result.unwrap_err().to_string().contains("Access denied"));
}

#[tokio::test]
async fn an_env_template_is_readable_but_a_real_env_file_is_not() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join(".env.example"), "API_KEY=\nPORT=3000\n").unwrap();
    fs::write(dir.path().join(".env.local"), "API_KEY=sk-real\n").unwrap();
    let tool = make_tool(dir.path().to_path_buf());

    let template = dir.path().join(".env.example");
    let text = tool
        .execute(json!({"path": template.to_str().unwrap()}))
        .await
        .expect(".env.example is a template, not a secret");
    assert!(text.contains("PORT=3000"), "{text}");

    let real = dir.path().join(".env.local");
    let error = tool
        .execute(json!({"path": real.to_str().unwrap()}))
        .await
        .unwrap_err()
        .to_string();
    assert!(error.contains("Access denied"), "{error}");
}

#[tokio::test]
async fn missing_project_file_reports_not_found() {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir_all(home.path().join("work/project")).unwrap();
    let err = make_tool(home.path().to_owned())
        .execute(json!({"path":"project/missing.md"}))
        .await
        .unwrap_err();
    assert!(err
        .to_string()
        .contains("File not found: project/missing.md"));
}

#[tokio::test]
async fn relative_traversal_is_rejected() {
    let home = tempfile::tempdir().unwrap();
    let tool = FileReadTool::new(home.path().to_path_buf(), Arc::default());

    let result = tool
        .execute(serde_json::json!({ "path": "../../../etc/passwd" }))
        .await;
    assert!(result.is_err(), "path traversal should be rejected");
}

#[tokio::test]
async fn offset_and_limit_plans() {
    let mut tmp = NamedTempFile::new().expect("create temp file");
    write!(tmp, "a\nb\nc\nd\ne").unwrap();

    let home_dir = tempfile::tempdir().unwrap();
    let tool = make_tool(home_dir.path().to_path_buf());
    let abs_path = tmp.path().to_str().unwrap().to_owned();

    let result = tool
        .execute(json!({"path": abs_path, "offset": 1, "limit": 2}))
        .await
        .unwrap();

    assert!(result.contains("2\tb"));
    assert!(result.contains("3\tc"));
    assert!(!result.contains("1\ta"));
    assert!(!result.contains("4\td"));
    assert!(result.contains("[lines 2-3 of 5 total; continue with offset 3]"));
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_to_credentials_toml_is_denied() {
    let home_dir = tempfile::tempdir().unwrap();
    let creds = home_dir.path().join("credentials.toml");
    fs::write(&creds, "api_key = 'secret'").unwrap();
    let workspace = home_dir.path().join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let link = workspace.join("innocent.txt");
    std::os::unix::fs::symlink(&creds, &link).unwrap();

    let tool = make_tool(home_dir.path().to_path_buf());
    let result = tool
        .execute(json!({"path": "workspace/innocent.txt"}))
        .await;
    assert!(
        result.is_err(),
        "symlink to credentials.toml must be denied"
    );
    assert!(result.unwrap_err().to_string().contains("Access denied"));
}

#[tokio::test]
async fn remote_client_read_allows_main_and_teammates_but_blocks_channels() {
    use std::{sync::Mutex, time::Duration};

    use crate::{
        caller::Turn,
        client_gateway::{ClientGateway, RemoteClientTool},
        tool_contract::ToolContext,
    };
    use rushdino_client_rpc::RemoteToolSpec;

    struct MockGateway(Mutex<Vec<serde_json::Value>>);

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
            _client_id: &str,
            _tool_name: &str,
            arguments: serde_json::Value,
            _timeout: Option<Duration>,
        ) -> rushdino_common::Result<serde_json::Value> {
            self.0.lock().unwrap().push(arguments);
            Ok(json!("1\thello from desktop\n"))
        }
    }

    let gateway = Arc::new(MockGateway(Mutex::new(Vec::new())));
    let tool = RemoteClientTool::new(
        "desktop-1",
        RemoteToolSpec {
            name: "read".into(),
            description: "Read local file".into(),
            parameters: json!({"type": "object"}),
            category: Some("files".into()),
            concurrency_safe: true,
            timeout_secs: Some(30),
        },
        gateway.clone(),
    );

    let main_ctx = ToolContext {
        turn: Turn::Main,
        delegation_depth: 0,
        ..Default::default()
    };
    let teammate_ctx = ToolContext {
        turn: Turn::Agent,
        delegation_depth: 1,
        actor_id: "pm".into(),
        ..Default::default()
    };

    for ctx in [&main_ctx, &teammate_ctx] {
        let out = tool
            .execute_with_context(ctx, json!({"path": "~/Code/RushDino/README.md"}))
            .await
            .unwrap();
        assert_eq!(out, "1\thello from desktop\n");
    }
    assert_eq!(gateway.0.lock().unwrap().len(), 2);

    for channel_ctx in [
        ToolContext {
            channel_group: true,
            ..Default::default()
        },
        ToolContext {
            channel_receipt_id: Some("receipt-1".into()),
            ..Default::default()
        },
        ToolContext {
            telegram_card_dm_id: Some("dm-1".into()),
            ..Default::default()
        },
    ] {
        let err = tool
            .execute_with_context(&channel_ctx, json!({"path": "~/Code/RushDino/README.md"}))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("external channels"), "{err}");
    }
}
