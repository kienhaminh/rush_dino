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
    let pool = SqlitePool::connect(":memory:").await.unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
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

#[tokio::test]
async fn a_folder_a_mission_could_write_stays_untrusted_until_the_operator_reviews_it() {
    let pool = SqlitePool::connect(":memory:").await.unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    let worktree = project.join(".rushdino/worktrees/s-1");
    std::fs::create_dir_all(&worktree).unwrap();
    let project = project.canonicalize().unwrap();
    let sibling = root.path().join("sibling");
    std::fs::create_dir_all(&sibling).unwrap();
    let sibling = sibling.canonicalize().unwrap();

    pin(&pool, "inside", &worktree).await.unwrap();
    retire(&pool, "inside").await.unwrap();
    assert_eq!(
        untrusted(&pool, &project).await.unwrap(),
        None,
        "a working copy inside the project cannot write the project's .git"
    );
    pin(&pool, "in-place", &project).await.unwrap();
    assert_eq!(
        untrusted(&pool, &project).await.unwrap(),
        Some(Untrusted::PinnedInPlace)
    );
    assert!(mark_reviewed(&pool, &project).await.is_err());
    retire(&pool, "in-place").await.unwrap();
    assert_eq!(
        untrusted(&pool, &project).await.unwrap(),
        Some(Untrusted::NeedsReview),
        "retiring does not undo what the mission's turns left in .git"
    );
    mark_reviewed(&pool, &project).await.unwrap();
    assert_eq!(untrusted(&pool, &project).await.unwrap(), None);

    pin(&pool, "above", root.path()).await.unwrap();
    assert_eq!(
        untrusted(&pool, &project).await.unwrap(),
        Some(Untrusted::PinnedInPlace)
    );
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    retire(&pool, "above").await.unwrap();
    assert_eq!(
        untrusted(&pool, &project).await.unwrap(),
        Some(Untrusted::NeedsReview),
        "a review covers only missions retired before it"
    );
    mark_reviewed(&pool, &project).await.unwrap();
    assert_eq!(untrusted(&pool, &project).await.unwrap(), None);
    assert_eq!(
        untrusted(&pool, &sibling).await.unwrap(),
        Some(Untrusted::NeedsReview),
        "reviewing one project does not clear its siblings"
    );
}

#[tokio::test]
async fn a_retired_mission_refuses_its_next_command() {
    let pool = SqlitePool::connect(":memory:").await.unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    pin(&pool, "running-1", dir.path()).await.unwrap();
    assert!(ensure_live(Some("running-1")).is_ok());
    assert!(ensure_live(None).is_ok());
    retire(&pool, "running-1").await.unwrap();
    assert!(ensure_live(Some("running-1")).is_err());
    assert!(ensure_live(Some("running-2")).is_ok());
    assert!(
        pin(&pool, "running-1", dir.path()).await.is_err(),
        "pinning a retired mission again would revive a removed session"
    );
    assert!(is_retired_in(&pool, "running-1").await.unwrap());
}
