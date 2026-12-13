use super::*;

#[test]
fn a_missing_path_resolves_through_its_nearest_real_folder() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().canonicalize().unwrap();
    std::fs::create_dir(base.join("real")).unwrap();
    std::os::unix::fs::symlink(base.join("real"), base.join("link")).unwrap();
    assert_eq!(
        real(&base.join("link/not-yet/deeper")),
        Some(base.join("real/not-yet/deeper"))
    );
    assert_eq!(real(&base.join("link")), Some(base.join("real")));
    assert_eq!(real(Path::new("relative/path")), None);
    assert_eq!(real(&base.join("missing/../escape")), None);
}

#[test]
fn a_fence_allows_writes_only_below_its_roots() {
    let fence = Fence {
        writable: vec![PathBuf::from("/work/repo"), PathBuf::from("/tmp")],
        proxied_network: true,
    };
    assert!(fence.allows_write(Path::new("/work/repo/src/main.rs")));
    assert!(fence.allows_write(Path::new("/tmp")));
    assert!(!fence.allows_write(Path::new("/work/repository")));
    assert!(!fence.allows_write(Path::new("/home/me/.zshrc")));
    assert!(!fence.writes_anywhere());
    assert!(Fence::open().writes_anywhere());
}

#[test]
fn cli_state_is_not_a_default_writable_root() {
    let home = Path::new("/home/me");
    let roots = home_roots(home);
    for state in [".codex", ".claude", ".gemini", ".local/share/opencode"] {
        assert!(!roots.iter().any(|root| home.join(state).starts_with(root)));
    }
}
