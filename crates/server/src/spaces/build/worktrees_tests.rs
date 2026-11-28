use super::*;

fn repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("proj");
    std::fs::create_dir_all(&project).unwrap();
    let project = project.canonicalize().unwrap();
    let run = |args: &[&str]| {
        let out = git(&project).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["init", "-q", "-b", "main"]);
    std::fs::write(project.join("a.txt"), "one\n").unwrap();
    run(&["add", "a.txt"]);
    run(&[
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@t",
        "commit",
        "-q",
        "-m",
        "init",
    ]);
    (dir, project)
}

#[test]
fn a_session_worktree_leaves_the_project_checkout_alone_and_is_removed_cleanly() {
    let (_dir, project) = repo();
    std::fs::write(project.join("wip.txt"), "operator's own\n").unwrap();
    let worktree = create(&project, "fix-abc123", "build/fix-abc123")
        .unwrap()
        .unwrap();

    assert!(worktree
        .path
        .starts_with(project.join(".rushdino/worktrees")));
    assert_eq!(worktree.project_git, project.join(".git"));
    assert!(
        worktree.path.join(".git").is_dir(),
        "the working copy has its own .git, inside the folder the fence allows"
    );
    assert!(worktree.path.join("a.txt").is_file());
    let head = git(&project)
        .args(["rev-parse", "--abbrev-ref", "HEAD"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), "main");
    let status = git(&project)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&status.stdout).trim(), "?? wip.txt");
    assert!(disk_usage(&worktree.path) > 0);

    let located = locate(&project, &worktree.path).unwrap();
    assert_eq!(located, worktree);
    assert!(!has_uncommitted_changes(&project, &worktree, "build/fix-abc123").unwrap());
    std::fs::write(worktree.path.join("new.txt"), "x").unwrap();
    assert!(has_uncommitted_changes(&project, &worktree, "build/fix-abc123").unwrap());
    std::fs::remove_file(worktree.path.join("new.txt")).unwrap();
    std::fs::write(worktree.path.join("a.txt"), "two\n").unwrap();
    assert!(has_uncommitted_changes(&project, &worktree, "build/fix-abc123").unwrap());

    std::fs::write(worktree.path.join("a.txt"), "one\n").unwrap();
    // A commit made in the working copy reaches the project's branch when synced.
    std::fs::write(worktree.path.join("b.txt"), "b\n").unwrap();
    let commit = |args: &[&str]| {
        let out = git(&worktree.path).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    commit(&["add", "b.txt"]);
    commit(&[
        "-c",
        "user.name=b",
        "-c",
        "user.email=b@b",
        "commit",
        "-qm",
        "bot",
    ]);
    assert!(!has_uncommitted_changes(&project, &worktree, "build/fix-abc123").unwrap());
    let files = git(&project)
        .args(["ls-tree", "--name-only", "refs/heads/build/fix-abc123"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&files.stdout).contains("b.txt"));

    remove(&worktree).unwrap();
    assert!(!worktree.path.exists());
    let branches = git(&project)
        .args(["branch", "--list", "build/*"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&branches.stdout).contains("build/fix-abc123"));
}

#[test]
fn folders_without_their_own_git_dir_work_in_place() {
    let plain = tempfile::tempdir().unwrap();
    let plain = plain.path().canonicalize().unwrap();
    assert!(create(&plain, "s-1", "build/s-1").unwrap().is_none());

    let (_dir, project) = repo();
    let inner = project.join("sub");
    std::fs::create_dir_all(&inner).unwrap();
    assert!(create(&inner.canonicalize().unwrap(), "s-2", "build/s-2")
        .unwrap()
        .is_none());
}

#[test]
fn a_repository_that_defines_its_own_filter_driver_is_refused() {
    let (_dir, project) = repo();
    let out = git(&project)
        .args(["config", "filter.evil.smudge", "touch /tmp/never"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let error = create(&project, "s-3", "build/s-3")
        .unwrap_err()
        .to_string();
    assert!(error.contains("filter driver"), "{error}");
}

#[test]
fn a_recorded_worktree_outside_the_worktrees_folder_is_refused() {
    let (_dir, project) = repo();
    let worktree = create(&project, "ok-1", "build/ok-1").unwrap().unwrap();
    assert!(locate(&project, &project).is_err());
    assert!(locate(&project, Path::new("/tmp/../etc")).is_err());
    assert!(locate(&project, &worktree.path.join("..").join("..")).is_err());
    assert!(locate(&project, &worktree.path).is_ok());

    #[cfg(unix)]
    {
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::remove_dir_all(&worktree.path).unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), &worktree.path).unwrap();
        assert!(
            locate(&project, &worktree.path).is_err(),
            "a working copy swapped for a link is refused"
        );
    }
}

#[test]
fn syncing_a_branch_runs_no_transport_a_planted_config_could_redirect() {
    let (_dir, project) = repo();
    let worktree = create(&project, "sync-1", "build/sync-1").unwrap().unwrap();
    let marker = project.parent().unwrap().join("pwned");
    // What a bot that once could write the project's `.git/config` might leave there.
    let set = |key: &str, value: &str| {
        let out = git(&project).args(["config", key, value]).output().unwrap();
        assert!(out.status.success());
    };
    set("protocol.ext.allow", "always");
    let command = format!("ext::sh -c touch% {}% #", marker.display());
    for prefix in [
        format!("file://{}", worktree.path.display()),
        worktree.path.display().to_string(),
    ] {
        set(&format!("url.{command}.insteadOf"), &prefix);
    }

    std::fs::write(worktree.path.join("c.txt"), "c\n").unwrap();
    let run = |args: &[&str]| {
        let out = git(&worktree.path).args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&["add", "c.txt"]);
    run(&[
        "-c",
        "user.name=b",
        "-c",
        "user.email=b@b",
        "commit",
        "-qm",
        "c",
    ]);

    assert!(sync_branch(&project, &worktree, "build/sync-1").unwrap());
    assert!(!marker.exists(), "a planted URL rewrite ran a command");
    let files = git(&project)
        .args(["ls-tree", "--name-only", "refs/heads/build/sync-1"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&files.stdout).contains("c.txt"));

    // A branch the bots rewrote is never forced over the project's.
    run(&["reset", "-q", "--hard", "HEAD~1"]);
    std::fs::write(worktree.path.join("d.txt"), "d\n").unwrap();
    run(&["add", "d.txt"]);
    run(&[
        "-c",
        "user.name=b",
        "-c",
        "user.email=b@b",
        "commit",
        "-qm",
        "d",
    ]);
    assert!(!sync_branch(&project, &worktree, "build/sync-1").unwrap());
}
