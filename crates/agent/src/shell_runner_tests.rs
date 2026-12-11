use std::time::Duration;

use super::run_shell;

#[cfg(unix)]
#[test]
fn shell_path_does_not_prepend_current_executable_directory() {
    let exe = std::env::current_exe().expect("current exe");
    let exe_dir = exe.parent().expect("exe parent");
    let orig_dirs: Vec<std::path::PathBuf> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    let shell_dirs: Vec<std::path::PathBuf> = std::env::split_paths(&super::shell_path()).collect();

    assert!(
        orig_dirs.contains(&exe_dir.to_path_buf()) || !shell_dirs.contains(&exe_dir.to_path_buf()),
        "shell_path must not inject exe dir {}",
        exe_dir.display()
    );
    if exe_dir.file_name().is_some_and(|name| name == "deps") {
        if let Some(parent) = exe_dir.parent() {
            assert!(
                orig_dirs.contains(&parent.to_path_buf())
                    || !shell_dirs.contains(&parent.to_path_buf()),
                "shell_path must not inject CLI dir {}",
                parent.display()
            );
        }
    }
    if let Some(first_orig) = orig_dirs.first() {
        assert_eq!(shell_dirs.first(), Some(first_orig));
    }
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
    let run =
        tokio::spawn(
            async move { run_shell(script, &task_cwd, Duration::from_secs(10), None).await },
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
    let output = run_shell(script, temp.path(), Duration::from_secs(10), None)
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

// Failure cases: on Linux a bot shell reads the operator's credentials or the database, a guard
// that cannot be built lets the command run unguarded, or the guard stops ordinary work below the
// home. Landlock cannot let a command add entries right inside the runtime home (it holds the
// private files), so ordinary work happens in a folder below it.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_bot_shell_on_linux_cannot_read_the_runtime_secrets() {
    if !rushdino_security::landlock_guard::available() {
        eprintln!("Landlock is unavailable here; skipping");
        return;
    }
    let home = tempfile::tempdir().expect("runtime home");
    let home = home.path().canonicalize().expect("real home");
    std::fs::write(
        home.join("credentials.toml"),
        "api_secret = \"SECRET_MARKER\"",
    )
    .unwrap();
    std::fs::write(home.join("data.db"), "DB_MARKER").unwrap();
    std::fs::create_dir(home.join("work")).unwrap();
    std::fs::write(home.join("work/notes.md"), "NOTES_MARKER").unwrap();
    let work = home.join("work");

    let secret = run_shell(
        "cat ../credentials.toml ../data.db",
        &work,
        Duration::from_secs(10),
        Some(&home),
    )
    .await
    .expect("shell");
    assert!(
        !secret.stdout.contains("SECRET_MARKER"),
        "{}",
        secret.stdout
    );
    assert!(!secret.stdout.contains("DB_MARKER"), "{}", secret.stdout);
    assert_ne!(secret.status, "exit status: 0");

    let notes = run_shell(
        "cat notes.md && echo made > made.txt && cat made.txt",
        &work,
        Duration::from_secs(10),
        Some(&home),
    )
    .await
    .expect("shell");
    assert_eq!(notes.status, "exit status: 0", "{}", notes.stderr);
    assert!(notes.stdout.contains("NOTES_MARKER"));
    assert!(notes.stdout.contains("made"));

    let unguarded = run_shell(
        "true",
        &work,
        Duration::from_secs(10),
        Some(std::path::Path::new("/")),
    )
    .await;
    assert!(unguarded.is_err(), "a guard for / must refuse the command");
}

// Failure cases: a bot shell reads the operator's credentials or the database, a guard that
// cannot be built lets the command run unguarded, or the guard stops ordinary work in the home.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_bot_shell_cannot_read_the_runtime_secrets() {
    let home = tempfile::tempdir().expect("runtime home");
    let home = home.path().canonicalize().expect("real home");
    std::fs::write(
        home.join("credentials.toml"),
        "api_secret = \"SECRET_MARKER\"",
    )
    .unwrap();
    std::fs::write(home.join("data.db"), "DB_MARKER").unwrap();
    std::fs::write(home.join("notes.md"), "NOTES_MARKER").unwrap();
    let run = |script: &'static str| {
        let home = home.clone();
        async move {
            run_shell(script, &home, Duration::from_secs(10), Some(&home))
                .await
                .expect("shell")
        }
    };

    let secret = run("cat credentials.toml data.db").await;
    assert!(
        !secret.stdout.contains("SECRET_MARKER"),
        "{}",
        secret.stdout
    );
    assert!(!secret.stdout.contains("DB_MARKER"), "{}", secret.stdout);
    assert_ne!(secret.status, "exit status: 0");

    let notes = run("cat notes.md && echo made > made.txt && cat made.txt").await;
    assert_eq!(notes.status, "exit status: 0", "{}", notes.stderr);
    assert!(notes.stdout.contains("NOTES_MARKER"));
    assert!(notes.stdout.contains("made"));

    let unguarded = run_shell(
        "true",
        &home,
        Duration::from_secs(10),
        Some(std::path::Path::new("/")),
    )
    .await;
    assert!(unguarded.is_err(), "a guard for / must refuse the command");
}

// Failure case: macOS reports a sandbox inside the guard with other text than `bash` looks for,
// so the operator is never offered the card and the bot gets no hint.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_sandbox_started_inside_the_guard_fails_with_the_text_bash_looks_for() {
    let home = tempfile::tempdir().expect("runtime home");
    let home = home.path().canonicalize().expect("real home");
    let nested = "/usr/bin/sandbox-exec -p '(version 1)(allow default)' /bin/echo nested-ran";
    let output = run_shell(nested, &home, Duration::from_secs(10), Some(&home))
        .await
        .expect("shell");
    let shown = format!("{} | {} | {}", output.status, output.stdout, output.stderr);
    assert!(
        output.stdout.contains(super::NESTED_SANDBOX)
            || output.stderr.contains(super::NESTED_SANDBOX),
        "{shown}"
    );
    assert!(!output.stdout.contains("nested-ran"), "{shown}");

    let unguarded = run_shell(nested, &home, Duration::from_secs(10), None)
        .await
        .expect("shell");
    assert!(
        unguarded.stdout.contains("nested-ran"),
        "{} | {}",
        unguarded.stdout,
        unguarded.stderr
    );
}
