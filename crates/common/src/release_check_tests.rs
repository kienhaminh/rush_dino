use self_update::update::ReleaseAsset;

use super::*;

/// Build a fake [`Release`] whose asset name matches the current platform.
fn release(tag: &str) -> Release {
    let asset_name = platform_asset_identifier();
    Release {
        name: tag.to_string(),
        version: tag.trim_start_matches('v').to_string(),
        date: "2026-03-15T00:00:00Z".to_string(),
        body: None,
        assets: vec![ReleaseAsset {
            name: asset_name.clone(),
            download_url: format!("https://example.com/{asset_name}"),
        }],
    }
}

/// Build a fake [`Release`] with a custom release body.
fn release_with_body(tag: &str, body: &str) -> Release {
    let mut r = release(tag);
    r.body = Some(body.to_string());
    r
}

// --- normalize_version_tag ---

// --- is_critical_release ---

// --- resolve_latest_stable ---

// --- resolve_latest_beta ---

#[test]
fn latest_beta_selection_chooses_highest_prerelease() {
    let releases = vec![
        release("v1.2.3-beta.1"),
        release("v1.2.3-beta.2"),
        release("v1.2.3"),
    ];

    let resolved = resolve_latest_beta(&releases).expect("beta release should resolve");
    assert_eq!(resolved.tag, "v1.2.3-beta.2");
    assert_eq!(resolved.channel, ReleaseChannel::Beta);
}

// --- resolve_exact_release ---

// --- ensure_version_direction ---

#[test]
fn version_direction_rejects_targets_on_the_wrong_side() {
    for (target, action) in [
        ("v1.2.3", ReleaseAction::Downgrade),
        ("v1.2.4", ReleaseAction::Downgrade),
        ("v1.2.2", ReleaseAction::Upgrade),
    ] {
        let err = ensure_version_direction("1.2.3", target, action)
            .expect_err("wrong-direction target should fail");
        assert!(err.to_string().contains("older"), "{target}: {err}");
    }
}
// --- skip persistence ---

#[test]
fn skip_persistence_roundtrips() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();

    assert!(load_skipped_versions(home).is_empty());

    add_skipped_version(home, "0.2.0").unwrap();
    add_skipped_version(home, "v0.3.0").unwrap();
    add_skipped_version(home, "0.2.0").unwrap(); // duplicate

    let skipped = load_skipped_versions(home);
    assert_eq!(skipped, vec!["0.2.0", "0.3.0"]);
}

// --- is_critical_release via release body ---

#[test]
fn resolve_latest_stable_carries_critical_body() {
    let releases = vec![release_with_body(
        "v1.2.3",
        "## Changes\n[CRITICAL] CVE-2026-001 fix",
    )];
    let resolved = resolve_latest_stable(&releases).unwrap();
    let body = resolved.release.body.as_deref().unwrap();
    assert!(is_critical_release(body));
}

#[test]
fn latest_stable_excludes_every_semver_prerelease_and_ignores_invalid_versions() {
    let releases = vec![
        release("v9.0.0-rc.1"),
        release("v8.0.0-alpha.1"),
        release("not-a-version"),
        release("v2.3.4"),
    ];

    assert_eq!(resolve_latest_stable(&releases).unwrap().tag, "v2.3.4");
}

#[test]
fn malformed_release_versions_do_not_panic_during_comparison() {
    let releases = vec![release("broken"), release("v1.2.3")];
    assert_eq!(resolve_latest_stable(&releases).unwrap().tag, "v1.2.3");
}
