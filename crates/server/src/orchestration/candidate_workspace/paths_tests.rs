use super::*;

#[test]
#[cfg(unix)]
fn declared_inputs_cannot_alias_excluded_cache_content() {
    use std::{fs, os::unix::fs::symlink};
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join("target")).unwrap();
    fs::write(temp.path().join("target/case"), b"cache input").unwrap();
    symlink("target/case", temp.path().join("input")).unwrap();
    assert_eq!(
        validate_resolved_link(temp.path(), &temp.path().join("input")),
        Err(WorkspaceError::InputMissing)
    );
    assert_eq!(
        validate_required_inputs(temp.path(), &[], &["workspace:input".into()]),
        Err(WorkspaceError::InputMissing)
    );
}

#[test]
#[cfg(unix)]
fn intermediate_symlinks_cannot_hide_parent_traversal() {
    use std::{fs, os::unix::fs::symlink};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("workspace");
    fs::create_dir_all(root.join("dir")).unwrap();
    fs::create_dir(root.join("inside")).unwrap();
    fs::write(temp.path().join("outside"), b"external").unwrap();
    symlink("../inside", root.join("dir/sublink")).unwrap();
    symlink("sublink/../../outside", root.join("dir/escape")).unwrap();
    assert!(
        validate_link_target(Path::new("dir/escape"), Path::new("sublink/../../outside")).is_ok()
    );
    assert_eq!(
        validate_resolved_link(&root, &root.join("dir/escape")),
        Err(WorkspaceError::SymlinkEscapesWorkspace)
    );
    assert!(validate_resolved_link(&root, &root.join("dir/sublink")).is_ok());
    symlink("missing", root.join("dangling")).unwrap();
    assert_eq!(
        validate_resolved_link(&root, &root.join("dangling")),
        Err(WorkspaceError::SymlinkEscapesWorkspace)
    );
}
