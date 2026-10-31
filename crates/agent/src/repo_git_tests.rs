use std::{path::Path, process::Command};

use super::{cut_lines, diff, parse_numstat, parse_porcelain_v2, status, MAX_LISTED_FILES};

/// Runs git in `dir` with a fixed identity and no user or system config.
pub(crate) fn run_git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Ada")
        .env("GIT_AUTHOR_EMAIL", "ada@example.com")
        .env("GIT_COMMITTER_NAME", "Ada")
        .env("GIT_COMMITTER_EMAIL", "ada@example.com")
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn write(root: &Path, path: &str, content: &str) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

#[test]
fn porcelain_v2_headers_and_entries_are_parsed() {
    let raw = [
        "# branch.oid 1234567890abcdef",
        "# branch.head feature/x",
        "# branch.upstream origin/feature/x",
        "# branch.ab +2 -3",
        "1 M. N... 100644 100644 100644 aaa bbb src/staged file.rs",
        "1 .M N... 100644 100644 100644 aaa bbb src/unstaged.rs",
        "1 MM N... 100644 100644 100644 aaa bbb both.rs",
        "2 R. N... 100644 100644 100644 aaa bbb R100 new.rs",
        "old.rs",
        "u UU N... 100644 100644 100644 100644 aaa bbb ccc conflict.rs",
        "? notes.txt",
        "",
    ]
    .join("\0");
    let status = parse_porcelain_v2(raw.as_bytes());
    assert_eq!(status.head.as_deref(), Some("1234567"));
    assert_eq!(status.branch.as_deref(), Some("feature/x"));
    assert_eq!(status.upstream.as_deref(), Some("origin/feature/x"));
    assert_eq!((status.ahead, status.behind), (2, 3));
    let paths = |group: &super::FileGroup| -> Vec<(String, &str)> {
        group
            .files
            .iter()
            .map(|f| (f.path.clone(), f.status))
            .collect()
    };
    assert_eq!(
        paths(&status.staged),
        [
            ("src/staged file.rs".to_owned(), "modified"),
            ("both.rs".to_owned(), "modified"),
            ("new.rs".to_owned(), "renamed"),
        ]
    );
    assert_eq!(status.staged.files[2].from.as_deref(), Some("old.rs"));
    assert_eq!(
        paths(&status.unstaged),
        [
            ("src/unstaged.rs".to_owned(), "modified"),
            ("both.rs".to_owned(), "modified"),
        ]
    );
    assert_eq!(
        paths(&status.conflicted),
        [("conflict.rs".to_owned(), "unmerged")]
    );
    assert_eq!(
        paths(&status.untracked),
        [("notes.txt".to_owned(), "untracked")]
    );
}

#[test]
fn detached_and_unborn_heads_have_no_branch_or_commit() {
    let status = parse_porcelain_v2(b"# branch.oid (initial)\0# branch.head (detached)\0");
    assert_eq!(status.head, None);
    assert_eq!(status.branch, None);
    assert!(status.is_clean());
}

#[test]
fn file_groups_are_bounded_but_counted() {
    let raw: String = (0..MAX_LISTED_FILES + 7)
        .map(|i| format!("? file{i}.txt\0"))
        .collect();
    let status = parse_porcelain_v2(raw.as_bytes());
    assert_eq!(status.untracked.total, MAX_LISTED_FILES + 7);
    assert_eq!(status.untracked.files.len(), MAX_LISTED_FILES);
}

#[test]
fn numstat_totals_count_renames_and_binaries() {
    let raw = "3\t1\tsrc/a.rs\0-\t-\tlogo.png\0\
               2\t0\t\0old.rs\0new.rs\0";
    let stat = parse_numstat(raw.as_bytes());
    assert_eq!((stat.files, stat.insertions, stat.deletions), (3, 5, 1));
    assert_eq!(stat.per_file[1].insertions, None);
    assert_eq!(stat.per_file[2].path, "new.rs");
}

#[test]
fn long_text_is_cut_at_a_line_boundary() {
    let (text, cut) = cut_lines("one\ntwo\nthree\n", 9);
    assert_eq!((text.as_str(), cut), ("one\ntwo\n", true));
    let (text, cut) = cut_lines("short\n", 9);
    assert_eq!((text.as_str(), cut), ("short\n", false));
}

#[test]
fn status_and_diff_of_a_real_repository() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    run_git(root, &["init", "-q"]);
    write(root, "src/lib.rs", "pub fn one() {}\n");
    write(root, "README.md", "hello\n");
    run_git(root, &["add", "."]);
    run_git(root, &["commit", "-q", "-m", "first commit"]);
    run_git(root, &["checkout", "-q", "-b", "feature/status"]);
    write(root, "src/lib.rs", "pub fn one() {}\npub fn two() {}\n");
    write(root, "README.md", "hello\nworld\n");
    run_git(root, &["add", "README.md"]);
    write(root, "notes.txt", "untracked\n");

    let status = status(&root.join("src")).unwrap();
    assert_eq!(status.root, root.canonicalize().unwrap());
    assert_eq!(status.branch.as_deref(), Some("feature/status"));
    assert_eq!(status.upstream, None);
    assert!(status.head.is_some());
    assert_eq!(status.staged.files[0].path, "README.md");
    assert_eq!(status.unstaged.files[0].path, "src/lib.rs");
    assert_eq!(status.untracked.files[0].path, "notes.txt");
    assert_eq!(
        (status.staged_stat.files, status.staged_stat.insertions),
        (1, 1)
    );
    assert_eq!(
        (status.unstaged_stat.files, status.unstaged_stat.insertions),
        (1, 1)
    );
    assert_eq!(status.recent_commits.len(), 1);
    assert_eq!(status.recent_commits[0].subject, "first commit");
    assert_eq!(status.recent_commits[0].author, "Ada");

    // Paths are relative to the folder asked about.
    let unstaged = diff(&root.join("src"), Some("lib.rs"), false).unwrap();
    assert!(
        unstaged.text.contains("+pub fn two() {}"),
        "{}",
        unstaged.text
    );
    assert!(!unstaged.truncated);
    let staged = diff(root, None, true).unwrap();
    assert!(staged.text.contains("+world"));
    assert!(!staged.text.contains("two()"));
    let untracked = diff(root, Some("notes.txt"), false).unwrap();
    assert!(untracked.text.contains("+untracked"), "{}", untracked.text);
}

#[test]
fn a_fresh_repository_and_a_plain_folder() {
    let repo = tempfile::tempdir().unwrap();
    run_git(repo.path(), &["init", "-q"]);
    write(repo.path(), "a.txt", "a\n");
    let status = status(repo.path()).unwrap();
    assert_eq!(status.branch.as_deref(), Some("main"));
    assert_eq!(status.head, None);
    assert!(status.recent_commits.is_empty());
    assert_eq!(status.untracked.total, 1);

    let plain = tempfile::tempdir().unwrap();
    let error = super::status(plain.path()).unwrap_err().to_string();
    assert!(error.contains("not inside a git repository"), "{error}");
}
