use super::*;
use futures::stream;

fn metadata(tag: &str, digest: &str, url: &str) -> Release {
    serde_json::from_value(serde_json::json!({"tag_name": tag, "draft": false, "prerelease": false, "assets": [{"name": "app.zip", "browser_download_url": url, "digest": digest, "size": 3}]})).unwrap()
}

#[test]
fn selects_only_newer_stable_release_with_trusted_metadata() {
    let url = format!("{RELEASE_BASE}/desktop-v1.2.3/app.zip");
    let digest = format!("sha256:{}", "aa".repeat(32));
    let select = |r| select_release(vec![r], "1.0.0", &["app.zip"], ".zip");
    assert_eq!(
        select(metadata("desktop-v1.2.3", &digest, &url))
            .unwrap()
            .unwrap()
            .version,
        "1.2.3"
    );
    assert!(
        select(metadata("desktop-v1.0.0", &digest, &url))
            .unwrap()
            .is_none()
    );
    assert!(
        select(metadata("desktop-v1.0.0+build", &digest, &url))
            .unwrap()
            .is_none()
    );
    let mut prerelease = metadata("desktop-v1.2.3", &digest, &url);
    prerelease.prerelease = true;
    assert!(select(prerelease).unwrap().is_none());
    assert!(
        select(metadata(
            "desktop-v1.2.3",
            &digest,
            "https://evil.invalid/app.zip"
        ))
        .is_err()
    );
    assert!(select(metadata("desktop-v1.2.3", "sha256:bad", &url)).is_err());
    let mut oversized = metadata("desktop-v1.2.3", &digest, &url);
    oversized.assets[0].size = MAX_ASSET + 1;
    assert!(select(oversized).is_err());
    let mut duplicate = metadata("desktop-v1.2.3", &digest, &url);
    duplicate.assets.push(Asset {
        name: "app.zip".into(),
        browser_download_url: url,
        digest: Some(digest),
        size: 3,
    });
    assert!(select(duplicate).is_err());
}

#[test]
fn selects_highest_stable_desktop_version_with_platform_asset() {
    let digest = format!("sha256:{}", "aa".repeat(32));
    let release = |tag: &str| metadata(tag, &digest, &format!("{RELEASE_BASE}/{tag}/app.zip"));
    let mut no_asset = release("desktop-v4.0.0");
    no_asset.assets.clear();
    let mut draft = release("desktop-v5.0.0");
    draft.draft = true;
    let mut prerelease = release("desktop-v6.0.0");
    prerelease.prerelease = true;
    let releases = vec![
        release("desktop-v1.5.0"),
        no_asset,
        draft,
        prerelease,
        release("v9.0.0"),
        release("desktop-v7.0.0-beta.1"),
        release("desktop-vinvalid"),
        release("desktop-v2.0.0"),
    ];
    assert_eq!(
        select_release(releases, "1.0.0", &["app.zip"], ".zip")
            .unwrap()
            .unwrap()
            .version,
        "2.0.0"
    );
    assert!(
        select_release(
            vec![release("desktop-v1.5.0")],
            "2.0.0",
            &["app.zip"],
            ".zip"
        )
        .unwrap()
        .is_none()
    );
}

#[test]
fn prefers_friendly_asset_on_newest_release_and_falls_back_for_older_releases() {
    let digest = format!("sha256:{}", "aa".repeat(32));
    let legacy = |tag: &str| metadata(tag, &digest, &format!("{RELEASE_BASE}/{tag}/app.zip"));
    let mut both = legacy("desktop-v1.2.3");
    both.assets.push(Asset {
        name: "Friendly.zip".into(),
        browser_download_url: format!("{RELEASE_BASE}/desktop-v1.2.3/Friendly.zip"),
        digest: Some(digest.clone()),
        size: 3,
    });
    let names = &["Friendly.zip", "app.zip"];
    let selected = select_release(vec![both], "1.0.0", names, ".zip")
        .unwrap()
        .unwrap();
    assert!(selected.url.ends_with("/Friendly.zip"));
    let selected = select_release(vec![legacy("desktop-v1.2.4")], "1.0.0", names, ".zip")
        .unwrap()
        .unwrap();
    assert!(selected.url.ends_with("/app.zip"));
}

#[tokio::test]
async fn verifies_bytes_before_returning_temporary_file() {
    let release = DesktopRelease {
        version: "1.2.3".into(),
        url: String::new(),
        digest: Sha256::digest(b"abc").into(),
        size: 3,
        suffix: ".zip",
    };
    let payload = |data: &'static [u8]| stream::iter(vec![Ok::<_, std::io::Error>(data)]);
    let path = write_verified(&release, payload(b"abc")).await.unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"abc");
    assert!(
        write_verified(&release, payload(b"abd"))
            .await
            .unwrap_err()
            .to_string()
            .contains("SHA-256")
    );
    assert!(
        write_verified(&release, payload(b"ab"))
            .await
            .unwrap_err()
            .to_string()
            .contains("truncated")
    );
    assert!(
        write_verified(&release, payload(b"abcd"))
            .await
            .unwrap_err()
            .to_string()
            .contains("size")
    );
    let saved = path.to_path_buf();
    drop(path);
    assert!(!saved.exists());
}

#[tokio::test]
async fn overlapping_checks_share_the_listing_but_parse_metadata_independently() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let (desktop, server) = checkers_with(move || {
        counter.fetch_add(1, Ordering::Relaxed);
        async {
            tokio::task::yield_now().await;
            Ok(Listing {
                client: client(Duration::from_secs(30))?,
                pages: vec![
                    br#"[
                    {"tag_name":"desktop-v9.0.0","draft":false,"prerelease":false,"assets":"bad"},
                    {"tag_name":"v2.3.4","draft":false,"prerelease":false,"assets":[]}
                ]"#
                    .to_vec(),
                ],
            })
        }
    });

    let mut slow = server();
    assert!(futures::poll!(&mut slow).is_pending());
    if platform_asset().is_ok() {
        assert!(
            desktop()
                .await
                .unwrap_err()
                .contains("Invalid desktop release metadata")
        );
    } else {
        assert_eq!(server().await.unwrap(), Some(Version::new(2, 3, 4)));
    }
    assert_eq!(calls.load(Ordering::Relaxed), 1);

    // Even while one caller still owns the completed result, a new check must refresh.
    assert_eq!(server().await.unwrap(), Some(Version::new(2, 3, 4)));
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert_eq!(slow.await.unwrap(), Some(Version::new(2, 3, 4)));
}

#[tokio::test]
async fn cancelled_and_failed_release_requests_can_be_retried() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let calls = Arc::new(AtomicUsize::new(0));
    let counter = calls.clone();
    let (_, server) = checkers_with(move || {
        let attempt = counter.fetch_add(1, Ordering::Relaxed);
        async move {
            tokio::task::yield_now().await;
            bail!("failed attempt {attempt}")
        }
    });
    let mut cancelled = server();
    assert!(futures::poll!(&mut cancelled).is_pending());
    drop(cancelled);
    let (first, second) = tokio::join!(server(), server());
    assert_eq!(first.unwrap_err(), "failed attempt 1");
    assert_eq!(second.unwrap_err(), "failed attempt 1");
    assert_eq!(server().await.unwrap_err(), "failed attempt 2");
    assert_eq!(calls.load(Ordering::Relaxed), 3);
}
