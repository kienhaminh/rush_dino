#[cfg(unix)]
use super::run_unconfined;
#[cfg(unix)]
use std::time::Duration;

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
    let fence = super::Fence::for_workspace(workspace.path(), workspace.path(), &[]);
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
    let fence = super::Fence::for_workspace(home.path(), home.path(), &[]);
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
    let fence = super::Fence::for_workspace(&home, &home, &[]);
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
    let fence = super::Fence::for_workspace(&home, &home, &[]);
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
