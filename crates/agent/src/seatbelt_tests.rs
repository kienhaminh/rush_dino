#[cfg(unix)]
use super::run_unconfined;
#[cfg(unix)]
use std::time::Duration;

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
    let run =
        tokio::spawn(
            async move { run_unconfined(script, &task_cwd, Duration::from_secs(10)).await },
        );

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
