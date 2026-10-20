use std::{os::unix::fs::symlink, sync::Arc};

use super::*;

fn base() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

#[test]
fn open_below_creates_the_missing_folders_only_when_asked() {
    let (_dir, base) = base();
    let parts = ["projects", "album", "library"];
    assert!(WorkspaceRoot::open_below(&base, &parts, false)
        .unwrap()
        .is_none());
    assert!(!base.join("projects").exists());
    let root = WorkspaceRoot::open_below(&base, &parts, true)
        .unwrap()
        .unwrap();
    assert!(base.join("projects/album/library").is_dir());
    let relative = root.relative("notes.md").unwrap();
    root.replace(&relative, Condition::CreateOnly, b"hi", |_| Ok(()))
        .unwrap();
    assert_eq!(
        std::fs::read(base.join("projects/album/library/notes.md")).unwrap(),
        b"hi"
    );
}

#[test]
fn open_below_refuses_a_link_anywhere_on_the_way() {
    let (_dir, base) = base();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(base.join("projects/album")).unwrap();
    symlink(outside.path(), base.join("projects/album/library")).unwrap();
    for create in [false, true] {
        let refused = WorkspaceRoot::open_below(&base, &["projects", "album", "library"], create);
        assert!(
            matches!(refused, Err(FsError::Denied(_))),
            "create={create}"
        );
    }
    std::fs::remove_file(base.join("projects/album/library")).unwrap();
    std::fs::write(base.join("projects/album/library"), b"").unwrap();
    assert!(matches!(
        WorkspaceRoot::open_below(&base, &["projects", "album", "library"], true),
        Err(FsError::NotFound(_))
    ));
}

#[test]
fn open_below_takes_only_plain_names() {
    let (_dir, base) = base();
    for part in ["", ".", "..", "a/b"] {
        assert!(
            matches!(
                WorkspaceRoot::open_below(&base, &[part], true),
                Err(FsError::Invalid(_))
            ),
            "{part:?}"
        );
    }
}

#[test]
fn concurrent_open_below_calls_share_the_new_folders() {
    let (_dir, base) = base();
    let base = Arc::new(base);
    let threads: Vec<_> = (0..16)
        .map(|_| {
            let base = base.clone();
            std::thread::spawn(move || {
                WorkspaceRoot::open_below(&base, &["projects", "album", "library"], true)
                    .map(|root| root.is_some())
            })
        })
        .collect();
    for thread in threads {
        assert!(thread.join().unwrap().unwrap());
    }
}

#[test]
fn open_below_needs_a_base_folder() {
    let (_dir, base) = base();
    std::fs::write(base.join("file"), b"").unwrap();
    for missing in [base.join("absent"), base.join("file")] {
        assert!(matches!(
            WorkspaceRoot::open_below(&missing, &["a"], true),
            Err(FsError::NotFound(_))
        ));
    }
}

#[test]
fn a_relative_path_lists_its_names() {
    let (_dir, base) = base();
    let root = WorkspaceRoot::open_below(&base, &[], false)
        .unwrap()
        .unwrap();
    assert_eq!(root.relative("a/./b.md").unwrap().parts(), ["a", "b.md"]);
}

#[test]
fn an_unreadable_base_folder_is_an_io_error() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, base) = base();
    let locked = base.join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read_dir(&locked).is_ok() {
        // Root reads any folder.
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        return;
    }
    let opened = WorkspaceRoot::open_below(&locked, &["a"], true);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(opened, Err(FsError::Io(_))), "{:?}", opened.err());
}
