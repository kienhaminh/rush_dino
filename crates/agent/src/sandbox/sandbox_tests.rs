use super::*;

fn tree() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    (dir, base)
}

/// `fence` without the temp folders, which hold the test's own files.
fn beside_temp(mut fence: Fence) -> Fence {
    let temps = crate::shell_runner::temp_roots();
    fence
        .writable
        .retain(|root| !temps.iter().any(|temp| temp.starts_with(root)));
    fence
}

#[test]
fn a_repository_workspace_gets_its_worktrees_folder_and_a_worktree_its_main_git_folder() {
    let (_dir, base) = tree();
    let user = base.join("home");
    let repo = user.join("code/app");
    std::fs::create_dir_all(repo.join(".git/worktrees/task")).unwrap();
    std::fs::write(repo.join(".git/worktrees/task/commondir"), "../..\n").unwrap();
    let worktree = user.join("code/app.worktrees/task");
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(
        worktree.join(".git"),
        format!("gitdir: {}\n", repo.join(".git/worktrees/task").display()),
    )
    .unwrap();

    let fence = beside_temp(fence_for(
        &repo.join("src-not-yet"),
        &[],
        Some(&user),
        false,
    ));
    assert!(fence.allows_write(&repo.join(".git/index.lock")));
    assert!(fence.allows_write(&user.join("code/app.worktrees/next")));
    assert!(!fence.allows_write(&user.join("code/other")));

    let with_temp = fence_for(&worktree, &[], Some(&user), true);
    assert!(with_temp.allows_write(&std::env::temp_dir().canonicalize().unwrap()));
    let fence = beside_temp(with_temp);
    assert!(fence.allows_write(&repo.join(".git/objects/ab")));
    assert!(fence.allows_write(&repo.join(".git/worktrees/task/index")));
    assert!(!fence.allows_write(&repo.join("src/main.rs")));
    assert!(fence.allows_write(&user.join(".cargo/registry")));
    assert!(!fence.allows_write(&user.join(".zshrc")));
    assert!(!fence.allows_write(&user.join(".codex/sessions")));
    assert!(!fence.allows_write(&user.join(".claude.json")));
    assert!(fence.proxied_network);
}

#[test]
fn a_home_that_is_a_repository_is_not_opened() {
    let (_dir, base) = tree();
    let user = base.join("home");
    std::fs::create_dir_all(user.join(".git")).unwrap();
    std::fs::create_dir_all(user.join(".rushdino/work")).unwrap();
    let fence = beside_temp(fence_for(
        &user.join(".rushdino/work"),
        &[],
        Some(&user),
        false,
    ));
    assert!(!fence.allows_write(&user.join(".git/hooks/pre-commit")));
    assert!(!fence.allows_write(&base.join("home.worktrees")));
}

#[test]
fn refused_writes_name_the_paths_outside_the_fence() {
    let fence = Fence {
        writable: vec![PathBuf::from("/work")],
        proxied_network: true,
    };
    let output = "\
/bin/sh: 1: cannot create /home/me/.profile: Permission denied
touch: cannot touch '/work/ok.txt': No space left on device
mkdir: /Users/me/Library/LaunchAgents/x: Operation not permitted
error: failed to create directory `/opt/cache/registry`

Caused by:
  Permission denied (os error 13)
PermissionError: [Errno 1] Operation not permitted: '/etc/hosts'
Error: EACCES: permission denied, open '/srv/app/out.log'
fetching https://example.com/a/b: Permission denied";
    let found = blocked_paths(output, Path::new("/work"), &fence);
    let names: Vec<String> = found.iter().map(|p| p.display().to_string()).collect();
    for expected in [
        "/home/me/.profile",
        "/Users/me/Library/LaunchAgents/x",
        "/opt/cache/registry",
        "/etc/hosts",
        "/srv/app/out.log",
    ] {
        assert!(
            names
                .iter()
                .any(|name| name.ends_with(expected.trim_start_matches('/')) || name == expected),
            "{expected} missing from {names:?}"
        );
    }
    assert!(
        !names.iter().any(|name| name.contains("example.com")),
        "{names:?}"
    );
    assert!(
        !names.iter().any(|name| name.starts_with("/work")),
        "{names:?}"
    );
    assert!(blocked_paths(output, Path::new("/work"), &Fence::open()).is_empty());

    // Git names the folder it could not make for a branch, but not why.
    let git = "fatal: cannot lock ref 'refs/heads/feature/x': \
               unable to create directory for .git/refs/heads/feature/x";
    let found = blocked_paths(git, Path::new("/srv/app"), &fence);
    assert_eq!(found, [PathBuf::from("/srv/app/.git/refs/heads/feature/x")]);
    assert!(blocked_paths(git, Path::new("/work"), &fence).is_empty());
}

#[test]
fn the_disk_the_home_the_runtime_home_and_credential_stores_are_never_granted() {
    let (_dir, base) = tree();
    let user = base.join("home");
    let runtime = user.join(".rushdino");
    std::fs::create_dir_all(runtime.join("work")).unwrap();
    std::fs::create_dir_all(user.join(".aws")).unwrap();
    for refused in [
        PathBuf::from("/"),
        user.clone(),
        base.clone(),
        runtime.clone(),
        runtime.join("skills"),
        user.join(".aws/config"),
        user.join(".claude/settings.json"),
        user.join(".claude"),
    ] {
        assert!(
            refuse_path(&refused, &runtime, Some(&user)).is_some(),
            "{} must be refused",
            refused.display()
        );
    }
    for granted in [
        user.join("code/app"),
        runtime.join("work/project"),
        user.join("Library/LaunchAgents"),
    ] {
        assert_eq!(refuse_path(&granted, &runtime, Some(&user)), None);
    }
}

#[test]
fn hosts_are_normalized_and_private_ones_refused() {
    assert_eq!(
        normalize_host("https://User@API.Example.com:8443/v1?q=1").unwrap(),
        "api.example.com"
    );
    assert_eq!(normalize_host("example.com.").unwrap(), "example.com");
    assert_eq!(normalize_host("*.example.com").unwrap(), "*.example.com");
    assert!(normalize_host("*.com").is_err());
    assert!(normalize_host("169.254.169.254").is_err());
    assert!(normalize_host("[::1]:80").is_err());
    assert!(normalize_host("10.0.0.8").is_err());
    assert!(normalize_host(" ").is_err());
    assert_eq!(normalize_host("1.1.1.1").unwrap(), "1.1.1.1");
}
