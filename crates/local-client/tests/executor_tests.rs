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
async fn read_edit_write_glob_grep_and_bash_work_end_to_end() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().canonicalize().unwrap();
    let rd_home = home.join(".rushdino");
    fs::create_dir_all(&rd_home).unwrap();
    let exec = make_executor(&home, &rd_home);

    assert_eq!(exec.specs().len(), 7);
    assert!(exec.specs().iter().any(|s| s.name == "view_image"));

    // 1. Write new file
    let RpcMessage::ToolResult {
        ok, output, error, ..
    } = exec
        .invoke(
            "r1".into(),
            "write",
            json!({
                "path": "~/Code/demo/main.rs",
                "content": "fn main() {\n    println!(\"hi\");\n}\n"
            }),
            None,
        )
        .await
    else {
        panic!("expected ToolResult");
    };
    assert!(ok, "write failed: {error:?}");
    assert!(output.unwrap().as_str().unwrap().contains("Created"));

    fs::write(home.join("Code/demo/.env"), "API_KEY=secret").unwrap();
    fs::write(home.join("Code/demo/bin.dat"), b"abc\0def").unwrap();

    // 2. Read file
    let RpcMessage::ToolResult { ok, output, .. } = exec
        .invoke(
            "r2".into(),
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

    let revision = read_text
        .lines()
        .next()
        .unwrap()
        .strip_prefix("[revision: ")
        .unwrap()
        .strip_suffix(']')
        .unwrap()
        .to_owned();

    // 3. Edit with wrong text fails cleanly without mutating
    let RpcMessage::ToolResult { ok, error, .. } = exec
        .invoke(
            "r3".into(),
            "edit",
            json!({
                "path": "~/Code/demo/main.rs",
                "expected_revision": revision,
                "edits": [
                    {"old_text": "hi", "new_text": "hello"},
                    {"old_text": "missing", "new_text": "x"}
                ]
            }),
            None,
        )
        .await
    else {
        panic!("expected ToolResult");
    };
    assert!(!ok);
    assert!(error.unwrap().contains("old_text not found"));

    // 4. Valid edit succeeds
    let RpcMessage::ToolResult { ok, output, .. } = exec
        .invoke(
            "r4".into(),
            "edit",
            json!({
                "path": "~/Code/demo/main.rs",
                "expected_revision": revision,
                "old_text": "hi",
                "new_text": "hello"
            }),
            None,
        )
        .await
    else {
        panic!("expected ToolResult");
    };
    assert!(ok);
    assert!(output.unwrap().as_str().unwrap().contains("1 replacement"));

    // 5. Glob & Grep skip sensitive .env and binary files
    let RpcMessage::ToolResult { ok, output, .. } = exec
        .invoke(
            "r5".into(),
            "glob",
            json!({"pattern": "**/*.rs", "path": "~/Code/demo"}),
            None,
        )
        .await
    else {
        panic!("expected ToolResult");
    };
    assert!(ok);
    assert_eq!(output.unwrap()["total"], 1);

    let RpcMessage::ToolResult { ok, output, .. } = exec
        .invoke(
            "r6".into(),
            "grep",
            json!({"pattern": "hello|API_KEY|abc", "path": "~/Code/demo", "output_mode": "files"}),
            None,
        )
        .await
    else {
        panic!("expected ToolResult");
    };
    assert!(ok);
    let grep_out = output.unwrap();
    assert_eq!(grep_out["count"], 1);
    assert!(grep_out["files"][0].as_str().unwrap().ends_with("main.rs"));

    // 6. Local bash executes inside specified cwd
    let RpcMessage::ToolResult {
        ok, output, error, ..
    } = exec
        .invoke(
            "r7".into(),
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
    assert!(bash_out.as_str().unwrap().contains("hello"));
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
