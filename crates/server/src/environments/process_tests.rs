use super::*;

/// Setup and seed see only the passed-through variables and their own, never the server's
/// (which may hold a database admin URL or provider keys).
#[tokio::test]
async fn setup_commands_get_a_cleared_environment() {
    let worktree = tempfile::tempdir().unwrap();
    let log = worktree.path().join("setup.log");
    assert!(
        std::env::var_os("CARGO_MANIFEST_DIR").is_some(),
        "cargo test sets a server-side variable to look for"
    );
    run_to_end(
        Launch {
            run: "env > seen.txt",
            worktree: worktree.path(),
            log: &log,
            env: vec![("RUSHDINO_ENV_ID".into(), "abc123".into())],
        },
        Duration::from_secs(30),
    )
    .await
    .unwrap();
    let seen = std::fs::read_to_string(worktree.path().join("seen.txt")).unwrap();
    assert!(
        seen.lines().any(|line| line == "RUSHDINO_ENV_ID=abc123"),
        "{seen}"
    );
    assert!(seen.lines().any(|line| line.starts_with("PATH=")), "{seen}");
    assert!(!seen.contains("CARGO_MANIFEST_DIR"), "{seen}");
}
