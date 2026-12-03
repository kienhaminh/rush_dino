use std::time::Duration;

use super::run_shell;

#[cfg(unix)]
#[tokio::test]
async fn a_shell_finds_the_cli_beside_the_test_binary() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let output = run_shell("command -v rushdino", temp.path(), Duration::from_secs(5))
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
        run_shell(script, &task_cwd, Duration::from_secs(10)).await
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

#[cfg(unix)]
#[tokio::test]
async fn noisy_command_output_is_bounded_and_preserves_head_and_tail() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let script = "printf 'HEAD_MARKER\\n'; yes '0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef' | head -n 30000; printf 'TAIL_MARKER\\n'";
    let output = run_shell(script, temp.path(), Duration::from_secs(10))
        .await
        .expect("shell");
    assert_eq!(output.status, "exit status: 0", "{}", output.stderr);
    assert!(output.stdout.contains("HEAD_MARKER"));
    assert!(output.stdout.contains("TAIL_MARKER"));
    assert!(output.stdout.contains("bytes omitted"));
    assert!(
        output.stdout.len() <= super::MAX_DRAIN_BYTES + 128,
        "stdout exceeded cap: {}",
        output.stdout.len()
    );
}
