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
            .0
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
    oversized.assets[0]["size"] = (MAX_ASSET + 1).into();
    assert!(select(oversized).is_err());
    let mut duplicate = metadata("desktop-v1.2.3", &digest, &url);
    duplicate.assets.push(duplicate.assets[0].clone());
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
            .0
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
    both.assets.push(serde_json::json!({
        "name": "Friendly.zip",
        "browser_download_url": format!("{RELEASE_BASE}/desktop-v1.2.3/Friendly.zip"),
        "digest": digest,
        "size": 3,
    }));
    let names = &["Friendly.zip", "app.zip"];
    let (selected, _) = select_release(vec![both], "1.0.0", names, ".zip")
        .unwrap()
        .unwrap();
    assert!(selected.url.ends_with("/Friendly.zip"));
    let (selected, _) = select_release(vec![legacy("desktop-v1.2.4")], "1.0.0", names, ".zip")
        .unwrap()
        .unwrap();
    assert!(selected.url.ends_with("/app.zip"));
}

#[tokio::test]
async fn verifies_bytes_before_returning_temporary_file() {
    let release = DesktopRelease {
        version: "1.2.3".into(),
        compatibility: None,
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

    let expected = Some(ServerRelease {
        version: Version::new(2, 3, 4),
        compatibility: None,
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
        assert_eq!(server().await.unwrap(), expected);
    }
    assert_eq!(calls.load(Ordering::Relaxed), 1);

    // Even while one caller still owns the completed result, a new check must refresh.
    assert_eq!(server().await.unwrap(), expected);
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    assert_eq!(slow.await.unwrap(), expected);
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

#[test]
fn compatibility_is_bound_to_the_digest_kind_and_exact_version() {
    let desktop = r#"{"schema":1,"kind":"desktop","version":"0.2.0","apiVersion":3,"apiLevel":22}"#;
    let server = r#"{"schema":1,"kind":"server","version":"0.2.0","apiVersion":3,"apiLevel":22,"minClientApiVersion":3}"#;
    let verify = |text: &str, tag| {
        verified_compatibility(text.as_bytes(), Sha256::digest(text.as_bytes()).into(), tag)
    };
    let expected = Compatibility {
        api_version: 3,
        api_level: 22,
        min_client_api_version: 1,
    };
    assert_eq!(verify(desktop, "desktop-v0.2.0"), Some(expected));
    assert_eq!(
        verify(server, "v0.2.0"),
        Some(Compatibility {
            min_client_api_version: 3,
            ..expected
        })
    );
    assert!(verified_compatibility(desktop.as_bytes(), [0; 32], "desktop-v0.2.0").is_none());
    assert_eq!(verify(desktop, "desktop-v0.2.1"), None);
    assert_eq!(verify(desktop, "v0.2.0"), None);
    assert_eq!(verify(server, "desktop-v0.2.0"), None);
    for invalid in [
        server.replace("0.2.0", "v0.2.0"),
        server.replace("schema\":1", "schema\":2"),
        server.replace("22", "0"),
        server.replace("Version\":3}", "Version\":4}"),
        server.replace("Version\":3}", "Version\":0}"),
        server.replace("22", "22,\"extra\":1"),
        server.replace("22", "22,\"apiLevel\":22"),
        desktop.replace("desktop", "server"),
        r#"[1,"server","0.2.0",3,22,3]"#.to_owned(),
    ] {
        assert_eq!(verify(&invalid, "v0.2.0"), None, "{invalid}");
    }
    assert_eq!(
        verify(
            &desktop.replace("22", "22,\"minClientApiVersion\":null"),
            "desktop-v0.2.0"
        ),
        None
    );
}

#[test]
fn compatibility_asset_must_be_unique_bounded_and_on_the_selected_release() {
    let tag = "v1.2.3";
    let asset = serde_json::json!({
        "name": COMPATIBILITY_ASSET,
        "browser_download_url": format!("{RELEASE_BASE}/{tag}/{COMPATIBILITY_ASSET}"),
        "digest": format!("sha256:{}", "12".repeat(32)),
        "size": 4096,
    });
    let check =
        |assets: &[Value]| trusted_asset(assets, tag, COMPATIBILITY_ASSET, MAX_COMPATIBILITY);
    assert!(check(std::slice::from_ref(&asset)).is_ok());
    assert!(check(&[asset.clone(), asset.clone()]).is_err());
    for (field, value) in [
        ("size", Value::from(0)),
        ("size", Value::from(4097)),
        ("digest", Value::from("sha256:bad")),
        (
            "browser_download_url",
            Value::from(format!("{RELEASE_BASE}/v1.2.4/{COMPATIBILITY_ASSET}")),
        ),
    ] {
        let mut invalid = asset.clone();
        invalid[field] = value;
        assert!(check(&[invalid]).is_err());
    }
}

#[tokio::test]
async fn malformed_compatibility_does_not_hide_or_authorize_a_release() {
    let Ok((names, _)) = platform_asset() else {
        return;
    };
    let tag = "desktop-v99.0.0";
    let mut page = serde_json::json!([
        {"tag_name":tag, "draft":false, "prerelease":false, "assets":[
            {"name":names[0], "browser_download_url":format!("{RELEASE_BASE}/{tag}/{}",names[0]), "size":3, "digest":format!("sha256:{}", "12".repeat(32))}
        ]},
        {"tag_name":"v99.0.0", "draft":false, "prerelease":false, "assets":[]}
    ]);
    for entry in page.as_array_mut().unwrap() {
        entry["assets"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"name":COMPATIBILITY_ASSET,"size":"bad"}));
    }
    let (desktop, server) = checkers_with(move || {
        let page = page.to_string().into_bytes();
        async move {
            Ok(Listing {
                client: client(Duration::from_secs(1))?,
                pages: vec![page],
            })
        }
    });
    let release = desktop().await.unwrap().unwrap();
    assert_eq!(release.version, "99.0.0");
    assert_eq!(release.compatibility, None);
    assert!(
        download(&release)
            .await
            .unwrap_err()
            .to_string()
            .contains("compatibility")
    );
    assert_eq!(
        server().await.unwrap(),
        Some(ServerRelease {
            version: Version::new(99, 0, 0),
            compatibility: None
        })
    );
}
