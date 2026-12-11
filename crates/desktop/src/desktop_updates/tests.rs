use super::*;
use futures::stream;

fn metadata(tag: &str, digest: &str, url: &str) -> Release {
    serde_json::from_value(serde_json::json!({"tag_name": tag, "draft": false, "prerelease": false, "assets": [{"name": "app.zip", "browser_download_url": url, "digest": digest, "size": 3}]})).unwrap()
}

#[test]
fn selects_only_newer_stable_release_with_trusted_metadata() {
    let url = format!("{RELEASE_BASE}/v1.2.3/app.zip");
    let digest = format!("sha256:{}", "aa".repeat(32));
    let select = |r| select_release(r, "1.0.0", "app.zip", ".zip");
    assert_eq!(
        select(metadata("v1.2.3", &digest, &url))
            .unwrap()
            .unwrap()
            .version,
        "1.2.3"
    );
    assert!(select(metadata("v1.0.0", &digest, &url)).unwrap().is_none());
    assert!(
        select(metadata("v1.0.0+build", &digest, &url))
            .unwrap()
            .is_none()
    );
    let mut prerelease = metadata("v1.2.3", &digest, &url);
    prerelease.prerelease = true;
    assert!(select(prerelease).unwrap().is_none());
    assert!(select(metadata("v1.2.3", &digest, "https://evil.invalid/app.zip")).is_err());
    assert!(select(metadata("v1.2.3", "sha256:bad", &url)).is_err());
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
