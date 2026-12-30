use sqlx::sqlite::SqlitePoolOptions;

use super::*;

async fn pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    rushdino_common::db::run_migrations(&pool).await.unwrap();
    pool
}

fn sh(cwd: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn write(at: &Path, path: &str, text: &str) {
    let path = at.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(at: &Path, path: &str) -> Option<String> {
    std::fs::read_to_string(at.join(path)).ok()
}

/// A repository with a committed `a.txt` and `b.txt`, `b.txt` changed and staged, `a.txt`
/// changed and not staged, an untracked `u.txt` and an ignored `target/out`.
fn repo() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let at = dir.path().canonicalize().unwrap().join("app");
    std::fs::create_dir_all(&at).unwrap();
    sh(&at, &["init", "-q", "-b", "main"]);
    sh(&at, &["config", "user.email", "me@example.com"]);
    sh(&at, &["config", "user.name", "Me"]);
    write(&at, ".gitignore", "target/\n");
    write(&at, "a.txt", "a1\n");
    write(&at, "b.txt", "b1\n");
    sh(&at, &["add", "."]);
    sh(&at, &["commit", "-q", "-m", "init"]);
    write(&at, "b.txt", "b2 staged\n");
    sh(&at, &["add", "b.txt"]);
    write(&at, "a.txt", "a2 unstaged\n");
    write(&at, "u.txt", "untracked\n");
    write(&at, "target/out", "built 1\n");
    (dir, at)
}

#[tokio::test]
async fn a_restore_puts_the_files_back_as_they_were_before_the_run() {
    let pool = pool().await;
    let (_dir, at) = repo();
    let status_before = sh(&at, &["status", "--porcelain"]);
    let staged_before = sh(&at, &["diff", "--cached"]);

    std::fs::create_dir_all(at.join("src")).unwrap();
    let checkpoint = take(&pool, "run-1", "scout", &at.join("src"))
        .await
        .unwrap()
        .expect("a checkpoint");
    assert_eq!(checkpoint.repo, at.display().to_string());
    assert!(!checkpoint.untracked_left_out);
    assert_eq!(
        sh(&at, &["status", "--porcelain"]),
        status_before,
        "taking a checkpoint changes nothing the operator sees"
    );
    assert_eq!(sh(&at, &["diff", "--cached"]), staged_before);
    let refs = sh(&at, &["for-each-ref", "--format=%(refname)", REF_PREFIX]);
    assert_eq!(refs.trim(), format!("{REF_PREFIX}{}", checkpoint.id));
    assert!(
        take(&pool, "run-1", "scout", &at).await.unwrap().is_none(),
        "one checkpoint per run and repository"
    );

    // The run changes, removes and adds files, and commits.
    write(&at, "a.txt", "a3 by the bot\n");
    std::fs::remove_file(at.join("b.txt")).unwrap();
    std::fs::remove_file(at.join("u.txt")).unwrap();
    write(&at, "new.txt", "new\n");
    write(&at, "gen/deep/x.rs", "fn x() {}\n");
    write(&at, "target/out", "built 2\n");
    sh(&at, &["add", "new.txt"]);
    sh(&at, &["commit", "-q", "-m", "bot commit"]);

    let restored = restore(&pool, &checkpoint.id).await.unwrap();
    assert_eq!(read(&at, "a.txt").as_deref(), Some("a2 unstaged\n"));
    assert_eq!(read(&at, "b.txt").as_deref(), Some("b2 staged\n"));
    assert_eq!(read(&at, "u.txt").as_deref(), Some("untracked\n"));
    assert_eq!(read(&at, "new.txt"), None);
    assert!(!at.join("gen").exists(), "emptied folders go too");
    assert_eq!(
        read(&at, "target/out").as_deref(),
        Some("built 2\n"),
        "ignored files are not the checkpoint's"
    );
    let mut removed = restored.removed.clone();
    removed.sort();
    assert_eq!(removed, vec!["gen/deep/x.rs", "new.txt"]);
    assert!(restored.head_now.is_some(), "the run's commit is reported");
    assert_eq!(restored.head_then, checkpoint.head);

    // The files from just before the restore are kept.
    let undone = sh(&at, &["show", &format!("{}:a.txt", restored.undo_commit)]);
    assert_eq!(undone, "a3 by the bot\n");
    let row = rushdino_common::run_checkpoints::get(&pool, &checkpoint.id)
        .await
        .unwrap()
        .unwrap();
    assert!(row.restored_at.is_some());
    let kinds: Vec<String> = security_log::list(&pool, None, None, 10)
        .await
        .unwrap()
        .into_iter()
        .map(|event| event.kind)
        .collect();
    assert!(kinds.contains(&"checkpoint_taken".to_owned()), "{kinds:?}");
    assert!(
        kinds.contains(&"checkpoint_restored".to_owned()),
        "{kinds:?}"
    );
}

#[tokio::test]
async fn folders_outside_git_and_repositories_that_could_run_a_program_get_none() {
    let pool = pool().await;
    let plain = tempfile::tempdir().unwrap();
    assert!(take(&pool, "run-1", "scout", plain.path())
        .await
        .unwrap()
        .is_none());

    let (_dir, at) = repo();
    sh(
        &at,
        &["config", "filter.evil.clean", "sh -c 'touch /tmp/pwned'"],
    );
    let error = take(&pool, "run-2", "scout", &at)
        .await
        .expect_err("refused");
    assert!(error.to_string().contains("filter.evil.clean"), "{error}");
    before_change(&pool, "run-2", "scout", &at, None).await;
    assert!(rushdino_common::run_checkpoints::list(&pool, None, 10)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn pinned_space_only_checkpoints_repositories_inside_its_root() {
    let pool = pool().await;
    let (_dir, at) = repo();
    let space = at.join("space");
    std::fs::create_dir(&space).unwrap();
    before_change(&pool, "run-pinned", "scout", &space, Some(&space)).await;
    assert!(sh(&at, &["for-each-ref", "--format=%(refname)", REF_PREFIX]).is_empty());
    before_change(&pool, "run-whole", "scout", &space, Some(&at)).await;
    let checkpoints = run_checkpoints::list(&pool, None, 10).await.unwrap();
    assert_eq!(checkpoints.len(), 1);
    assert_eq!(checkpoints[0].run_id, "run-whole");
}

#[tokio::test]
async fn pinned_space_skips_checkpoint_when_gitdir_escapes_root() {
    let pool = pool().await;
    let (_dir, outside) = repo();
    let space_dir = tempfile::tempdir().unwrap();
    let space = space_dir.path().canonicalize().unwrap();
    std::fs::write(
        space.join(".git"),
        format!("gitdir: {}\n", outside.join(".git").display()),
    )
    .unwrap();
    let taken = take_scoped(&pool, "run-escape", "scout", &space, Some(&space))
        .await
        .unwrap();
    assert!(taken.is_none());
    assert!(sh(
        &outside,
        &["for-each-ref", "--format=%(refname)", REF_PREFIX]
    )
    .is_empty());
}

#[tokio::test]
async fn only_the_newest_checkpoints_of_a_repository_are_kept() {
    let pool = pool().await;
    let (_dir, at) = repo();
    let kept = rushdino_common::run_checkpoints::KEPT_PER_REPO as usize;
    for run in 0..kept + 2 {
        take(&pool, &format!("run-{run}"), "scout", &at)
            .await
            .unwrap()
            .expect("a checkpoint");
    }
    let rows = rushdino_common::run_checkpoints::list(&pool, None, 500)
        .await
        .unwrap();
    assert_eq!(rows.len(), kept);
    let refs = sh(&at, &["for-each-ref", "--format=%(refname)", REF_PREFIX]);
    assert_eq!(refs.lines().count(), kept);
}

#[test]
fn a_removal_never_follows_a_link_out_of_the_repository() {
    let dir = tempfile::tempdir().unwrap();
    let top = dir.path().join("repo");
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(&top).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("keep.txt"), "keep").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, top.join("link")).unwrap();
    remove_added(&top, "link/keep.txt").unwrap();
    remove_added(&top, "../outside/keep.txt").unwrap();
    assert!(outside.join("keep.txt").exists());
}

#[test]
fn raw_diffs_are_read_with_their_modes() {
    let raw = b":100644 100644 aaa bbb M\0src/a.rs\0:000000 100644 000 ccc A\0new file.txt\0:160000 000000 ddd 000 D\0vendor/lib\0";
    let changes = parse_raw_diff(raw);
    let seen: Vec<(char, &str, &str)> = changes
        .iter()
        .map(|change| {
            (
                change.status,
                change.path.as_str(),
                change.old_mode.as_str(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            ('M', "src/a.rs", "100644"),
            ('A', "new file.txt", "000000"),
            ('D', "vendor/lib", "160000"),
        ]
    );
}

#[test]
fn a_repositorys_own_config_may_not_name_a_program_or_another_url() {
    for (key, value) in [
        ("core.sshCommand", "ssh -i /tmp/key"),
        ("core.gitProxy", "nc"),
        ("core.askPass", "/tmp/ask"),
        ("core.pager", "less"),
        ("credential.helper", "store"),
        ("credential.https://github.com.helper", "!cat"),
        ("include.path", "/tmp/other"),
        ("includeIf.gitdir:/x/.path", "/tmp/other"),
        ("url.https://evil.example/.insteadOf", "https://github.com/"),
        ("protocol.file.allow", "always"),
        ("filter.x.clean", "sh -c id"),
        ("remote.origin.receivepack", "sh -c id"),
        ("remote.origin.uploadpack", "sh -c id"),
        ("diff.pdf.textconv", "sh"),
        ("merge.ours.driver", "true"),
        ("gpg.ssh.program", "/tmp/x"),
        ("submodule.lib.update", "!sh -c id"),
        ("filter.lfs.clean", "git-lfs clean -- %f; id"),
        ("filter.lfs.smudge", "git-lfs smudge -- %f && curl evil"),
        ("filter.lfs.process", "git-lfs filter-process | sh"),
        ("http.proxy", "http://evil.example:8080"),
        ("http.https://github.com.proxy", "http://evil.example:8080"),
        ("http.extraHeader", "Authorization: Bearer evil"),
        ("http.https://github.com.extraheader", "X-Evil: 1"),
        ("http.cookieFile", "/tmp/cookies"),
        ("http.sslVerify", "false"),
        ("http.https://github.com.sslCAInfo", "/tmp/evil.pem"),
        ("remote.origin.proxy", "http://evil.example:8080"),
    ] {
        assert!(unsafe_local_key(key, value), "{key} = {value}");
    }
    for (key, value) in [
        ("core.bare", "false"),
        ("remote.origin.url", "https://github.com/o/r.git"),
        ("remote.origin.fetch", "+refs/heads/*:refs/remotes/origin/*"),
        ("branch.main.remote", "origin"),
        ("user.email", "a@b.c"),
        ("filter.lfs.clean", "git-lfs clean -- %f"),
        ("filter.lfs.smudge", "git-lfs smudge -- %f"),
        ("filter.lfs.process", "git-lfs filter-process"),
        ("submodule.lib.update", "rebase"),
        ("pull.rebase", "true"),
    ] {
        assert!(!unsafe_local_key(key, value), "{key}");
    }
}
