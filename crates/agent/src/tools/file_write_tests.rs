use std::os::unix::fs::symlink;

use tempfile::tempdir;

use super::*;
use crate::tool_contract::Tool;
use serde_json::json;

#[test]
fn rejects_relative_traversal_outside_workspace() {
    let workspace = tempdir().unwrap();
    let err =
        resolve_write_target(workspace.path(), workspace.path(), "../escape.txt").unwrap_err();
    assert!(format!("{err}").contains("path traversal attempt detected"));
}

#[tokio::test]
async fn accepts_absolute_path_through_symlinked_workspace() {
    let root = tempdir().unwrap();
    let real = root.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = root.path().join("link");
    symlink(&real, &link).unwrap();
    let tool = FileWriteTool::new(link.clone(), Arc::new(FileStateStore::default()));

    let requested = link.join("new_dir").join("file.txt");
    let result = tool
        .execute(json!({"path": requested, "content": "hello"}))
        .await
        .unwrap();
    assert!(result.starts_with("Created "), "{result}");
    assert_eq!(
        std::fs::read_to_string(real.join("new_dir/file.txt")).unwrap(),
        "hello"
    );

    let outside = root.path().join("outside.txt");
    let err = tool
        .execute(json!({"path": outside, "content": "escape"}))
        .await
        .unwrap_err();
    assert!(format!("{err}").contains("not under an allowed root"));
    assert!(!outside.exists());
}

#[test]
fn rejects_symlink_inside_workspace_that_escapes_it() {
    let root = tempdir().unwrap();
    let workspace = root.path().join("workspace");
    let outside = root.path().join("outside");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::create_dir(&outside).unwrap();
    symlink(&outside, workspace.join("escape")).unwrap();

    let err = resolve_write_target(&workspace, &workspace, "escape/file.txt").unwrap_err();
    assert!(format!("{err}").contains("not under an allowed root"));
}

#[test]
fn rejects_dangling_symlink_target() {
    let root = tempdir().unwrap();
    let workspace = root.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    symlink(root.path().join("missing.txt"), workspace.join("dangling")).unwrap();

    let err = resolve_write_target(&workspace, &workspace, "dangling").unwrap_err();
    assert!(format!("{err}").contains("dangling symlink"));
}
