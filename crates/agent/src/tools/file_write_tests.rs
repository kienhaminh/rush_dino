use crate::file_state::FileStateStore;
use std::os::unix::fs::symlink;
use std::sync::Arc;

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

#[tokio::test]
async fn allowing_absolute_paths_writes_outside_workspace_when_unfenced_and_blocks_sensitive_or_fenced(
) {
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("nested/note.md");
    let env_file = outside.path().join(".env");

    let tool = FileWriteTool::new(
        home.path().to_path_buf(),
        Arc::new(FileStateStore::default()),
    )
    .allowing_absolute_paths();

    let out = tool
        .execute(json!({
            "path": target.to_str().unwrap(),
            "content": "hello local\n"
        }))
        .await
        .unwrap();
    assert!(out.starts_with("Created "), "{out}");
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "hello local\n");

    let env_err = tool
        .execute(json!({
            "path": env_file.to_str().unwrap(),
            "content": "SECRET=1\n"
        }))
        .await
        .unwrap_err()
        .to_string();
    assert!(env_err.contains("Access denied"), "{env_err}");

    let fenced_ctx = crate::tool_contract::ToolContext {
        space_binding: crate::space_binding::SpaceBinding::legacy_pinned("m-write", home.path()),
        workspace_override: Some(home.path().to_path_buf()),
        ..Default::default()
    };
    let fenced_err = tool
        .execute_with_context(
            &fenced_ctx,
            json!({
                "path": outside.path().join("blocked.md").to_str().unwrap(),
                "content": "nope\n"
            }),
        )
        .await
        .unwrap_err()
        .to_string();
    assert!(
        fenced_err.contains("not under an allowed root"),
        "{fenced_err}"
    );
}
