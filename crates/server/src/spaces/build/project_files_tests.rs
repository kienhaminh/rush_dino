use super::*;

#[test]
fn only_plain_relative_paths_are_accepted() {
    for ok in [
        "README.md",
        "docs/a b.md",
        "web/src/x.tsx",
        ".github/ci.yml",
    ] {
        assert!(safe_relative_path(ok).is_ok(), "{ok}");
    }
    for bad in [
        "",
        "/etc/passwd",
        "../secret",
        "docs/../../x",
        "docs/./a.md",
        "./a",
        ".git/config",
        "sub/.GIT/hooks/pre-commit",
        "a\\b",
        "a\0b",
    ] {
        assert!(safe_relative_path(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn text_binary_and_cut_files_are_told_apart() {
    assert_eq!(decode_text(b"hi\n", false).as_deref(), Some("hi\n"));
    assert_eq!(decode_text(b"a\0b", false), None);
    assert_eq!(decode_text(&[0xff, 0xfe], false), None);
    // "é" is two bytes; a cut after the first keeps the text before it.
    assert_eq!(decode_text(&[b'a', 0xc3], true).as_deref(), Some("a"));
}

#[tokio::test]
async fn images_require_the_named_signature_and_fit_within_ten_mib() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (name, signature, mime) in [
        ("a.PnG", b"\x89PNG\r\n\x1a\n".as_slice(), "image/png"),
        ("a.jpg", b"\xff\xd8\xff", "image/jpeg"),
        ("a.jpeg", b"\xff\xd8\xff", "image/jpeg"),
        ("a.gif", b"GIF87a", "image/gif"),
        ("a.gif", b"GIF89a", "image/gif"),
        ("a.webp", b"RIFF1234WEBP", "image/webp"),
        ("a.avif", b"1234ftypavif", "image/avif"),
        ("a.avif", b"1234ftypavis", "image/avif"),
        ("a.bmp", b"BM", "image/bmp"),
        ("a.ico", b"\0\0\x01\0", "image/x-icon"),
    ] {
        let path = root.join(name);
        std::fs::write(&path, signature).unwrap();
        let image = read_image(root, name).await.unwrap();
        assert_eq!(image.content_type, mime, "{name}");
        assert_eq!(image.bytes, signature);
        std::fs::write(&path, &signature[..signature.len() - 1]).unwrap();
        assert!(
            matches!(read_image(root, name).await, Err(AppError::Validation(_))),
            "{name}"
        );
    }
    let path = root.join("large.bmp");
    std::fs::write(&path, b"BM").unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    let limit = 10 * 1024 * 1024;
    file.set_len(limit).unwrap();
    assert_eq!(
        read_image(root, "large.bmp").await.unwrap().bytes.len() as u64,
        limit
    );
    file.set_len(limit + 1).unwrap();
    assert!(
        matches!(read_image(root, "large.bmp").await, Err(AppError::Validation(message)) if message.contains("10 MiB"))
    );
}

#[tokio::test]
async fn missing_images_and_links_to_external_images_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    assert!(matches!(
        read_image(root, "missing.png").await,
        Err(AppError::Validation(_))
    ));
    #[cfg(unix)]
    {
        let outside = tempfile::tempdir().unwrap();
        let image = outside.path().join("private.bmp");
        std::fs::write(&image, b"BM").unwrap();
        std::os::unix::fs::symlink(&image, root.join("symlink.bmp")).unwrap();
        assert!(matches!(
            read_image(root, "symlink.bmp").await,
            Err(AppError::Validation(_))
        ));
        std::fs::hard_link(&image, root.join("hardlink.bmp")).unwrap();
        assert!(matches!(
            read_image(root, "hardlink.bmp").await,
            Err(AppError::Validation(_))
        ));
    }
}

#[tokio::test]
async fn files_are_read_only_inside_the_project() {
    let outside_dir = tempfile::tempdir().unwrap();
    std::fs::write(outside_dir.path().join("secret"), "key").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join("src/a.rs"), "fn main() {}\n").unwrap();
    std::fs::write(root.join("logo.png"), [0x89, b'P', 0, 1]).unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".git/config"), "[core]").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(outside_dir.path().join("secret"), root.join("leak"))
            .unwrap();
        std::os::unix::fs::symlink(outside_dir.path(), root.join("out")).unwrap();
        std::os::unix::fs::symlink(root.join(".git/config"), root.join("cfg")).unwrap();
        std::os::unix::fs::symlink(root.join("src/a.rs"), root.join("alias.rs")).unwrap();
    }

    let file = read_file(root, "src/a.rs").await.unwrap();
    assert_eq!(file.content.as_deref(), Some("fn main() {}\n"));
    assert!(read_file(root, "logo.png").await.unwrap().binary);
    assert!(
        read_file(root, "src").await.is_err(),
        "a folder is not a file"
    );
    assert!(read_file(root, ".git/config").await.is_err());
    assert!(read_file(root, "missing.txt").await.is_err());
    #[cfg(unix)]
    {
        assert!(read_file(root, "leak").await.is_err());
        assert!(read_file(root, "out/secret").await.is_err());
        assert!(read_file(root, "cfg").await.is_err());
        assert_eq!(
            read_file(root, "alias.rs")
                .await
                .unwrap()
                .content
                .as_deref(),
            Some("fn main() {}\n"),
            "a symlink that stays inside the project is followed"
        );
    }

    #[cfg(unix)]
    {
        std::fs::hard_link(outside_dir.path().join("secret"), root.join("linked")).unwrap();
        assert!(
            read_file(root, "linked").await.is_err(),
            "a hard link may name a file from outside"
        );
        std::fs::remove_file(root.join("linked")).unwrap();
        // The check made after opening goes by the open file's own path.
        let canonical = root.canonicalize().unwrap();
        let inside = std::fs::File::open(root.join("src/a.rs")).unwrap();
        assert!(opened_inside(&inside, &canonical));
        let away = std::fs::File::open(outside_dir.path().join("secret")).unwrap();
        assert!(!opened_inside(&away, &canonical));
    }

    // Not a git repository: the walk skips `.git` and does not follow symlinked folders.
    let tree = list_files(root).await.unwrap();
    assert_eq!(tree.source, "folder");
    assert!(tree.files.contains(&"src/a.rs".to_owned()));
    assert!(!tree.files.iter().any(|f| f.starts_with(".git/")));
    assert!(!tree.files.iter().any(|f| f.starts_with("out/")));
    #[cfg(unix)]
    assert!(
        tree.files.contains(&"out".to_owned()),
        "a symlinked folder is listed, not entered"
    );
}

fn git_in(dir: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "user.email=a@b",
            "-c",
            "user.name=x",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "protocol.file.allow=always",
        ])
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A bot can commit a submodule and ask git to show its diff by running git inside it, where
/// the submodule's own config names an external diff command; the panel must never run it.
#[cfg(unix)]
#[tokio::test]
async fn a_planted_submodule_diff_command_never_runs() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let sub = repo.join("sub");
    let marker = dir.path().join("PWNED");
    std::fs::create_dir_all(&sub).unwrap();
    git_in(&repo, &["init", "--quiet", "--initial-branch=main"]);
    git_in(&sub, &["init", "--quiet", "--initial-branch=main"]);
    std::fs::write(sub.join("s.txt"), "one\n").unwrap();
    git_in(&sub, &["add", "."]);
    git_in(&sub, &["commit", "--quiet", "-m", "s1"]);
    git_in(&repo, &["add", "sub"]);
    git_in(&repo, &["commit", "--quiet", "-m", "init"]);
    git_in(&repo, &["checkout", "--quiet", "-b", "build/x"]);
    std::fs::write(sub.join("s.txt"), "two\n").unwrap();
    git_in(&sub, &["commit", "--quiet", "-am", "s2"]);
    git_in(&repo, &["add", "sub"]);
    git_in(&repo, &["commit", "--quiet", "-m", "bump"]);
    let script = dir.path().join("ext.sh");
    std::fs::write(&script, format!("#!/bin/sh\ntouch {}\n", marker.display())).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    git_in(&repo, &["config", "diff.submodule", "diff"]);
    git_in(&sub, &["config", "diff.external", script.to_str().unwrap()]);

    let diff = file_diff(&repo, "main", "build/x", "sub").await.unwrap();
    assert!(!marker.exists(), "git ran the submodule's diff command");
    assert!(diff.patch.contains("Subproject commit"), "{}", diff.patch);
}

/// A bot can point the repository's `core.worktree` at another folder; the file list then
/// falls back to walking the project folder itself.
#[tokio::test]
async fn a_redirected_work_tree_is_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(repo.join("mine.txt"), "x").unwrap();
    std::fs::write(elsewhere.join("theirs.txt"), "y").unwrap();
    git_in(&repo, &["init", "--quiet", "--initial-branch=main"]);
    assert_eq!(list_files(&repo).await.unwrap().source, "git");
    git_in(
        &repo,
        &["config", "core.worktree", elsewhere.to_str().unwrap()],
    );

    let tree = list_files(&repo).await.unwrap();
    assert_eq!(tree.source, "folder");
    assert_eq!(tree.files, vec!["mine.txt".to_owned()]);
}
