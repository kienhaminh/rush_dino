use std::{fs, sync::Arc};

use rushdino_client_rpc::RpcMessage;
use rushdino_local_client::{
    tools::register_default_tools, LocalPolicy, LocalToolExecutor, LocalToolRegistry, TaskManager,
};
use serde_json::{json, Value};

fn make_executor(home: &std::path::Path, rd_home: &std::path::Path) -> LocalToolExecutor {
    let registry = Arc::new(LocalToolRegistry::new());
    register_default_tools(&registry);
    let policy = Arc::new(LocalPolicy::with_homes(
        Some(home.to_path_buf()),
        Some(rd_home.to_path_buf()),
    ));
    let task_manager = Arc::new(TaskManager::new());
    LocalToolExecutor::new(registry, policy, task_manager)
}

#[tokio::test]
async fn default_tools_read_files_and_run_commands_in_the_specified_directory() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let rd_home = home.join(".rushdino");
    fs::create_dir_all(&rd_home).unwrap();
    let exec = make_executor(&home, &rd_home);

    let names: Vec<_> = exec.specs().into_iter().map(|tool| tool.name).collect();
    assert_eq!(names, ["bash", "read", "view_image"]);
    for retired in ["glob", "grep", "write", "edit"] {
        let RpcMessage::ToolResult { ok, error, .. } =
            exec.invoke(retired.into(), retired, json!({}), None).await
        else {
            panic!("expected ToolResult");
        };
        assert!(!ok);
        assert_eq!(error.unwrap(), format!("Unknown local tool: {retired}"));
    }

    let project = home.join("Code/demo");
    fs::create_dir_all(&project).unwrap();
    fs::write(
        project.join("main.rs"),
        "fn main() {\n    println!(\"hi\");\n}\n",
    )
    .unwrap();

    let RpcMessage::ToolResult { ok, output, .. } = exec
        .invoke(
            "read-file".into(),
            "read",
            json!({"path": "~/Code/demo/main.rs", "offset": 0, "limit": 10}),
            None,
        )
        .await
    else {
        panic!("expected ToolResult");
    };
    assert!(ok);
    let read_text = output.unwrap().as_str().unwrap().to_owned();
    assert!(read_text.contains("2\t    println!(\"hi\");"));

    assert!(read_text.starts_with("[revision: "));

    let RpcMessage::ToolResult {
        ok, output, error, ..
    } = exec
        .invoke(
            "run-command".into(),
            "bash",
            json!({"command": "cat main.rs", "cwd": "~/Code/demo"}),
            None,
        )
        .await
    else {
        panic!("expected ToolResult");
    };
    assert!(ok, "bash failed: {error:?}");
    let bash_out: Value = output.unwrap();
    assert!(bash_out.as_str().unwrap().contains("println!(\"hi\")"));
}

#[tokio::test]
async fn executor_supports_timeout_and_cancellation() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let rd_home = home.join(".rushdino");
    fs::create_dir_all(&rd_home).unwrap();
    let exec = Arc::new(make_executor(&home, &rd_home));

    // Timeout
    let RpcMessage::ToolResult { ok, error, .. } = exec
        .invoke(
            "t1".into(),
            "bash",
            json!({"command": "sleep 5"}),
            Some(100),
        )
        .await
    else {
        panic!("expected ToolResult");
    };
    assert!(!ok);
    assert!(error.unwrap().contains("timed out"));

    // Explicit cancellation via TaskManager
    let exec_bg = exec.clone();
    let handle = tokio::spawn(async move {
        exec_bg
            .invoke("c1".into(), "bash", json!({"command": "sleep 5"}), None)
            .await
    });

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(exec.cancel("c1"));

    let RpcMessage::ToolResult { ok, error, .. } = handle.await.unwrap() else {
        panic!("expected ToolResult");
    };
    assert!(!ok);
    assert!(error.unwrap().contains("cancelled"));
}
