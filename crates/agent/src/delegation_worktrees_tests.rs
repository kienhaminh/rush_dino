use super::*;
use std::{fs, process::Command};
use tempfile::TempDir;

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn repo() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(dir.path(), &["config", "user.name", "Test"]);
    git(dir.path(), &["config", "user.email", "test@example.com"]);
    fs::write(dir.path().join("tracked"), "original").unwrap();
    git(dir.path(), &["add", "tracked"]);
    git(dir.path(), &["commit", "-qm", "initial"]);
    dir
}

#[test]
fn snapshot_preserves_source_and_refuses_to_remove_changes() {
    let repo = repo();
    fs::write(repo.path().join("tracked"), "staged").unwrap();
    git(repo.path(), &["add", "tracked"]);
    fs::write(repo.path().join("tracked"), "working").unwrap();
    fs::write(repo.path().join("new"), "untracked").unwrap();
    let before = git(
        repo.path(),
        &["status", "--porcelain=v1", "--", "tracked", "new"],
    );
    let worktree = create(repo.path(), "assignment/one", Some(2), "").unwrap();
    assert_eq!(
        fs::read_to_string(worktree.path.join("tracked")).unwrap(),
        "working"
    );
    assert_eq!(
        fs::read_to_string(worktree.path.join("new")).unwrap(),
        "untracked"
    );
    assert_eq!(
        git(
            repo.path(),
            &["status", "--porcelain=v1", "--", "tracked", "new"]
        ),
        before
    );
    assert!(!list(repo.path()).unwrap()[0].dirty);
    let path = worktree.path.clone();
    drop(worktree);
    fs::write(path.join("new"), "edit").unwrap();
    assert!(remove(repo.path(), &path).is_err());
    assert!(path.exists());
    git(&path, &["add", "new"]);
    git(&path, &["commit", "-qm", "agent edit"]);
    assert!(remove(repo.path(), &path).is_err());
    assert!(path.exists());
}

#[test]
fn cap_counts_other_linked_worktrees_and_clean_removal_preserves_branch() {
    let repo = repo();
    let first = create(repo.path(), "first", Some(2), "").unwrap();
    let second = create(repo.path(), "second", Some(2), "").unwrap();
    assert!(create(repo.path(), "third", Some(2), "").is_err());
    let path = first.path.clone();
    let branch = first.branch.clone();
    drop(first);
    remove(repo.path(), &path).unwrap();
    assert!(!path.exists());
    assert!(!git(repo.path(), &["branch", "--list", &branch]).is_empty());
    assert!(create(repo.path(), "third", Some(2), "").is_ok());
    assert!(second.path.exists());
}

#[test]
fn checkout_hooks_are_disabled_and_subdirectories_are_not_eligible() {
    use std::os::unix::fs::PermissionsExt;
    let repo = repo();
    fs::create_dir(repo.path().join("subdir")).unwrap();
    assert!(!eligible(&repo.path().join("subdir")).unwrap());
    let hook = repo.path().join(".git/hooks/post-checkout");
    fs::write(&hook, "#!/bin/sh\ntouch hook-ran\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let worktree = create(repo.path(), "hook-check", Some(2), "").unwrap();
    assert!(!worktree.path.join("hook-ran").exists());
}

#[test]
fn concurrent_creates_respect_the_limit() {
    let repo = repo();
    let root = repo.path().to_path_buf();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let threads: Vec<_> = (0..2)
        .map(|i| {
            let root = root.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                create(&root, &format!("assignment-{i}"), Some(1), "")
            })
        })
        .collect();
    assert_eq!(
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .filter(|result| result.is_ok())
            .count(),
        1
    );
}

#[test]
fn finish_commits_only_assignment_changes_and_preserves_source_snapshot() {
    let repo = repo();
    fs::write(repo.path().join("tracked"), "source edit").unwrap();
    fs::write(repo.path().join("source-new"), "source new").unwrap();
    let wt = create(repo.path(), "handoff", Some(2), "").unwrap();
    fs::write(wt.path.join("agent-new"), "agent edit").unwrap();
    let commit = finish(repo.path(), &wt.path, "agent handoff")
        .unwrap()
        .unwrap();
    assert_eq!(git(&wt.path, &["rev-parse", "HEAD"]), commit);
    assert_eq!(git(&wt.path, &["show", "HEAD:agent-new"]), "agent edit");
    assert_eq!(git(&wt.path, &["show", "HEAD:tracked"]), "original");
    assert!(!Command::new("git")
        .arg("-C")
        .arg(&wt.path)
        .args(["cat-file", "-e", "HEAD:source-new"])
        .status()
        .unwrap()
        .success());
    assert_eq!(
        fs::read_to_string(wt.path.join("tracked")).unwrap(),
        "source edit"
    );
    assert_eq!(
        fs::read_to_string(repo.path().join("tracked")).unwrap(),
        "source edit"
    );
}

#[test]
fn finish_refuses_preexisting_edits_and_staging_and_skips_empty_changes() {
    let repo = repo();
    fs::write(repo.path().join("tracked"), "source edit").unwrap();
    let wt = create(repo.path(), "refusal", Some(2), "").unwrap();
    assert!(finish(repo.path(), &wt.path, "empty").unwrap().is_none());
    fs::write(wt.path.join("tracked"), "agent changed source edit").unwrap();
    fs::write(wt.path.join("other"), "agent").unwrap();
    assert!(finish(repo.path(), &wt.path, "refuse").is_err());
    assert_eq!(git(&wt.path, &["rev-parse", "HEAD"]), wt.baseline_commit);
    fs::write(wt.path.join("tracked"), "source edit").unwrap();
    git(&wt.path, &["add", "other"]);
    assert!(finish(repo.path(), &wt.path, "refuse staged").is_err());
    assert_eq!(git(&wt.path, &["rev-parse", "HEAD"]), wt.baseline_commit);
}

#[test]
fn ignored_files_are_not_committed_or_removed() {
    let repo = repo();
    fs::write(repo.path().join(".gitignore"), "secret\n").unwrap();
    let wt = create(repo.path(), "ignored", Some(2), "").unwrap();
    fs::write(wt.path.join("secret"), "private").unwrap();
    fs::write(wt.path.join("new"), "deliverable").unwrap();
    assert!(finish(repo.path(), &wt.path, "handoff").unwrap().is_some());
    assert!(wt.path.join("secret").exists());
    let path = wt.path.clone();
    drop(wt);
    assert!(remove(repo.path(), &path).is_err());
    assert!(path.join("secret").exists());
}

#[test]
fn finish_respects_an_existing_git_index_lock() {
    let repo = repo();
    let wt = create(repo.path(), "locked", Some(2), "").unwrap();
    fs::write(wt.path.join("new"), "deliverable").unwrap();
    let index = git(
        &wt.path,
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    );
    let lock = format!("{index}.lock");
    fs::write(&lock, "another writer").unwrap();
    assert!(finish(repo.path(), &wt.path, "handoff").is_err());
    assert_eq!(fs::read_to_string(lock).unwrap(), "another writer");
    assert_eq!(git(&wt.path, &["rev-parse", "HEAD"]), wt.baseline_commit);
}

#[test]
fn committed_clean_worktree_can_be_listed_and_removed() {
    let repo = repo();
    let wt = create(repo.path(), "clean-handoff", Some(2), "").unwrap();
    fs::write(wt.path.join("new"), "delivered").unwrap();
    let commit = finish(repo.path(), &wt.path, "handoff").unwrap().unwrap();
    let status = list(repo.path()).unwrap();
    assert_eq!(status.len(), 1);
    assert!(!status[0].dirty);
    assert_eq!(status[0].worktree.baseline_commit, commit);
    let path = wt.path.clone();
    drop(wt);
    remove(repo.path(), &path).unwrap();
    assert!(!path.exists());
}

#[test]
fn failed_snapshot_remains_listed_for_recovery() {
    let repo = repo();
    fs::write(repo.path().join("tracked"), "line\n").unwrap();
    git(repo.path(), &["add", "tracked"]);
    git(repo.path(), &["commit", "-qm", "text"]);
    git(repo.path(), &["config", "core.autocrlf", "true"]);
    let failure = create(repo.path(), "failed", Some(2), "")
        .unwrap_err()
        .to_string();
    let entries = list(repo.path()).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].worktree.assignment_id, "failed");
    assert!(!entries[0].ready);
    assert!(entries[0].dirty);
    assert!(entries[0].worktree.path.exists());
    assert!(failure.contains(&entries[0].worktree.path.display().to_string()));
    assert!(failure.contains(&entries[0].worktree.branch));
    let name = entries[0]
        .worktree
        .path
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    assert!(assignment_lease(&common(repo.path()).unwrap(), name).is_ok());
}

#[test]
fn active_assignment_lease_blocks_removal_until_all_handles_drop() {
    let repo = repo();
    let wt = create(repo.path(), "leased", Some(2), "").unwrap();
    let path = wt.path.clone();
    let other = wt.clone();
    assert!(list(repo.path()).unwrap()[0].active);
    assert!(remove(repo.path(), &path).is_err());
    drop(wt);
    assert!(remove(repo.path(), &path).is_err());
    drop(other);
    assert!(!list(repo.path()).unwrap()[0].active);
    remove(repo.path(), &path).unwrap();
    assert!(!path.exists());
}
