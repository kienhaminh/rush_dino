use std::{fs, path::PathBuf};

use super::{
    PilotApprovedTest, PilotBudget, PilotCliAuthMode, PilotCliVersionPolicy, PilotConfig,
    PilotConnectionProfile, PilotNetworkPolicy, PilotScope, PilotSetupError, PilotSetupErrorCode,
    PilotWorkspace,
};
use crate::config::{AppConfig, AuthMethod, Provider, ProviderProfile};

fn valid_pilot(root: &std::path::Path) -> PilotConfig {
    let home = root.join(".pilot-home");
    fs::create_dir_all(&home).expect("CLI home");
    let executable = root.join("bin/codex");
    fs::create_dir_all(executable.parent().unwrap()).expect("CLI bin directory");
    fs::write(&executable, b"test executable placeholder").expect("CLI executable placeholder");
    PilotConfig {
        version: 1,
        enabled: false,
        exclusive: false,
        test_mode: false,
        workspaces: vec![PilotWorkspace {
            id: "repo_main".to_owned(),
            root: root.to_path_buf(),
            allowed_base_refs: vec!["main".to_owned()],
            editable_paths: vec![PathBuf::from("src")],
            tests: vec![PilotApprovedTest {
                id: "unit_tests".to_owned(),
                argv: vec!["cargo".to_owned(), "test".to_owned()],
                cwd: PathBuf::from("."),
                allowed_env_names: vec!["RUST_LOG".to_owned()],
            }],
            required_toolchains: vec!["rust".to_owned()],
            required_inputs: vec![PathBuf::from("src")],
            scope_id: "scope_default".to_owned(),
            budget_id: "budget_default".to_owned(),
            connection_profile_ids: vec!["cli_default".to_owned()],
        }],
        scopes: vec![PilotScope {
            id: "scope_default".to_owned(),
            allowed_operations: vec!["edit".to_owned()],
            allowed_tools: vec!["patch".to_owned()],
            network_policy: PilotNetworkPolicy::Denied,
        }],
        budgets: vec![PilotBudget {
            id: "budget_default".to_owned(),
            max_attempts: 3,
            max_tokens: 100_000,
            max_wall_time_seconds: 3_600,
            max_planning_attempts: 1,
            max_active_processes: 1,
            max_plan_nodes: 16,
            max_output_bytes: 1_000_000,
            max_artifact_bytes: 10_000_000,
            max_cost_usd: None,
        }],
        connection_profiles: vec![PilotConnectionProfile::NativeCli {
            id: "cli_default".to_owned(),
            installation_id: "codex".to_owned(),
            executable,
            version_policy: PilotCliVersionPolicy::Any,
            auth_mode: PilotCliAuthMode::Inherited,
            home,
            config_dir: None,
        }],
        test_barrier_dir: None,
    }
}

fn repository() -> tempfile::TempDir {
    let temp = tempfile::tempdir().expect("temporary directory");
    let root = temp.path().join("repo");
    fs::create_dir_all(root.join(".git/objects")).expect("repository objects");
    fs::create_dir_all(root.join(".git/refs")).expect("repository refs");
    fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").expect("repository HEAD");
    fs::create_dir_all(root.join("src")).expect("source directory");
    temp
}

fn repo_root(temp: &tempfile::TempDir) -> PathBuf {
    temp.path()
        .join("repo")
        .canonicalize()
        .expect("canonical root")
}

#[test]
fn network_allowlist_rejects_urls_with_credentials_without_echoing_them() {
    let temp = repository();
    let mut pilot = valid_pilot(&repo_root(&temp));
    for host in [
        "https://operator:fixture-secret@example.com",
        "example.com/path",
        "",
    ] {
        pilot.scopes[0].network_policy = PilotNetworkPolicy::Allowlist {
            hosts: vec![host.into()],
        };
        let errors = pilot.validate(&[]);
        assert!(has_code(&errors, PilotSetupErrorCode::InvalidNetworkPolicy));
        assert!(!serde_json::to_string(&errors)
            .unwrap()
            .contains("fixture-secret"));
    }
    pilot.scopes[0].network_policy = PilotNetworkPolicy::Allowlist {
        hosts: vec!["example.com".into(), "127.0.0.1".into(), "::1".into()],
    };
    assert!(pilot.validate(&[]).is_empty());
}

fn has_code(errors: &[PilotSetupError], expected: PilotSetupErrorCode) -> bool {
    errors.iter().any(|item| item.code == expected)
}

#[test]
fn config_defaults_to_no_pilot_and_versioned_schema_round_trips() {
    let config = AppConfig::default();
    assert!(config.orchestration.pilot.is_none());

    let temp = repository();
    let pilot = valid_pilot(&repo_root(&temp));
    let encoded = serde_json::to_vec(&pilot).expect("serialize pilot config");
    let decoded: PilotConfig = serde_json::from_slice(&encoded).expect("deserialize pilot config");
    assert_eq!(decoded, pilot);
    assert!(decoded.validate(&[]).is_empty());
}

#[test]
fn pilot_schema_denies_unknown_fields_at_top_level_and_nested_records() {
    let temp = repository();
    let pilot = valid_pilot(&repo_root(&temp));
    let mut value = serde_json::to_value(&pilot).expect("serialize pilot config");
    value
        .as_object_mut()
        .unwrap()
        .insert("unexpected".to_owned(), serde_json::Value::Bool(true));
    assert!(serde_json::from_value::<PilotConfig>(value).is_err());

    let mut value = serde_json::to_value(&pilot).expect("serialize pilot config");
    value["workspaces"][0]["tests"][0]["unexpected"] = serde_json::Value::Bool(true);
    assert!(serde_json::from_value::<PilotConfig>(value).is_err());
}

#[test]
fn missing_identity_paths_and_limits_become_sanitized_setup_errors() {
    let temp = repository();
    let pilot = valid_pilot(&repo_root(&temp));
    let mut value = serde_json::to_value(pilot).expect("serialize pilot config");
    let workspace = &mut value["workspaces"][0];
    workspace.as_object_mut().unwrap().remove("id");
    workspace.as_object_mut().unwrap().remove("root");
    value["budgets"][0]
        .as_object_mut()
        .unwrap()
        .remove("max_attempts");
    value["budgets"][0]
        .as_object_mut()
        .unwrap()
        .remove("max_tokens");
    value["budgets"][0]
        .as_object_mut()
        .unwrap()
        .remove("max_wall_time_seconds");
    let native_cli = value["connection_profiles"][0].as_object_mut().unwrap();
    native_cli.remove("id");
    native_cli.remove("executable");
    native_cli.remove("home");

    let decoded: PilotConfig =
        serde_json::from_value(value).expect("missing fields use restrictive defaults");
    let errors = decoded.validate(&[]);
    assert!(has_code(&errors, PilotSetupErrorCode::InvalidId));
    assert!(has_code(&errors, PilotSetupErrorCode::InvalidPath));
    assert!(has_code(&errors, PilotSetupErrorCode::InvalidBudget));

    let temp = repository();
    let mut api_value =
        serde_json::to_value(valid_pilot(&repo_root(&temp))).expect("serialize API-backed pilot");
    api_value["workspaces"][0]["connection_profile_ids"] = serde_json::json!(["api_default"]);
    api_value["connection_profiles"] = serde_json::json!([{
        "kind": "api",
        "id": "api_default"
    }]);
    let decoded: PilotConfig =
        serde_json::from_value(api_value).expect("missing provider ID uses a restrictive default");
    assert!(has_code(
        &decoded.validate(&[]),
        PilotSetupErrorCode::UnknownProviderProfile
    ));
}

#[test]
fn validation_rejects_unsupported_execution_and_invalid_references_without_echoing_values() {
    let temp = repository();
    let root = repo_root(&temp);
    let mut pilot = valid_pilot(&root);
    pilot.enabled = true;
    pilot.workspaces[0].budget_id = "missing_private_budget".to_owned();
    pilot.workspaces[0].tests[0].argv = vec!["secret-argument".to_owned()];

    let errors = pilot.validate(&[]);
    assert!(has_code(&errors, PilotSetupErrorCode::ExecutionUnsupported));
    assert!(has_code(&errors, PilotSetupErrorCode::MissingReference));
    let serialized = serde_json::to_string(&errors).expect("serialize sanitized errors");
    assert!(!serialized.contains("secret-argument"));
    assert!(!serialized.contains(root.to_str().unwrap()));
    assert!(!serialized.contains("missing_private_budget"));
}

#[test]
fn validation_enforces_version_and_strictly_positive_finite_budgets() {
    let temp = repository();
    let mut pilot = valid_pilot(&repo_root(&temp));
    pilot.version = 2;
    pilot.budgets[0].max_attempts = 0;
    pilot.budgets[0].max_cost_usd = Some(f64::INFINITY);

    let errors = pilot.validate(&[]);
    assert!(has_code(&errors, PilotSetupErrorCode::UnsupportedVersion));
    assert!(has_code(&errors, PilotSetupErrorCode::InvalidBudget));

    pilot.version = 1;
    pilot.budgets[0].max_attempts = 1;
    pilot.budgets[0].max_cost_usd = Some(0.000_001);
    assert!(!has_code(
        &pilot.validate(&[]),
        PilotSetupErrorCode::InvalidBudget
    ));
}

#[test]
fn validation_requires_canonical_repository_roots_and_blocks_symlink_escape() {
    let temp = repository();
    let root = repo_root(&temp);
    let mut pilot = valid_pilot(&root);
    pilot.workspaces[0].root = root.join("..").join("repo");
    assert!(has_code(
        &pilot.validate(&[]),
        PilotSetupErrorCode::InvalidPath
    ));

    pilot.workspaces[0].root = root.clone();
    let outside = temp.path().join("outside");
    fs::create_dir_all(&outside).expect("outside directory");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, root.join("src/escape")).expect("directory symlink");
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&outside, root.join("src/escape"))
        .expect("directory symlink");
    pilot.workspaces[0].editable_paths = vec![PathBuf::from("src/escape")];
    pilot.workspaces[0].tests[0].cwd = PathBuf::from("src/escape");
    assert!(has_code(
        &pilot.validate(&[]),
        PilotSetupErrorCode::PathEscapesWorkspace
    ));
}

#[test]
fn linked_worktree_roots_validate_through_git_commondir() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let common = temp.path().join("common.git");
    let private = common.join("worktrees/linked");
    let root = temp.path().join("linked-worktree");
    fs::create_dir_all(common.join("objects")).expect("common objects");
    fs::create_dir_all(common.join("refs")).expect("common refs");
    fs::create_dir_all(&private).expect("private worktree gitdir");
    fs::write(private.join("HEAD"), "ref: refs/heads/main\n").expect("worktree HEAD");
    fs::write(private.join("commondir"), "../..\n").expect("common git directory reference");
    fs::create_dir_all(&root).expect("worktree root");
    fs::write(
        root.join(".git"),
        format!("gitdir: {}\n", private.display()),
    )
    .expect("worktree .git file");
    fs::create_dir_all(root.join("src")).expect("worktree source directory");

    let pilot = valid_pilot(&root.canonicalize().expect("canonical worktree root"));
    assert!(pilot.validate(&[]).is_empty());
}

#[test]
fn test_barriers_require_test_mode() {
    let temp = repository();
    let mut pilot = valid_pilot(&repo_root(&temp));
    pilot.test_barrier_dir = Some(repo_root(&temp));
    let code = PilotSetupErrorCode::TestBarrierRequiresTestMode;
    assert!(has_code(&pilot.validate(&[]), code));
    pilot.test_mode = true;
    assert!(!has_code(&pilot.validate(&[]), code));
}

#[test]
fn fake_connections_require_test_mode_and_api_connections_reference_provider_profiles() {
    let temp = repository();
    let mut pilot = valid_pilot(&repo_root(&temp));
    pilot.connection_profiles = vec![PilotConnectionProfile::Fake {
        id: "fake_test".to_owned(),
        probe: None,
    }];
    pilot.workspaces[0].connection_profile_ids = vec!["fake_test".to_owned()];
    assert!(has_code(
        &pilot.validate(&[]),
        PilotSetupErrorCode::FakeRequiresTestMode
    ));
    pilot.test_mode = true;
    assert!(!has_code(
        &pilot.validate(&[]),
        PilotSetupErrorCode::FakeRequiresTestMode
    ));

    pilot.connection_profiles = vec![PilotConnectionProfile::Api {
        id: "api_default".to_owned(),
        provider_profile_id: "provider_default".to_owned(),
    }];
    pilot.workspaces[0].connection_profile_ids = vec!["api_default".to_owned()];
    assert!(has_code(
        &pilot.validate(&[]),
        PilotSetupErrorCode::UnknownProviderProfile
    ));
    let profiles = [ProviderProfile {
        id: "provider_default".to_owned(),
        name: "Primary".to_owned(),
        provider_kind: Provider::OpenAI,
        auth_method: AuthMethod::ApiKey,
        default_model: "model".to_owned(),
        base_url: None,
    }];
    assert!(pilot.validate(&profiles).is_empty());
}

#[test]
fn fake_probe_config_is_optional_backward_compatible_and_validated() {
    let legacy: PilotConnectionProfile = serde_json::from_value(serde_json::json!({
        "kind": "fake",
        "id": "legacy_fake"
    }))
    .expect("old fake profile JSON remains valid");
    assert!(matches!(
        legacy,
        PilotConnectionProfile::Fake { probe: None, .. }
    ));

    let temp = repository();
    let root = repo_root(&temp);
    let mut pilot = valid_pilot(&root);
    let config_dir = root.join(".fake-config");
    fs::create_dir_all(&config_dir).expect("fake config directory");
    pilot.test_mode = true;
    pilot.connection_profiles = vec![PilotConnectionProfile::Fake {
        id: "fake_test".to_owned(),
        probe: Some(super::FakeProbeConfig {
            executable: root.join("bin/codex"),
            home: root.join(".pilot-home"),
            config_dir: config_dir.clone(),
            path: vec![root.join("bin")],
            account_id: "fixture_account".to_owned(),
            keychain_scope: "fixture_keychain".to_owned(),
            version: "1".to_owned(),
            allowed_classes: vec![
                super::ProbeClass::Metadata,
                super::ProbeClass::Protocol,
                super::ProbeClass::Auth,
                super::ProbeClass::Inference,
                super::ProbeClass::Tool,
                super::ProbeClass::Lifecycle,
            ],
            timeout_ms: 5_000,
            max_output_bytes: 16_384,
            freshness_seconds: 300,
            setup_budget_id: "budget_default".to_owned(),
        }),
    }];
    pilot.workspaces[0].connection_profile_ids = vec!["fake_test".to_owned()];
    assert!(pilot.validate(&[]).is_empty());

    let mut invalid = pilot.clone();
    let PilotConnectionProfile::Fake {
        probe: Some(probe), ..
    } = &mut invalid.connection_profiles[0]
    else {
        unreachable!();
    };
    probe.version = "2".to_owned();
    probe.account_id = "private-sentinel=secret".to_owned();
    probe.allowed_classes.push(super::ProbeClass::Tool);
    probe.timeout_ms = 30_001;
    probe.setup_budget_id = "missing_budget".to_owned();
    probe.config_dir = root.join("missing");
    let errors = invalid.validate(&[]);
    assert!(has_code(
        &errors,
        PilotSetupErrorCode::InvalidConnectionProfile
    ));
    assert!(has_code(&errors, PilotSetupErrorCode::MissingReference));
    let safe_errors = serde_json::to_string(&errors).unwrap();
    assert!(!safe_errors.contains("private-sentinel"));
    assert!(!safe_errors.contains("secret"));

    let encoded = serde_json::to_value(&pilot.connection_profiles[0]).unwrap();
    assert!(serde_json::from_value::<PilotConnectionProfile>(encoded.clone()).is_ok());
    let mut unknown = encoded;
    unknown["probe"]["environment"] = serde_json::json!({"TOKEN":"fixture"});
    assert!(serde_json::from_value::<PilotConnectionProfile>(unknown).is_err());
}

#[test]
fn workspace_paths_and_test_environment_allowlist_are_strict() {
    let temp = repository();
    let mut pilot = valid_pilot(&repo_root(&temp));
    pilot.workspaces[0].editable_paths = vec![PathBuf::from("../outside")];
    pilot.workspaces[0].tests[0].allowed_env_names = vec!["BAD=NAME".to_owned()];
    pilot.workspaces[0].tests[0].argv = vec!["bad\0arg".to_owned()];
    let errors = pilot.validate(&[]);
    assert!(has_code(&errors, PilotSetupErrorCode::InvalidPath));
    assert!(has_code(
        &errors,
        PilotSetupErrorCode::InvalidEnvironmentName
    ));
    assert!(has_code(
        &errors,
        PilotSetupErrorCode::InvalidArgumentVector
    ));
}

#[test]
fn validation_rejects_dangling_symlinks_and_unbound_cli_paths() {
    let temp = repository();
    let root = repo_root(&temp);
    let mut pilot = valid_pilot(&root);
    let dangling_target = temp.path().join("outside-missing");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&dangling_target, root.join("src/dangling"))
        .expect("dangling symlink");
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(&dangling_target, root.join("src/dangling"))
        .expect("dangling symlink");
    pilot.workspaces[0].editable_paths = vec![PathBuf::from("src/dangling")];
    let mut errors = pilot.validate(&[]);
    assert!(has_code(&errors, PilotSetupErrorCode::PathNotFound));

    pilot.workspaces[0].editable_paths.clear();
    if let PilotConnectionProfile::NativeCli {
        executable, home, ..
    } = &mut pilot.connection_profiles[0]
    {
        *executable = root.join("missing-executable");
        *home = root.join("missing-home");
    }
    errors = pilot.validate(&[]);
    assert!(has_code(&errors, PilotSetupErrorCode::PathNotFound));
}

#[test]
fn all_execution_resource_limits_are_required_and_bounded() {
    let temp = repository();
    let pilot = valid_pilot(&repo_root(&temp));
    for field in [
        "max_planning_attempts",
        "max_active_processes",
        "max_plan_nodes",
        "max_output_bytes",
        "max_artifact_bytes",
    ] {
        let mut encoded = serde_json::to_value(&pilot).unwrap();
        encoded["budgets"][0].as_object_mut().unwrap().remove(field);
        let parsed: PilotConfig = serde_json::from_value(encoded).unwrap();
        assert!(
            has_code(&parsed.validate(&[]), PilotSetupErrorCode::InvalidBudget),
            "{field}"
        );
    }
    let mut pilot = pilot;
    pilot.budgets[0].max_wall_time_seconds = u64::MAX;
    assert!(has_code(
        &pilot.validate(&[]),
        PilotSetupErrorCode::InvalidBudget
    ));
}
