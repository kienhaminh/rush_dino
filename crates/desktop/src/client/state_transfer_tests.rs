use base64::engine::general_purpose::STANDARD;
use serde_json::json;

use super::*;

fn health(format: Option<u32>, schema: Option<i64>, version: &str) -> TransferHealth {
    TransferHealth {
        version: Some(version.to_owned()),
        schema_version: schema,
        state_format: format,
        state_fast_move: false,
    }
}

fn cli(id: &str, auth_state: &str) -> CliProviderStatus {
    serde_json::from_value(json!({
        "id": id,
        "name": id,
        "binary": id,
        "installed": auth_state != "not_installed",
        "authState": auth_state,
        "loginCommand": format!("{id} login"),
        "observedAt": "2026-12-10T00:00:00Z",
    }))
    .expect("cli status")
}

#[test]
fn a_target_on_the_same_or_newer_schema_takes_the_bundle() {
    let source = health(Some(1), Some(20261210), "0.2.0");
    assert_eq!(check_versions(&source, &source, "Mac", "Railway"), Ok(()));
    let newer = health(Some(1), Some(20261211), "0.2.1");
    assert_eq!(check_versions(&source, &newer, "Mac", "Railway"), Ok(()));
}

#[test]
fn an_older_target_is_refused_before_anything_moves() {
    let source = health(Some(1), Some(20261211), "0.2.1");
    let target = health(Some(1), Some(20261210), "0.2.0");
    let error = check_versions(&source, &target, "Mac", "Railway").unwrap_err();
    assert_eq!(
        error,
        "Railway runs an older RushDino than Mac (v0.2.0, Mac runs v0.2.1). Update Railway, \
         then try again."
    );
}

#[test]
fn a_server_without_state_moves_or_another_format_is_refused() {
    let current = health(Some(1), Some(1), "0.2.0");
    let old = health(None, None, "0.1.9");
    assert!(
        check_versions(&current, &old, "Mac", "Railway")
            .unwrap_err()
            .starts_with("Railway runs a RushDino that can't move data")
    );
    assert!(
        check_versions(&old, &current, "Mac", "Railway")
            .unwrap_err()
            .starts_with("Mac runs a RushDino that can't move data")
    );
    let other = health(Some(2), Some(1), "0.3.0");
    assert!(
        check_versions(&current, &other, "Mac", "Railway")
            .unwrap_err()
            .contains("pack data differently")
    );
}

#[test]
fn a_new_key_is_32_random_bytes_in_base64() {
    let key = new_key();
    assert_eq!(STANDARD.decode(&key).expect("base64").len(), 32);
    assert_ne!(key, new_key());
}

#[test]
fn cli_differences_are_informational_and_do_not_require_installation() {
    let source = [
        cli("codex", "ready"),
        cli("claude", "ready"),
        cli("agy", "ready"),
        cli("opencode", "needs_login"),
    ];
    let target = [
        cli("codex", "needs_login"),
        cli("claude", "needs_login"),
        cli("agy", "not_installed"),
        cli("opencode", "not_installed"),
    ];
    assert_eq!(
        cli_notes(&source, &target, "Railway"),
        vec![
            "Not installed on Railway — agy.".to_owned(),
            "Not signed in on Railway — codex and claude.".to_owned(),
        ]
    );
    let ready = [cli("codex", "ready"), cli("claude", "ready")];
    assert!(cli_notes(&ready, &ready, "Railway").is_empty());
}

#[test]
fn names_join_like_a_sentence() {
    let names = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(join_names(&names(&["codex"])), "codex");
    assert_eq!(join_names(&names(&["codex", "claude"])), "codex and claude");
    assert_eq!(
        join_names(&names(&["codex", "claude", "agy"])),
        "codex, claude and agy"
    );
}

#[test]
fn the_server_status_and_linked_spaces_read_as_the_server_writes_them() {
    let status: TransferStatus = serde_json::from_value(json!({
        "format": 1,
        "schemaVersion": 20261210,
        "pending": false,
        "handOver": {
            "state": "moved",
            "since": "2026-12-10T08:00:00Z",
            "target": "Railway",
            "telegram": ["main"],
            "routines": [],
            "triggers": [],
            "dreamingScheduled": true
        },
        "lastResult": {
            "ok": true,
            "at": "2026-12-10T08:01:00Z",
            "kind": "import",
            "backup": "state-transfer/backups/x",
            "manifest": {
                "appVersion": "0.2.0",
                "schemaVersion": 20261210,
                "serverName": "Mac",
                "createdAt": "2026-12-10T08:00:30Z",
                "secrets": true,
                "traces": false,
                "handOver": true,
                "files": 12,
                "fileBytes": 2048,
                "databaseBytes": 4096,
                "counts": { "bots": 3, "conversations": 9 }
            },
            "notes": ["Telegram is on."],
            "error": null
        }
    }))
    .expect("status");
    let hand_over = status.hand_over.expect("hand-over");
    assert_eq!(hand_over.state, HandOverState::Moved);
    assert_eq!(hand_over.target.as_deref(), Some("Railway"));
    let result = status.last_result.expect("last result");
    let manifest = result.manifest.expect("manifest");
    assert_eq!(manifest.counts["bots"], 3);
    assert!(manifest.hand_over);

    let spaces: Vec<LinkedSpace> = serde_json::from_value(json!([{
        "id": "sp_1",
        "name": "app",
        "path": "/Users/me/Code/app",
        "exists": true,
        "remote": "git@github.com:me/app.git",
        "branch": "main",
        "dirty": true,
        "files": 40,
        "bytes": 1200,
        "suggested": "clone"
    }]))
    .expect("spaces");
    assert_eq!(spaces[0].suggested, LinkedMode::Clone);
    assert!(spaces[0].dirty);
}

#[test]
fn modes_are_sent_as_the_server_reads_them() {
    let linked: BTreeMap<String, LinkedMode> = [
        ("a".to_owned(), LinkedMode::Clone),
        ("b".to_owned(), LinkedMode::Copy),
        ("c".to_owned(), LinkedMode::Leave),
    ]
    .into();
    assert_eq!(
        serde_json::to_value(linked).expect("json"),
        json!({ "a": "clone", "b": "copy", "c": "leave" })
    );
}

#[test]
fn old_servers_default_to_full_legacy_moves_and_only_common_paths_are_disclosed() {
    let legacy: TransferHealth = serde_json::from_value(json!({"state_format":1})).unwrap();
    assert!(!legacy.state_fast_move);
    let shared = "A".repeat(43);
    assert_eq!(
        common_files(
            vec![shared.clone(), "B".repeat(43)],
            vec!["C".repeat(43), shared.clone()]
        ),
        vec![shared]
    );
}
