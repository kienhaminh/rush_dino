//! Failure modes: a shell is allowed to write in the user's home, `/`, a file or a missing path; a
//! hidden directory under the home (keys, agents' start-up files) or `Library` counts as a project
//! folder; an ordinary project under the home, or one outside it, is refused.
use std::fs;

use super::writable_folder;

fn dir(root: &std::path::Path, path: &str) -> std::path::PathBuf {
    let dir = root.join(path);
    fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

#[test]
fn only_project_directories_are_writable() {
    let tmp = tempfile::tempdir().unwrap();
    let home = dir(tmp.path(), "home");
    let outside = dir(tmp.path(), "volume/app");
    let app = dir(&home, "Code/app");
    let docs = dir(&home, "Documents/notes");
    assert_eq!(writable_folder(&app, &home), Some(app.clone()));
    assert_eq!(writable_folder(&docs, &home), Some(docs.clone()));
    assert_eq!(writable_folder(&outside, &home), Some(outside.clone()));

    for refused in [
        home.clone(),
        home.parent().unwrap().to_path_buf(),
        "/".into(),
        dir(&home, ".ssh"),
        dir(&home, ".config/tool"),
        dir(&home, "Library/LaunchAgents"),
        dir(&home, "Code/.git-hooks"),
        home.join("missing"),
    ] {
        assert_eq!(writable_folder(&refused, &home), None, "{refused:?}");
    }
    let file = home.join("Code/app/main.rs");
    fs::write(&file, "fn main() {}").unwrap();
    assert_eq!(writable_folder(&file, &home), None);
}
