use std::os::unix::fs::symlink;

use tempfile::tempdir;

use super::*;

#[test]
fn rejects_relative_traversal_outside_workspace() {
    let workspace = tempdir().unwrap();
    let err = resolve_write_target(workspace.path(), "../escape.txt").unwrap_err();
    assert!(format!("{err}").contains("path traversal attempt detected"));
}

#[test]
fn accepts_absolute_path_through_symlinked_workspace() {
    let root = tempdir().unwrap();
    let real = root.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = root.path().join("link");
    symlink(&real, &link).unwrap();

    let requested = link.join("new_dir").join("file.txt");
    let target = resolve_write_target(&link, requested.to_str().unwrap()).unwrap();

    assert_eq!(
        target,
        real.canonicalize()
            .unwrap()
            .join("new_dir")
            .join("file.txt")
    );
}

#[test]
fn rejects_absolute_path_outside_symlinked_workspace() {
    let root = tempdir().unwrap();
    let real = root.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = root.path().join("link");
    symlink(&real, &link).unwrap();

    let outside = root.path().join("outside.txt");
    let err = resolve_write_target(&link, outside.to_str().unwrap()).unwrap_err();
    assert!(format!("{err}").contains("not under an allowed root"));
}

#[test]
fn rejects_symlink_inside_workspace_that_escapes_it() {
    let root = tempdir().unwrap();
    let workspace = root.path().join("workspace");
    let outside = root.path().join("outside");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::create_dir(&outside).unwrap();
    symlink(&outside, workspace.join("escape")).unwrap();

    let err = resolve_write_target(&workspace, "escape/file.txt").unwrap_err();
    assert!(format!("{err}").contains("not under an allowed root"));
}

#[test]
fn rejects_dangling_symlink_target() {
    let root = tempdir().unwrap();
    let workspace = root.path().join("workspace");
    std::fs::create_dir(&workspace).unwrap();
    symlink(root.path().join("missing.txt"), workspace.join("dangling")).unwrap();

    let err = resolve_write_target(&workspace, "dangling").unwrap_err();
    assert!(format!("{err}").contains("dangling symlink"));
}
