use std::path::{Path, PathBuf};

use rushdino_common::config::LocalClisConfig;

use super::LocalCliProbe;

fn write_shim(dir: &Path, name: &str, executable: bool) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, "#!/bin/sh\nexit 0\n").expect("write shim");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if executable { 0o755 } else { 0o644 };
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode))
            .expect("set shim permissions");
    }
    path
}

#[test]
fn detect_all_reports_installed_and_missing_clis_from_shims() {
    let temp = tempfile::tempdir().expect("tempdir");
    let primary_bin = temp.path().join("primary");
    let secondary_bin = temp.path().join("secondary");
    std::fs::create_dir_all(&primary_bin).expect("create primary bin");
    std::fs::create_dir_all(&secondary_bin).expect("create secondary bin");

    let codex_primary = write_shim(&primary_bin, "codex", true);
    let _codex_secondary = write_shim(&secondary_bin, "codex", true);
    let agy_shim = write_shim(&secondary_bin, "agy", true);
    // Non-coding tools are not tracked even when installed.
    let _gh_shim = write_shim(&primary_bin, "gh", true);
    // Non-executable files must not be treated as installed CLIs on Unix.
    let _non_exec_claude = write_shim(&primary_bin, "claude", false);

    let probe = LocalCliProbe {
        home: temp.path().to_path_buf(),
        search_dirs: vec![primary_bin, secondary_bin],
    };

    assert_eq!(
        probe.locate_codex().as_deref(),
        Some(codex_primary.as_path())
    );
    assert_eq!(
        probe.locate_antigravity().as_deref(),
        Some(agy_shim.as_path())
    );

    let detected = probe.detect_all();
    let ids: Vec<&str> = detected.iter().map(|entry| entry.id).collect();
    assert_eq!(ids, vec!["codex", "claude", "agy", "opencode"]);

    let find = |id: &str| {
        detected
            .iter()
            .find(|entry| entry.id == id)
            .expect("known cli entry")
    };

    let codex = find("codex");
    assert!(codex.available);
    assert_eq!(codex.binary, "codex");
    assert_eq!(
        codex.path.as_deref(),
        Some(codex_primary.to_string_lossy().as_ref())
    );
    assert_eq!(codex.capabilities, &["coding", "images", "dictation"]);
    assert!(!codex.usage_hint.is_empty());

    let agy = find("agy");
    assert!(agy.available);
    assert_eq!(
        agy.path.as_deref(),
        Some(agy_shim.to_string_lossy().as_ref())
    );

    #[cfg(unix)]
    {
        let claude = find("claude");
        assert!(!claude.available);
        assert!(claude.path.is_none());
    }

    let opencode = find("opencode");
    assert!(!opencode.available, "opencode should be unavailable");
    assert!(opencode.path.is_none(), "opencode should have no path");
    assert!(!opencode.capabilities.is_empty());
    assert!(!opencode.usage_hint.is_empty());
}

#[test]
fn from_config_prefers_configured_bin_dirs_and_home_local_bin() {
    let temp = tempfile::tempdir().expect("tempdir");
    let custom_bin = temp.path().join("custom-bin");
    let fake_home = temp.path().join("home");
    let home_local_bin = fake_home.join(".local/bin");
    std::fs::create_dir_all(&custom_bin).expect("create custom bin");
    std::fs::create_dir_all(&home_local_bin).expect("create home local bin");

    let custom_codex = write_shim(&custom_bin, "codex", true);
    let home_agy = write_shim(&home_local_bin, "agy", true);

    let probe = LocalCliProbe::from_config(&LocalClisConfig {
        bin_dirs: vec![custom_bin],
        home: Some(fake_home),
        discover_system_paths: true,
    });

    assert_eq!(
        probe.locate_codex().as_deref(),
        Some(custom_codex.as_path())
    );
    let agy_entry = probe
        .detect_all()
        .into_iter()
        .find(|entry| entry.id == "agy")
        .expect("agy entry");
    if probe.locate_antigravity().as_deref() == Some(home_agy.as_path()) {
        assert_eq!(
            agy_entry.path.as_deref(),
            Some(home_agy.to_string_lossy().as_ref())
        );
    }
    assert!(agy_entry.available);
}

#[test]
fn model_selection_in_tests_only_searches_fixture_directories() {
    let probe = LocalCliProbe::for_model_selection(&LocalClisConfig::default());
    assert!(probe.search_dirs.is_empty());
    assert_eq!(probe.home, std::env::temp_dir());
}

#[test]
fn discover_system_paths_false_searches_only_configured_bin_dirs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let custom_bin = temp.path().join("only-here");
    let fake_home = temp.path().join("home");
    let home_local_bin = fake_home.join(".local/bin");
    std::fs::create_dir_all(&custom_bin).expect("create custom bin");
    std::fs::create_dir_all(&home_local_bin).expect("create home local bin");

    let custom_codex = write_shim(&custom_bin, "codex", true);
    let _home_claude = write_shim(&home_local_bin, "claude", true);

    let probe = LocalCliProbe::from_config(&LocalClisConfig {
        bin_dirs: vec![custom_bin],
        home: Some(fake_home),
        discover_system_paths: false,
    });

    assert_eq!(
        probe.locate_codex().as_deref(),
        Some(custom_codex.as_path())
    );
    assert!(
        probe.locate_claude().is_none(),
        "HOME_BIN_DIRS must not be searched when discover_system_paths is false"
    );
    assert!(probe.locate_opencode().is_none());
}

#[test]
fn local_cli_cache_hits_within_ttl_and_invalidates_on_config_change() {
    let temp = tempfile::tempdir().expect("tempdir");
    let dir_a = temp.path().join("bin-a");
    let dir_b = temp.path().join("bin-b");
    std::fs::create_dir_all(&dir_a).unwrap();
    std::fs::create_dir_all(&dir_b).unwrap();
    write_shim(&dir_a, "codex", true);
    write_shim(&dir_b, "claude", true);

    let cache = super::LocalCliCache::default();
    let cfg_a = LocalClisConfig {
        bin_dirs: vec![dir_a.clone()],
        home: Some(temp.path().to_path_buf()),
        discover_system_paths: false,
    };
    let first = cache.detect_all(&cfg_a);
    assert!(first.iter().find(|c| c.id == "codex").unwrap().available);
    assert!(!first.iter().find(|c| c.id == "claude").unwrap().available);

    // Removing the binary inside TTL still serves cached capabilities for the same config.
    std::fs::remove_file(dir_a.join("codex")).unwrap();
    let cached = cache.detect_all(&cfg_a);
    assert!(cached.iter().find(|c| c.id == "codex").unwrap().available);

    // Changing LocalClisConfig immediately misses and re-probes.
    let cfg_b = LocalClisConfig {
        bin_dirs: vec![dir_b],
        home: Some(temp.path().to_path_buf()),
        discover_system_paths: false,
    };
    let refreshed = cache.detect_all(&cfg_b);
    assert!(
        !refreshed
            .iter()
            .find(|c| c.id == "codex")
            .unwrap()
            .available
    );
    assert!(
        refreshed
            .iter()
            .find(|c| c.id == "claude")
            .unwrap()
            .available
    );
}
