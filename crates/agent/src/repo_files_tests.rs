use std::path::Path;

use super::{list, read_text, Gitignore};
use crate::repo_git::tests::run_git;

fn write(root: &Path, path: &str, content: &[u8]) {
    let path = root.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// A tree with ignored, generated and hidden files beside real sources.
fn fixture(root: &Path) {
    write(root, ".gitignore", b"*.log\n/secret/\nscratch/\n");
    write(root, "src/main.rs", b"fn main() {}\n");
    write(root, "src/app.log", b"log\n");
    write(root, "secret/key.txt", b"k\n");
    write(root, "docs/scratch/notes.md", b"n\n");
    write(root, "target/debug/out.rs", b"fn generated() {}\n");
    write(root, "web/node_modules/pkg/index.js", b"x\n");
    write(root, "web/src/app.ts", b"export const a = 1;\n");
    write(root, "README.md", b"# hi\n");
}

#[test]
fn a_repository_lists_tracked_and_untracked_files_honoring_gitignore() {
    let repo = tempfile::tempdir().unwrap();
    let root = repo.path();
    fixture(root);
    run_git(root, &["init", "-q"]);
    run_git(root, &["add", "src/main.rs", "README.md", ".gitignore"]);
    run_git(root, &["commit", "-q", "-m", "init"]);
    // Nested .gitignore files count too, and tracked-then-deleted files are gone.
    write(root, "web/.gitignore", b"*.gen.ts\n");
    write(root, "web/src/api.gen.ts", b"export {}\n");
    std::fs::remove_file(root.join("README.md")).unwrap();

    let files = list(root).unwrap();
    assert!(files.git);
    assert_eq!(
        files.files,
        [
            ".gitignore",
            "src/main.rs",
            "web/.gitignore",
            "web/src/app.ts"
        ]
    );

    // A subfolder lists paths relative to itself.
    let sub = list(&root.join("web")).unwrap();
    assert_eq!(sub.files, [".gitignore", "src/app.ts"]);
}

#[test]
fn a_plain_folder_is_walked_skipping_generated_hidden_and_ignored_paths() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    write(root, ".hidden/config.rs", b"fn x() {}\n");

    let files = list(root).unwrap();
    assert!(!files.git);
    assert_eq!(
        files.files,
        [".gitignore", "README.md", "src/main.rs", "web/src/app.ts"]
    );
}

#[test]
fn gitignore_patterns_follow_git_rules_for_simple_globs() {
    let ignore = Gitignore::parse("# comment\n*.tmp\n/build/\ndocs/**/draft.md\n!keep.tmp\n");
    assert!(ignore.matches("a.tmp", false));
    assert!(ignore.matches("deep/b.tmp", false));
    assert!(ignore.matches("build", true));
    assert!(!ignore.matches("build", false));
    assert!(!ignore.matches("src/build", true));
    assert!(ignore.matches("docs/draft.md", false));
    assert!(ignore.matches("docs/a/b/draft.md", false));
    assert!(!ignore.matches("draft.md", false));
}

#[test]
fn only_readable_text_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, "ok.rs", b"fn ok() {}\n");
    write(root, "bin.rs", b"fn a() {}\0\x01");
    write(root, "app.min.js", b"var a=1;\n");
    write(root, "minified.js", &[b'a'; 10_000]);
    write(
        root,
        "huge.rs",
        &vec![b'\n'; (super::MAX_READ_BYTES + 1) as usize],
    );
    write(root, "latin1.rs", b"// caf\xe9\n");
    assert!(read_text(&root.join("ok.rs")).is_some());
    for name in [
        "bin.rs",
        "app.min.js",
        "minified.js",
        "huge.rs",
        "latin1.rs",
    ] {
        assert!(read_text(&root.join(name)).is_none(), "{name} was read");
    }
}

#[test]
fn a_missing_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let error = list(&dir.path().join("nope")).unwrap_err().to_string();
    assert!(error.contains("is not a folder"), "{error}");
}
