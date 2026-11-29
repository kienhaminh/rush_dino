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
    assert_eq!(pick(ReleaseSelector::Exact("1.5.0".into())).unwrap(), "v1.5.0");
    assert_eq!(pick(ReleaseSelector::Exact("v2.0.0-rc.1".into())).unwrap(), "v2.0.0-rc.1");
    assert!(pick(ReleaseSelector::Exact("1.4.0".into())).is_err(), "drafts are not installable");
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
    for name in ["rushdino-previous", "rollback.db", "staged.json"] {
        std::fs::write(updates.join(name), b"x").unwrap();
    }
    remove_other_staged_binaries(&updates, &keep);
    assert!(!old.exists());
    assert!(keep.exists());
    for name in ["rushdino-previous", "rollback.db", "staged.json"] {
        assert!(updates.join(name).exists(), "{name} must be kept");
    }
}
