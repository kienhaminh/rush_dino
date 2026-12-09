use super::*;

/// A fresh folder removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("rushdino-uploads-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_folder_sends_its_files_below_its_own_name() {
    let base = Scratch::new();
    let folder = base.path().join("Project");
    std::fs::create_dir_all(folder.join("src")).unwrap();
    std::fs::create_dir_all(folder.join("empty")).unwrap();
    std::fs::create_dir_all(folder.join(".git")).unwrap();
    std::fs::write(folder.join(".git/HEAD"), "ref").unwrap();
    std::fs::write(folder.join("src/main.rs"), "fn main() {}").unwrap();
    std::fs::write(folder.join("README.md"), "hi").unwrap();
    let photo = base.path().join("photo.png");
    std::fs::write(&photo, [1u8, 2, 3]).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&photo, folder.join("link.png")).unwrap();

    let got = manifest(&[folder.clone(), photo.clone()]).unwrap();
    let files: Vec<(&str, u64)> = got
        .files
        .iter()
        .map(|(_, rel, size)| (rel.as_str(), *size))
        .collect();
    assert_eq!(
        files,
        vec![
            ("Project/README.md", 2),
            ("Project/src/main.rs", 12),
            ("photo.png", 3),
        ]
    );
    assert_eq!(got.folders, vec!["Project/empty".to_owned()]);
    assert_eq!(got.files[2].0, photo);
}

#[test]
fn nothing_to_send_is_an_error() {
    let base = Scratch::new();
    let link = base.path().join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(base.path(), &link).unwrap();
    #[cfg(unix)]
    assert!(manifest(&[link]).is_err());
    assert!(manifest(&[]).is_err());
}

#[test]
fn a_viewer_copy_keeps_only_a_safe_name() {
    let saved = save_for_viewer("space-1", "shots/../a b?.png", b"png").unwrap();
    assert_eq!(saved.file_name().unwrap(), "a b_.png");
    assert_eq!(std::fs::read(&saved).unwrap(), b"png");
    assert!(saved.starts_with(std::env::temp_dir().join("RushDino")));
    assert!(save_for_viewer("space-1", "..", b"x").is_err());
}
