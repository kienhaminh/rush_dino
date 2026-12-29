use super::*;

#[test]
fn config_template_preserves_backslashes_and_quotes_in_paths() {
    let path = Path::new(r#"C:\Users\operator\a "quoted" home"#);
    let config: toml::Value = toml::from_str(&default_config_template(path)).unwrap();
    assert_eq!(config["data_dir"].as_str().unwrap(), path.to_str().unwrap());
    assert_eq!(
        config["db_path"].as_str().unwrap(),
        path.join("data.db").to_str().unwrap()
    );
}

#[cfg(unix)]
#[test]
fn runtime_home_is_private_whatever_the_umask() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    fs::create_dir(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o777)).unwrap();
    secure_directory_if_unix(&home).unwrap();
    assert_eq!(
        fs::metadata(&home).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

#[test]
fn repeated_initialization_preserves_existing_home_contents() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path();
    let paths = [
        "trials/results",
        "studios/draft",
        "projects/source",
        "plugins/custom",
        "workspaces/notes",
        ".supervisor/config",
        "upload-staging/part",
        "tmp/telegram-media/photo",
        ".workflow-dispatcher.lock",
        "data.db.workflow-dispatcher.lock",
        ".rushdino-state.json",
        ".shared-agent-definitions-v1",
        "config.toml",
        "credentials.toml",
    ];
    for rel in paths {
        let path = home.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, rel).unwrap();
    }
    for _ in 0..2 {
        ensure_rushdino_dir_at(home).unwrap();
        assert!(home.join(WORK_DIR).is_dir());
        for rel in paths {
            assert_eq!(fs::read_to_string(home.join(rel)).unwrap(), rel);
        }
    }
}
