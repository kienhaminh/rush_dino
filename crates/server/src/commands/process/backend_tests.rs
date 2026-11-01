use std::{os::unix::fs::PermissionsExt, path::Path};

use rushdino_common::config::ProcessConfig;

use super::{qualified_host, verify_helper};

fn helper(dir: &Path, prints: &str) -> ProcessConfig {
    let path = dir.join("helper");
    std::fs::write(&path, format!("#!/bin/sh\necho {prints}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    ProcessConfig {
        enabled: true,
        supervisor_path: Some(path),
        ..ProcessConfig::default()
    }
}

#[test]
fn an_unqualified_host_refuses_any_helper_but_the_test_backend() {
    if qualified_host().is_ok() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    for prints in ["seatbelt_label", "unconfined_test_v2", ""] {
        let refused = verify_helper(&helper(dir.path(), prints));
        assert!(refused.is_err(), "{prints:?} was accepted");
    }
    let disabled = ProcessConfig {
        enabled: false,
        ..helper(dir.path(), rushdino_supervisor::UNCONFINED_TEST)
    };
    assert!(verify_helper(&disabled).is_err());
}

#[cfg(all(feature = "test-backend", target_os = "linux"))]
#[test]
fn a_test_build_on_linux_selects_the_helper_naming_the_test_backend() {
    let dir = tempfile::tempdir().unwrap();
    let selected = verify_helper(&helper(dir.path(), rushdino_supervisor::UNCONFINED_TEST))
        .expect("the test helper qualifies");
    assert_eq!(selected.policy, rushdino_supervisor::UNCONFINED_TEST);
}
