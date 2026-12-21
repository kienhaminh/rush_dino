use super::*;

fn asset(name: &str, url: &str, digest: Option<&str>) -> ReleaseAsset {
    ReleaseAsset {
        name: name.into(),
        browser_download_url: url.into(),
        digest: digest.map(str::to_owned),
    }
}

fn release(
    version: &str,
    prerelease: bool,
    draft: bool,
    mut assets: Vec<ReleaseAsset>,
) -> ReleaseMetadata {
    if assets.is_empty() {
        assets.push(asset(
            &platform_asset_name(),
            "https://github.com/fixture",
            None,
        ));
    }
    ReleaseMetadata {
        tag_name: format!("v{version}"),
        prerelease,
        draft,
        assets,
    }
}

#[test]
fn selects_only_the_exact_platform_executable_asset() {
    let wanted = platform_asset_name();
    let assets = vec![
        asset("rushdino-linux-x86_64.sha256", "https://github.com/a", None),
        asset("rushdino-linux-aarch64", "https://github.com/b", None),
        asset(&wanted, "https://github.com/c", None),
        asset(&format!("{wanted}.sha256"), "https://github.com/d", None),
        asset(&format!("{wanted}.tar.gz"), "https://github.com/e", None),
    ];
    assert_eq!(select_binary(&assets).unwrap().name, wanted);
}

#[test]
fn chooses_highest_stable_non_draft_release_and_skips_invalid_tags() {
    let releases = vec![
        release("9.0.0-rc.1", false, false, vec![]),
        release("8.0.0", true, false, vec![]),
        release("7.0.0", false, true, vec![]),
        release("nonsense", false, false, vec![]),
        release("1.2.4", false, false, vec![]),
        release("1.2.3", false, false, vec![]),
    ];
    assert_eq!(select_latest_stable(&releases).unwrap().tag_name, "v1.2.4");
}

#[test]
fn checksum_file_requires_a_sha256_and_exact_asset_filename() {
    let hash = "a".repeat(64);
    assert_eq!(
        parse_checksum(
            &format!("{hash}  rushdino-linux-x86_64\n"),
            "rushdino-linux-x86_64"
        )
        .unwrap(),
        hash
    );
    assert!(parse_checksum(&format!("{hash}  other\n"), "rushdino-linux-x86_64").is_err());
    assert!(parse_checksum("not a checksum", "rushdino-linux-x86_64").is_err());
}

#[test]
fn release_asset_urls_are_bound_to_repo_tag_and_exact_name() {
    let exact =
        "https://github.com/kienhaminh/rush_dino/releases/download/v1.2.3/rushdino-linux-x86_64";
    assert!(github_release_url(exact, "v1.2.3", "rushdino-linux-x86_64").is_ok());
    assert!(github_release_url(
        "https://github.com/other/repo/releases/download/v1.2.3/rushdino-linux-x86_64",
        "v1.2.3",
        "rushdino-linux-x86_64"
    )
    .is_err());
    assert!(github_release_url(
        "https://github.com/kienhaminh/rush_dino/releases/download/v1.2.3/other",
        "v1.2.3",
        "rushdino-linux-x86_64"
    )
    .is_err());
}

#[test]
fn verify_staged_detects_changed_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("binary");
    std::fs::write(&path, b"trusted bytes").unwrap();
    let staged = StagedUpdate {
        version: "1.2.3".into(),
        path: path.clone(),
        sha256: hex::encode(Sha256::digest(b"trusted bytes")),
    };
    verify_staged(&staged).unwrap();
    std::fs::write(&path, b"changed bytes").unwrap();
    assert!(verify_staged(&staged).is_err());
}

async fn serve_response(body: &'static [u8], declared_length: usize) -> Url {
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = [0; 1024];
        let _ = socket.readable().await;
        let _ = socket.try_read(&mut request);
        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {declared_length}\r\nConnection: close\r\n\r\n"
        );
        let _ = socket.write_all(headers.as_bytes()).await;
        let _ = socket.write_all(body).await;
        let _ = socket.shutdown().await;
    });
    Url::parse(&format!("http://{address}/asset")).unwrap()
}

#[tokio::test]
async fn download_rejects_checksum_mismatch_without_accepting_the_file() {
    let body = b"wrong bytes";
    let url = serve_response(body, body.len()).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stage");
    let client = reqwest::Client::new();
    let expected = hex::encode(Sha256::digest(b"expected bytes"));
    assert!(download_and_stage(&client, &url, &path, 1024, &expected)
        .await
        .is_err());
    assert!(!path.exists(), "failed download left a staging file");
}

#[tokio::test]
async fn interrupted_download_is_rejected() {
    let body = b"short";
    let url = serve_response(body, body.len() + 10).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stage");
    let client = reqwest::Client::new();
    assert!(
        download_and_stage(&client, &url, &path, 1024, &"a".repeat(64))
            .await
            .is_err()
    );
    assert!(!path.exists(), "failed download left a staging file");
}

#[test]
fn operator_selection_picks_beta_or_exact_published_releases_only() {
    let releases = vec![
        release("2.0.0-beta.3", true, true, vec![]),
        release("2.0.0-beta.2", true, false, vec![]),
        release("2.0.0-rc.1", true, false, vec![]),
        release("1.5.0", false, false, vec![]),
        release("1.4.0", false, true, vec![]),
    ];
    let pick = |selector| select_release(&releases, &selector).map(|r| r.tag_name.clone());
    assert_eq!(pick(ReleaseSelector::Beta).unwrap(), "v2.0.0-beta.2");
    assert_eq!(pick(ReleaseSelector::Stable).unwrap(), "v1.5.0");
    assert_eq!(
        pick(ReleaseSelector::Exact("1.5.0".into())).unwrap(),
        "v1.5.0"
    );
    assert_eq!(
        pick(ReleaseSelector::Exact("v2.0.0-rc.1".into())).unwrap(),
        "v2.0.0-rc.1"
    );
    assert!(
        pick(ReleaseSelector::Exact("1.4.0".into())).is_err(),
        "drafts are not installable"
    );
    assert!(pick(ReleaseSelector::Exact("9.9.9".into())).is_err());
}

#[test]
fn staging_a_release_removes_superseded_staged_binaries_only() {
    let home = tempfile::tempdir().unwrap();
    let updates = directory(home.path()).unwrap();
    let old = staged_binary_path(home.path(), "1.0.0");
    let keep = staged_binary_path(home.path(), "1.1.0");
    for path in [&old, &keep] {
        std::fs::write(path, b"bin").unwrap();
    }
    for name in ["rushdino-previous", "rollback.db", "pending.json"] {
        std::fs::write(updates.join(name), b"x").unwrap();
    }
    remove_other_staged_binaries(&updates, &keep);
    assert!(!old.exists());
    assert!(keep.exists());
    for name in ["rushdino-previous", "rollback.db", "pending.json"] {
        assert!(updates.join(name).exists(), "{name} must be kept");
    }
}

#[test]
fn reads_legacy_staged_json_and_migrates_to_pending_json() {
    let home = tempfile::tempdir().unwrap();
    let updates = directory(home.path()).unwrap();
    let binary = staged_binary_path(home.path(), "2.0.0");
    std::fs::write(&binary, b"bin").unwrap();
    let record = StagedUpdate {
        version: "2.0.0".into(),
        path: binary,
        sha256: "00".repeat(32),
    };
    let legacy = updates.join("staged.json");
    let pending = updates.join("pending.json");
    std::fs::write(&legacy, serde_json::to_vec(&record).unwrap()).unwrap();

    assert_eq!(staged_update(home.path()).as_ref(), Some(&record));

    persist_staged(home.path(), &record).unwrap();
    assert!(pending.is_file());
    assert!(!legacy.exists());
    assert_eq!(staged_update(home.path()).as_ref(), Some(&record));

    remove_pending(home.path());
    assert!(!pending.exists());
    assert!(!legacy.exists());
}

#[tokio::test]
async fn releases_cache_uses_etag_and_handles_304_not_modified() {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let requests = Arc::new(AtomicUsize::new(0));
    let seen_if_none_match = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));

    let requests_bg = requests.clone();
    let headers_bg = seen_if_none_match.clone();
    let server = tokio::spawn(async move {
        for call in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            requests_bg.fetch_add(1, Ordering::SeqCst);
            if let Some(line) = req
                .lines()
                .find(|line| line.to_ascii_lowercase().starts_with("if-none-match:"))
            {
                headers_bg.lock().unwrap().push(line.to_owned());
            }
            let payload = if call == 0 {
                let body =
                    r#"[{"tag_name":"v1.0.0","prerelease":false,"draft":false,"assets":[]}]"#;
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nETag: \"rel-etag-1\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
            } else {
                "HTTP/1.1 304 Not Modified\r\nETag: \"rel-etag-1\"\r\nConnection: close\r\n\r\n"
                    .to_owned()
            };
            let _ = socket.write_all(payload.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });

    let home = tempfile::tempdir().unwrap();
    let client = reqwest::Client::new();
    let url = format!("http://{addr}/releases");

    let first = get_releases_cached(&client, home.path(), &url)
        .await
        .unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].tag_name, "v1.0.0");

    let second = get_releases_cached(&client, home.path(), &url)
        .await
        .unwrap();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].tag_name, "v1.0.0");

    server.await.unwrap();
    assert_eq!(requests.load(Ordering::SeqCst), 2);
    let captured = seen_if_none_match.lock().unwrap();
    assert_eq!(captured.len(), 1);
    assert!(captured[0].contains("\"rel-etag-1\""), "{captured:?}");
}

#[test]
fn settings_and_status_snapshot_read_receipts_and_keep_0600_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    assert_eq!(read_settings(home).unwrap(), UpdateSettings::default());

    let settings = UpdateSettings {
        mode: Some(UpdateMode::Download),
        held_version: Some("1.4.2".to_owned()),
        ..Default::default()
    };
    write_settings(home, &settings).unwrap();
    assert_eq!(read_settings(home).unwrap(), settings);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(settings_path(home))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
    }

    let staged = StagedUpdate {
        version: "1.5.0".to_owned(),
        path: staged_binary_path(home, "1.5.0"),
        sha256: "aa".repeat(32),
    };
    std::fs::write(&staged.path, b"candidate").unwrap();
    persist_staged(home, &staged).unwrap();
    write_json_atomic(
        &home.join("updates/check.json"),
        &serde_json::json!({ "at": "2026-12-02T10:00:00Z", "error": null }),
    )
    .unwrap();
    write_json_atomic(
        &home.join("updates/last-update.json"),
        &serde_json::json!({ "version": "1.4.2", "status": "active", "at": "2026-12-01T10:00:00Z" }),
    )
    .unwrap();
    write_json_atomic(
        &home.join("updates/failure.json"),
        &serde_json::json!({ "version": "1.5.0", "message": "health check failed", "at": "2026-12-02T10:05:00Z" }),
    )
    .unwrap();
    write_json_atomic(
        &home.join("updates/installing.json"),
        &serde_json::json!({ "version": "1.5.0", "phase": "validating" }),
    )
    .unwrap();
    std::fs::write(home.join("updates/apply-request"), b"requested\n").unwrap();

    let snapshot = read_status_snapshot(home, true, true).unwrap();
    assert_eq!(snapshot.mode, Some(UpdateMode::Download));
    assert_eq!(snapshot.effective_mode, UpdateMode::Download);
    assert_eq!(snapshot.held_version.as_deref(), Some("1.4.2"));
    assert_eq!(snapshot.staged, Some(staged));
    assert_eq!(
        snapshot.last_check.as_ref().map(|c| c.at.as_str()),
        Some("2026-12-02T10:00:00Z")
    );
    assert_eq!(
        snapshot.last_update.as_ref().map(|u| u.version.as_str()),
        Some("1.4.2")
    );
    assert_eq!(
        snapshot.failure.as_ref().map(|f| f.message.as_str()),
        Some("health check failed")
    );
    assert_eq!(
        snapshot.interrupted_install,
        Some(InterruptedInstallInfo {
            version: "1.5.0".to_owned(),
            phase: "validating".to_owned(),
        })
    );
    assert!(snapshot.apply_requested);
}

#[tokio::test]
async fn manifest_signing_verifies_pinned_and_rotated_keys_and_rejects_downgrades() {
    use base64::Engine as _;
    use ed25519_dalek::{Signer as _, SigningKey};

    let primary_sk = SigningKey::from_bytes(&[7u8; 32]);
    let rotated_sk = SigningKey::from_bytes(&[9u8; 32]);
    let rogue_sk = SigningKey::from_bytes(&[13u8; 32]);
    let primary_b64: &'static str = Box::leak(
        base64::engine::general_purpose::STANDARD
            .encode(primary_sk.verifying_key().to_bytes())
            .into_boxed_str(),
    );
    let rotated_b64: &'static str = Box::leak(
        base64::engine::general_purpose::STANDARD
            .encode(rotated_sk.verifying_key().to_bytes())
            .into_boxed_str(),
    );
    let trusted = [
        TrustedSigningKey {
            id: "2026-12",
            public_key_b64: primary_b64,
        },
        TrustedSigningKey {
            id: "2027-06",
            public_key_b64: rotated_b64,
        },
    ];

    let target_name = platform_asset_name();
    let expected_hash = "ab".repeat(32);
    let other_hash = "cd".repeat(32);
    let manifest = format!("{other_hash}  other-artifact\n{expected_hash}  {target_name}\n");

    let sig_json = |key_id: &str, sk: &SigningKey, msg: &[u8]| {
        let sig = sk.sign(msg);
        serde_json::to_vec(&ManifestSignature {
            key_id: key_id.to_owned(),
            signature: base64::engine::general_purpose::STANDARD.encode(sig.to_bytes()),
        })
        .unwrap()
    };

    // Valid primary key succeeds.
    let ok_sig = sig_json("2026-12", &primary_sk, manifest.as_bytes());
    assert_eq!(
        verify_and_extract_manifest_hash(manifest.as_bytes(), &ok_sig, &trusted, &target_name)
            .unwrap(),
        expected_hash
    );

    // Rotated secondary key also succeeds.
    let rot_sig = sig_json("2027-06", &rotated_sk, manifest.as_bytes());
    assert_eq!(
        verify_and_extract_manifest_hash(manifest.as_bytes(), &rot_sig, &trusted, &target_name)
            .unwrap(),
        expected_hash
    );

    // Wrong private key fails.
    let wrong_sig = sig_json("2026-12", &rogue_sk, manifest.as_bytes());
    assert!(verify_manifest_signature(manifest.as_bytes(), &wrong_sig, &trusted).is_err());

    // Tampered manifest fails.
    let tampered = format!(
        "{other_hash}  other-artifact\n{}  {target_name}\n",
        "ef".repeat(32)
    );
    assert!(verify_manifest_signature(tampered.as_bytes(), &ok_sig, &trusted).is_err());

    // Unknown key id fails.
    let unknown_key_sig = sig_json("unknown-key", &primary_sk, manifest.as_bytes());
    assert!(verify_manifest_signature(manifest.as_bytes(), &unknown_key_sig, &trusted).is_err());

    // Empty trusted keys rejects a signed manifest rather than ignoring it.
    assert!(verify_manifest_signature(manifest.as_bytes(), &ok_sig, &[]).is_err());

    // Pinned keys reject unsigned legacy-only release metadata without falling back.
    let legacy_release = release(
        "1.9.0",
        false,
        false,
        vec![asset(
            &target_name,
            "https://github.com/kienhaminh/rush_dino/releases/download/v1.9.0/bin",
            Some(&format!("sha256:{expected_hash}")),
        )],
    );
    let client = reqwest::Client::new();
    let err = expected_asset_hash_with_keys(
        &client,
        &legacy_release,
        &legacy_release.assets[0],
        &trusted,
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(err.contains("SHA256SUMS"), "{err}");
}

#[test]
fn activation_timeout_defaults_to_90s_and_clamps_to_safe_bounds() {
    assert_eq!(
        UpdateSettings::default().activation_timeout(),
        std::time::Duration::from_secs(DEFAULT_ACTIVATION_TIMEOUT_SECS)
    );
    assert_eq!(
        UpdateSettings {
            activation_timeout_secs: Some(5),
            ..Default::default()
        }
        .activation_timeout(),
        std::time::Duration::from_secs(MIN_ACTIVATION_TIMEOUT_SECS)
    );
    assert_eq!(
        UpdateSettings {
            activation_timeout_secs: Some(9_999),
            ..Default::default()
        }
        .activation_timeout(),
        std::time::Duration::from_secs(MAX_ACTIVATION_TIMEOUT_SECS)
    );
    let parsed: UpdateSettings = serde_json::from_str(r#"{"activationTimeoutSecs":150}"#).unwrap();
    assert_eq!(
        parsed.activation_timeout(),
        std::time::Duration::from_secs(150)
    );
}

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
    ensure_version_direction("1.2.3", "v1.2.4", ReleaseAction::Upgrade).unwrap();
    ensure_version_direction("1.2.3", "v1.2.2", ReleaseAction::Downgrade).unwrap();
}

#[test]
fn load_skipped_versions_reads_stored_list_or_empty_default() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(load_skipped_versions(tmp.path()).is_empty());

    // Legacy root file still readable as fallback.
    std::fs::write(tmp.path().join("skipped_versions.json"), r#"["0.1.0"]"#).unwrap();
    assert_eq!(load_skipped_versions(tmp.path()), vec!["0.1.0"]);

    // New location under updates/ takes precedence.
    directory(tmp.path()).unwrap();
    std::fs::write(skipped_versions_path(tmp.path()), r#"["0.2.0","0.3.0"]"#).unwrap();
    assert_eq!(load_skipped_versions(tmp.path()), vec!["0.2.0", "0.3.0"]);
}
