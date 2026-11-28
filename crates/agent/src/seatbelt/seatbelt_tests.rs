#[cfg(unix)]
use super::run_unconfined;
#[cfg(unix)]
use std::time::Duration;

#[cfg(unix)]
#[tokio::test]
async fn shells_with_implicit_temp_access_serialize_but_workspace_only_shells_do_not() {
    if super::shell_fence().is_none() {
        return;
    }
    // This workspace must be outside temp; otherwise it cannot catch the original omission.
    let root = tempfile::tempdir_in(std::env::var_os("HOME").expect("user home")).unwrap();
    let workspace = root.path().canonicalize().unwrap();
    assert!(!super::temp_roots()
        .iter()
        .any(|temp| workspace.starts_with(temp)));
    let home = tempfile::tempdir().unwrap();
    let shared = tempfile::tempdir().unwrap();
    let fence = super::Fence::for_workspace(&workspace, home.path());
    let other_workspace = workspace.join("other");
    std::fs::create_dir(&other_workspace).unwrap();
    let other_fence = super::Fence::for_workspace(&other_workspace, home.path());
    let script = format!(
        "if ! mkdir '{0}/busy' 2>/dev/null; then echo overlap; exit 19; fi; sleep 0.3; rmdir '{0}/busy'",
        shared.path().display()
    );
    let (a, b) = tokio::join!(
        super::run_shell(
            &script,
            &other_workspace,
            home.path(),
            Some(&other_fence),
            &[],
            Duration::from_secs(5)
        ),
        super::run_shell(
            &script,
            &workspace,
            home.path(),
            Some(&fence),
            &[],
            Duration::from_secs(5)
        )
    );
    for output in [a.unwrap(), b.unwrap()] {
        assert_eq!(
            output.status, "exit status: 0",
            "{} {}",
            output.stdout, output.stderr
        );
    }

    // The first shell waits for the second: serializing these workspace-only fences deadlocks.
    let first = workspace.join("first");
    let second = workspace.join("second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    let mut first_fence = fence.clone();
    first_fence.writable = vec![first.clone()];
    let mut second_fence = fence;
    second_fence.writable = vec![second.clone()];
    let wait = format!(
        "touch ready; while [ ! -f '{}' ]; do sleep 0.02; done",
        second.join("ready").display()
    );
    let signal = format!(
        "while [ ! -f '{}' ]; do sleep 0.02; done; touch ready",
        first.join("ready").display()
    );
    let (a, b) = tokio::join!(
        super::run_shell(
            &wait,
            &first,
            home.path(),
            Some(&first_fence),
            &[],
            Duration::from_secs(3)
        ),
        super::run_shell(
            &signal,
            &second,
            home.path(),
            Some(&second_fence),
            &[],
            Duration::from_secs(3)
        )
    );
    assert_eq!(a.unwrap().status, "exit status: 0");
    assert_eq!(b.unwrap().status, "exit status: 0");
}

#[cfg(unix)]
#[tokio::test]
async fn temp_write_scope_is_released_after_failure_timeout_and_cancellation() {
    let home = tempfile::tempdir().unwrap();
    let workspace = tempfile::tempdir().unwrap();
    for (command, expected) in [("exit 7", "exit status: 7"), ("sleep 30", "timed out")] {
        let output = super::run_shell(
            command,
            workspace.path(),
            home.path(),
            None,
            &[],
            Duration::from_millis(100),
        )
        .await
        .unwrap();
        assert_eq!(output.status, expected);
        let next = tokio::time::timeout(
            Duration::from_secs(3),
            super::run_shell(
                "printf recovered",
                workspace.path(),
                home.path(),
                None,
                &[],
                Duration::from_secs(1),
            ),
        )
        .await
        .expect("next shell must acquire the released lock")
        .unwrap();
        assert_eq!(next.stdout, "recovered");
    }
    let task_home = home.path().to_path_buf();
    let task_workspace = workspace.path().to_path_buf();
    let running = tokio::spawn(async move {
        super::run_shell(
            "touch started; sleep 30",
            &task_workspace,
            &task_home,
            None,
            &[],
            Duration::from_secs(60),
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(3), async {
        while !workspace.path().join("started").exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("first shell started");
    let blocked = tokio::time::timeout(
        Duration::from_millis(100),
        super::run_shell(
            "touch must-not-run",
            workspace.path(),
            home.path(),
            None,
            &[],
            Duration::from_secs(1),
        ),
    )
    .await;
    assert!(blocked.is_err());
    assert!(!workspace.path().join("must-not-run").exists());
    let deadline = tokio::time::timeout(
        Duration::from_secs(2),
        super::run_shell(
            "touch must-not-run",
            workspace.path(),
            home.path(),
            None,
            &[],
            Duration::from_millis(100),
        ),
    )
    .await
    .expect("the shell deadline includes waiting for the temp scope")
    .unwrap();
    assert_eq!(deadline.status, "timed out");
    assert!(!workspace.path().join("must-not-run").exists());
    running.abort();
    assert!(matches!(running.await, Err(error) if error.is_cancelled()));
    let next = tokio::time::timeout(
        Duration::from_secs(3),
        super::run_shell(
            "printf after-cancel",
            workspace.path(),
            home.path(),
            None,
            &[],
            Duration::from_secs(1),
        ),
    )
    .await
    .expect("cancelling holder and waiter must release the scope")
    .unwrap();
    assert_eq!(next.stdout, "after-cancel");
}

#[cfg(unix)]
#[tokio::test]
async fn a_shell_finds_the_cli_beside_the_test_binary() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let output = run_unconfined(
        "command -v rushdino",
        temp.path(),
        &[],
        Duration::from_secs(5),
    )
    .await
    .expect("shell");
    assert_eq!(output.status, "exit status: 0", "{}", output.stderr);
    assert!(
        output.stdout.contains("rushdino"),
        "shell PATH did not include the CLI: {}",
        output.stdout
    );
}

#[cfg(unix)]
#[tokio::test]
async fn cancelling_shell_run_kills_its_process_group() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let cwd = temp.path().to_path_buf();
    let child_started = cwd.join("child-started");
    let delayed_marker = cwd.join("descendant-ran");
    let script =
        "(printf started > child-started; sleep 0.8; printf leaked > descendant-ran) & wait";
    let task_cwd = cwd.clone();
    let run = tokio::spawn(async move {
        run_unconfined(script, &task_cwd, &[], Duration::from_secs(10)).await
    });

    tokio::time::timeout(Duration::from_secs(2), async {
        while !child_started.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("descendant started before cancellation");
    run.abort();
    match run.await {
        Err(error) => assert!(error.is_cancelled()),
        Ok(_) => panic!("aborted shell task unexpectedly completed"),
    }

    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(
        !delayed_marker.exists(),
        "a descendant must not outlive a cancelled shell run"
    );
}

#[test]
fn package_manager_caches_stay_writable_under_the_fence() {
    let Some(home) = std::env::var_os("HOME").map(std::path::PathBuf::from) else {
        return;
    };
    let workspace = tempfile::tempdir().unwrap();
    let fence = super::Fence::for_workspace(workspace.path(), workspace.path());
    for cache in [".bun/install/cache", ".npm", "Library/pnpm", ".yarn/berry"] {
        assert!(
            fence.writable.contains(&home.join(cache)),
            "{cache} is writable"
        );
    }
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn shell_cannot_change_runtime_config_or_its_temporary_file() {
    if !super::available() {
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("config.toml");
    std::fs::write(&config, "auto_review = false\n").unwrap();
    std::os::unix::fs::symlink(&config, home.path().join("alias")).unwrap();
    let fence = super::Fence::for_workspace(home.path(), home.path());
    for script in [
        "echo x > config.toml",
        "echo x > alias",
        "echo x > config.tmp",
        "rm config.toml",
    ] {
        let output = super::run_fenced(script, home.path(), &fence, &[], Duration::from_secs(5))
            .await
            .unwrap();
        assert_ne!(output.status, "exit status: 0", "{script}");
    }
    assert_eq!(
        std::fs::read_to_string(config).unwrap(),
        "auto_review = false\n"
    );
    assert!(!home.path().join("config.tmp").exists());
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn shell_cannot_move_an_ancestor_of_runtime_home() {
    if !super::available() {
        return;
    }
    let root = tempfile::tempdir().unwrap();
    let parent = root.path().join("parent");
    let home = parent.join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join("config.toml"), "safe").unwrap();
    let fence = super::Fence::for_workspace(&home, &home);
    let normal = super::run_fenced(
        "printf ok > normal",
        &home,
        &fence,
        &[],
        Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert_eq!(normal.status, "exit status: 0", "{}", normal.stderr);
    let script = format!(
        "mv '{}' '{}'",
        parent.display(),
        root.path().join("moved").display()
    );
    let output = super::run_fenced(&script, &home, &fence, &[], Duration::from_secs(5))
        .await
        .unwrap();
    assert_ne!(output.status, "exit status: 0");
    assert_eq!(
        std::fs::read_to_string(home.join("config.toml")).unwrap(),
        "safe"
    );
}

#[cfg(unix)]
#[tokio::test]
async fn shell_launch_refuses_hard_linked_runtime_config() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    std::fs::create_dir(&home).unwrap();
    let config = home.join("config.toml");
    std::fs::write(&config, "safe").unwrap();
    std::fs::hard_link(&config, root.path().join("alias")).unwrap();
    let fence = super::Fence::for_workspace(&home, &home);
    let result = super::run_fenced("true", &home, &fence, &[], Duration::from_secs(5)).await;
    assert!(
        result.is_err(),
        "a hard-linked config must refuse shell launch"
    );
    assert!(
        super::fenced_command(std::path::Path::new("/bin/sh"), &fence)
            .arg("-c")
            .arg("true")
            .output()
            .await
            .is_err(),
        "background launch must also be refused"
    );
    assert_eq!(std::fs::read_to_string(config).unwrap(), "safe");
}

#[test]
fn agent_shells_find_user_toolchains_a_launchd_server_lacks() {
    let home = tempfile::tempdir().unwrap();
    for node in ["v20.1.0", "v24.2.0"] {
        std::fs::create_dir_all(
            home.path()
                .join(".nvm/versions/node")
                .join(node)
                .join("bin"),
        )
        .unwrap();
    }
    let dirs = super::tool_dirs(Some(home.path()));
    assert!(dirs.contains(&home.path().join(".bun/bin")));
    assert!(dirs.contains(&home.path().join(".cargo/bin")));
    assert_eq!(
        dirs.last(),
        Some(&home.path().join(".nvm/versions/node/v24.2.0/bin"))
    );
    assert!(super::tool_dirs(None).iter().all(|dir| dir.is_absolute()));
}
