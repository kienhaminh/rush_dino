use super::*;
use std::{ffi::OsStr, fs, path::PathBuf};
use tempfile::TempDir;

fn fixture(temp: &TempDir) -> PathBuf {
    let path = temp.path().join("fake-coder");
    fs::write(&path, "fixture").expect("write fixture");
    path
}

fn config(executable: PathBuf) -> FakeProbeConfig {
    FakeProbeConfig {
        executable,
        home: PathBuf::from("/tmp"),
        config_dir: PathBuf::from("/tmp/fake-config"),
        path: vec![PathBuf::from("/bin"), PathBuf::from("/usr/bin")],
        account_id: "fixture-account".into(),
        keychain_scope: "fixture-scope".into(),
        version: "1".into(),
        allowed_classes: vec![],
        timeout_ms: 5_000,
        max_output_bytes: 4_096,
        freshness_seconds: 60,
        setup_budget_id: "fixture-budget".into(),
    }
}

#[tokio::test]
async fn coder_command_uses_fixed_argv_workspace_cwd_and_qualified_environment() {
    let temp = TempDir::new().expect("temp dir");
    let workspace = temp.path().join("admitted workspace");
    fs::create_dir(&workspace).expect("create workspace");
    let config = config(fixture(&temp));
    let command =
        super::super::process::fixture_command(&config, &["--rushdino-code-v1"], Some(&workspace))
            .await
            .expect("configured coder command");
    let command = command.as_std();

    assert_eq!(command.get_current_dir(), Some(workspace.as_path()));
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [OsStr::new("--rushdino-code-v1")]
    );
    for (name, expected) in [
        ("HOME", "/tmp"),
        ("XDG_CONFIG_HOME", "/tmp/fake-config"),
        ("RUSHDINO_FIXTURE_ACCOUNT_ID", "fixture-account"),
        ("RUSHDINO_FIXTURE_KEYCHAIN_SCOPE", "fixture-scope"),
    ] {
        assert!(command.get_envs().any(|(key, value)| {
            key == OsStr::new(name) && value == Some(OsStr::new(expected))
        }));
    }
}
