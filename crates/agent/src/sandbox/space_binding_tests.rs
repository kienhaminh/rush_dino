use super::*;

// Ways a pinned folder can fail: a write outside it (absolute path, or a symlink inside it that
// leads out) is allowed; a folder deleted after pinning, or a removed session, lets a turn run
// unfenced; an unpinned mission gets a folder.

#[test]
fn writes_stay_in_the_folder_or_temp_and_symlinks_cannot_lead_out() {
    // Outside the temp roots, which a pinned folder's turns may always write.
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp");
    std::fs::create_dir_all(&base).unwrap();
    let root = tempfile::tempdir_in(base).unwrap();
    let folder = root.path().join("project");
    let sibling = root.path().join("sibling");
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::create_dir_all(&sibling).unwrap();
    let folder = folder.canonicalize().unwrap();

    check_write(&folder, &folder.join("src/new/file.rs")).unwrap();
    assert!(check_write(&folder, &sibling.join("file.rs")).is_err());
    assert!(check_write(&folder, &home_like_path()).is_err());

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&sibling, folder.join("escape")).unwrap();
        assert!(
            check_write(&folder, &folder.join("escape/file.rs")).is_err(),
            "a symlink inside the folder must not lead out"
        );
    }
    let temp = std::env::temp_dir().join("rushdino-mission-folder-probe.txt");
    check_write(&folder, &temp).unwrap();
}

fn home_like_path() -> PathBuf {
    PathBuf::from("/etc/rushdino-mission-folder-probe")
}

#[tokio::test]
async fn a_pinned_mission_resolves_its_folder_until_unpinned_or_gone() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("project");
    std::fs::create_dir_all(&folder).unwrap();

    assert_eq!(folder_for(&pool, Some("other")).await.unwrap(), None);
    assert_eq!(folder_for(&pool, None).await.unwrap(), None);

    pin(&pool, "m1", &folder).await.unwrap();
    assert_eq!(
        folder_for(&pool, Some("m1")).await.unwrap(),
        Some(folder.canonicalize().unwrap())
    );

    #[cfg(unix)]
    {
        let elsewhere = root.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::fs::rename(&folder, root.path().join("moved")).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &folder).unwrap();
        assert!(
            folder_for(&pool, Some("m1")).await.is_err(),
            "a folder swapped for a link fails instead of fencing where the link leads"
        );
        std::fs::remove_file(&folder).unwrap();
        std::fs::rename(root.path().join("moved"), &folder).unwrap();
    }

    std::fs::remove_dir_all(&folder).unwrap();
    assert!(
        folder_for(&pool, Some("m1")).await.is_err(),
        "a missing folder fails instead of running unfenced"
    );

    retire(&pool, "m1").await.unwrap();
    assert!(
        folder_for(&pool, Some("m1")).await.is_err(),
        "a retired mission fails instead of running unfenced"
    );
}

#[test]
fn pinned_turns_get_more_tool_rounds_but_never_fewer() {
    assert_eq!(iteration_limit(false, 25), 25);
    assert_eq!(iteration_limit(true, 25), PINNED_MAX_ITERATIONS);
    assert_eq!(iteration_limit(true, 400), 400);
}

#[test]
fn pinned_writes_never_reach_git_internals() {
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp");
    std::fs::create_dir_all(&base).unwrap();
    let root = tempfile::tempdir_in(base).unwrap();
    let folder = root.path().join("space");
    std::fs::create_dir_all(folder.join(".git/hooks")).unwrap();
    let folder = folder.canonicalize().unwrap();

    assert!(check_write(&folder, &folder.join(".git/hooks/pre-commit")).is_err());
    assert!(check_write(&folder, &folder.join(".GIT/config")).is_err());
    assert!(check_write(&folder, &folder.join("sub/.git/config")).is_err());
    check_write(&folder, &folder.join("notes/.gitignore")).unwrap();
}

#[tokio::test]
async fn space_binding_resolve_handles_none_desktop_legacy_and_retired() {
    let pool = rushdino_common::test_db::memory_pool().await.unwrap();
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("legacy");
    std::fs::create_dir_all(&folder).unwrap();
    let canonical = folder.canonicalize().unwrap();

    // Unbound mission resolves to None.
    assert_eq!(
        SpaceBinding::resolve(&pool, None, None).await.unwrap(),
        SpaceBinding::None
    );
    assert_eq!(
        SpaceBinding::resolve(&pool, Some("m-plain"), None)
            .await
            .unwrap(),
        SpaceBinding::None
    );

    // Desktop space without space_files row still resolves to DesktopSpace.
    assert_eq!(
        SpaceBinding::resolve(&pool, Some("space-file-1"), None)
            .await
            .unwrap(),
        SpaceBinding::desktop("space-file-1")
    );

    // Desktop space with space_files row captures space_id and file_chat_id.
    sqlx::query("INSERT INTO spaces (id, name, path) VALUES ('sp-1', 'Design', '/tmp/design')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO space_files (id, space_id, path, conversation_id, mission_id) \
         VALUES ('sf-1', 'sp-1', 'doc.md', 'conv-sf-1', 'space-file-1')",
    )
    .execute(&pool)
    .await
    .unwrap();
    let resolved = SpaceBinding::resolve(&pool, Some("space-file-1"), Some("conv-sf-1"))
        .await
        .unwrap();
    assert_eq!(
        resolved,
        SpaceBinding::DesktopSpace {
            space_id: Some("sp-1".into()),
            mission_id: "space-file-1".into(),
            file_chat_id: Some("sf-1".into()),
        }
    );
    assert!(resolved.is_space());
    assert!(resolved.is_desktop_space());
    assert!(!resolved.is_pinned_folder());
    assert_eq!(resolved.space_id(), Some("sp-1"));
    assert_eq!(resolved.mission_id(), Some("space-file-1"));
    assert_eq!(resolved.pinned_root(), None);

    // Legacy pin on a space-file-* mission fails closed.
    pin(&pool, "space-file-1", &folder).await.unwrap();
    assert!(
        SpaceBinding::resolve(&pool, Some("space-file-1"), Some("conv-sf-1"))
            .await
            .is_err()
    );

    // Normal legacy pinned folder resolves cleanly until retired.
    pin(&pool, "m-legacy", &folder).await.unwrap();
    let legacy = SpaceBinding::resolve(&pool, Some("m-legacy"), None)
        .await
        .unwrap();
    assert_eq!(legacy, SpaceBinding::legacy_pinned("m-legacy", &canonical));
    assert!(legacy.is_space());
    assert!(!legacy.is_desktop_space());
    assert!(legacy.is_pinned_folder());
    assert_eq!(legacy.pinned_root(), Some(canonical.as_path()));
    retire(&pool, "m-legacy").await.unwrap();
    assert!(SpaceBinding::resolve(&pool, Some("m-legacy"), None)
        .await
        .is_err());
}
