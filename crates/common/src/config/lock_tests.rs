use std::{
    process::Command,
    time::{Duration, Instant},
};

use super::lock_config;

#[test]
fn competing_config_writers_wait_until_lock_is_released() {
    const CHILD_HOME: &str = "RUSHDINO_LOCK_TEST_HOME";
    if let Some(home) = std::env::var_os(CHILD_HOME) {
        let home = std::path::PathBuf::from(home);
        std::fs::write(home.join("started"), "").unwrap();
        let _lock = lock_config(&home.join("config.toml")).unwrap();
        std::fs::write(home.join("acquired"), "").unwrap();
        return;
    }

    let home = tempfile::tempdir().unwrap();
    let first = lock_config(&home.path().join("config.toml")).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "config::lock::tests::competing_config_writers_wait_until_lock_is_released",
        ])
        .env(CHILD_HOME, home.path())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !home.path().join("started").exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(home.path().join("started").exists(), "child did not start");
    std::thread::sleep(Duration::from_millis(100));
    assert!(!home.path().join("acquired").exists());
    assert!(child.try_wait().unwrap().is_none());
    drop(first);
    let deadline = Instant::now() + Duration::from_secs(5);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("child did not acquire the released lock");
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(status.success());
    assert!(home.path().join("acquired").exists());
}
