use super::*;

#[test]
fn names_and_stale_writes_are_enforced() {
    let dir = tempfile::tempdir().unwrap();
    let root = WorkspaceRoot::open(dir.path(), &[]).unwrap();
    for name in [
        ".ENV",
        "credentials.toml",
        "notes:secret",
        "NUL.txt",
        "file. ",
        "../escape",
    ] {
        assert!(root.relative(name).is_err(), "{name}");
    }
    let path = root.relative("notes.txt").unwrap();
    let absolute = dir.path().join("notes.txt");
    assert_eq!(root.relative(absolute.to_str().unwrap()).unwrap(), path);
    assert!(root
        .relative(&absolute.to_string_lossy().to_ascii_uppercase())
        .is_ok());
    let outside = dir.path().with_extension("outside").join("notes.txt");
    assert!(root.relative(outside.to_str().unwrap()).is_err());
    root.replace(&path, Condition::CreateOnly, b"first", |_| Ok(()))
        .unwrap();
    assert!(matches!(
        root.replace(&path, Condition::Digest("stale"), b"second", |_| Ok(())),
        Err(FsError::Conflict { .. })
    ));
    assert_eq!(root.read(&path).unwrap().bytes, b"first");
    let old = digest(b"first");
    root.replace(&path, Condition::Digest(&old), b"second", |_| Ok(()))
        .unwrap();
    root.remove(&path, &digest(b"second"), || Ok(())).unwrap();
    assert!(root.inspect(&path).unwrap().is_none());
}

#[test]
fn protected_directory_identity_is_not_accessible() {
    let dir = tempfile::tempdir().unwrap();
    let private = dir.path().join("private");
    std::fs::create_dir(&private).unwrap();
    std::fs::write(private.join("file"), b"secret").unwrap();
    let root = WorkspaceRoot::open(dir.path(), &[private.clone()]).unwrap();
    assert!(root.read(&root.relative("private/file").unwrap()).is_err());
    assert!(root
        .walk(100)
        .unwrap()
        .0
        .iter()
        .all(|entry| entry.path != "private"));
    assert!(matches!(
        WorkspaceRoot::open(&private, &[private.clone()]),
        Err(FsError::Denied(_))
    ));
}

#[test]
fn parent_cannot_be_swapped_during_a_write() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("parent");
    std::fs::create_dir(&parent).unwrap();
    let root = WorkspaceRoot::open(dir.path(), &[]).unwrap();
    let path = root.relative("parent/file.txt").unwrap();
    root.replace(&path, Condition::CreateOnly, b"inside", |_| {
        assert!(std::fs::rename(&parent, dir.path().join("moved")).is_err());
        use std::os::windows::fs::OpenOptionsExt;
        assert!(std::fs::OpenOptions::new()
            .write(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(&parent)
            .is_err());
        Ok(())
    })
    .unwrap();
    assert_eq!(std::fs::read(parent.join("file.txt")).unwrap(), b"inside");
    assert_eq!(root.read(&path).unwrap().bytes, b"inside");
}

#[test]
fn junction_is_not_traversed() {
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.txt"), b"secret").unwrap();
    let junction = dir.path().join("junction");
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&junction)
        .arg(outside.path())
        .status()
        .unwrap();
    assert!(status.success());
    let root = WorkspaceRoot::open(dir.path(), &[]).unwrap();
    assert!(matches!(
        root.read(&root.relative("junction/secret.txt").unwrap()),
        Err(FsError::Denied(_))
    ));
}

#[test]
fn change_during_callback_is_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("notes.txt");
    std::fs::write(&file, b"original").unwrap();
    let root = WorkspaceRoot::open(dir.path(), &[]).unwrap();
    let path = root.relative("notes.txt").unwrap();
    let result = root.replace(
        &path,
        Condition::Digest(&digest(b"original")),
        b"new",
        |_| {
            std::fs::write(&file, b"changed externally").unwrap();
            Ok(())
        },
    );
    assert!(matches!(result, Err(FsError::Conflict { .. })));
    assert_eq!(std::fs::read(file).unwrap(), b"changed externally");
}

#[test]
fn restored_timestamp_does_not_hide_external_changes() {
    for remove in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        std::fs::write(&file, b"original").unwrap();
        let original_time = std::fs::metadata(&file).unwrap().modified().unwrap();
        let root = WorkspaceRoot::open(dir.path(), &[]).unwrap();
        let path = root.relative("notes.txt").unwrap();
        let change = || {
            std::fs::write(&file, b"changed!").unwrap();
            let handle = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
            handle
                .set_times(std::fs::FileTimes::new().set_modified(original_time))
                .unwrap();
            Ok(())
        };
        let expected = digest(b"original");
        let failed = if remove {
            root.remove(&path, &expected, change).is_err()
        } else {
            root.replace(&path, Condition::Digest(&expected), b"new", |_| change())
                .is_err()
        };
        assert!(failed);
        assert_eq!(std::fs::read(&file).unwrap(), b"changed!");
    }
}

#[test]
fn concurrent_creation_preserves_destination_and_cleans_temp() {
    let dir = tempfile::tempdir().unwrap();
    let root = WorkspaceRoot::open(dir.path(), &[]).unwrap();
    let path = root.relative("file.txt").unwrap();
    let result = root.replace(&path, Condition::CreateOnly, b"ours", |_| {
        std::fs::write(dir.path().join("file.txt"), b"theirs").unwrap();
        Ok(())
    });
    assert!(matches!(result, Err(FsError::Conflict { .. })));
    assert_eq!(root.read(&path).unwrap().bytes, b"theirs");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn callback_failure_cleans_pinned_temporary_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = WorkspaceRoot::open(dir.path(), &[]).unwrap();
    let path = root.relative("file.txt").unwrap();
    assert!(root
        .replace(&path, Condition::CreateOnly, b"ours", |_| {
            Err(FsError::Denied("cancelled".into()))
        })
        .is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}
