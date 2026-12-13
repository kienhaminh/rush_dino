//! The desktop's own update action.
//!
//! On macOS: download the release's `.dmg` for this Mac and its `.sha256`, verify the digest,
//! then open the image with `open` so the operator drags RushDino to Applications. On other
//! platforms: open the release page.
//!
//! Replacing the running app in place (and restarting into it) is a later step; the "Restart
//! to update" wording in the popover anticipates it. Until then the operator finishes the
//! install from the disk image.
//!
//! All network and process access sits behind [`Transport`] and [`Opener`], so tests never
//! touch the network or launch anything.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use super::releases::RELEASES_PAGE;

const RELEASE_DOWNLOAD_BASE: &str = "https://github.com/kienhaminh/rush_dino/releases/download";
/// No disk image is larger than this.
const MAX_DMG_BYTES: u64 = 1024 * 1024 * 1024;

type Fut<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// How release files are fetched.
pub trait Transport: Send + Sync {
    /// A small text file (the `.sha256`).
    fn text(&self, url: &str) -> Fut<String>;
    /// A large file, written to `dest`.
    fn file(&self, url: &str, dest: &Path) -> Fut<()>;
}

/// How the verified disk image (or the release page) is opened.
pub type Opener = Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>;

/// What the update action did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The verified disk image is open.
    ImageOpened(PathBuf),
    /// No disk image on this platform: show the release page.
    OpenReleasePage(String),
}

/// The disk image names a release may carry for this Mac, best first: the friendly alias,
/// the compatibility name, and the installer script's `RushDino-<version>-<arch>.dmg`.
pub fn dmg_names(version: &str, arch: &str) -> Vec<String> {
    match arch {
        "aarch64" | "arm64" => vec![
            "RushDino-Mac-Apple-Silicon.dmg".to_owned(),
            "rushdino-desktop-macos-aarch64.dmg".to_owned(),
            format!("RushDino-{version}-arm64.dmg"),
        ],
        "x86_64" => vec![
            "RushDino-Mac-Intel.dmg".to_owned(),
            "rushdino-desktop-macos-x86_64.dmg".to_owned(),
            format!("RushDino-{version}-x86_64.dmg"),
        ],
        _ => Vec::new(),
    }
}

pub fn asset_url(version: &str, name: &str) -> String {
    format!("{RELEASE_DOWNLOAD_BASE}/desktop-v{version}/{name}")
}

/// The digest in a `.sha256` file (`<hex>  <name>`); `None` unless it starts with 64 hex digits.
pub fn parse_sha256(text: &str) -> Option<[u8; 32]> {
    let first = text.split_whitespace().next()?;
    if first.len() != 64 {
        return None;
    }
    hex::decode(first).ok()?.try_into().ok()
}

/// Downloads, verifies and opens the update for `version`. Only macOS has a disk image;
/// elsewhere the answer is the release page.
pub async fn run(
    version: &str,
    os: &str,
    arch: &str,
    work_dir: &Path,
    transport: &dyn Transport,
    opener: &Opener,
) -> Result<Outcome, String> {
    if os != "macos" {
        return Ok(Outcome::OpenReleasePage(format!(
            "{RELEASES_PAGE}/tag/desktop-v{version}"
        )));
    }
    let names = dmg_names(version, arch);
    if names.is_empty() {
        return Err(format!("There is no disk image for {arch} Macs."));
    }
    // The checksum file decides which of the names this release actually has.
    let mut found = None;
    for name in names {
        if let Ok(text) = transport
            .text(&format!("{}.sha256", asset_url(version, &name)))
            .await
            && let Some(digest) = parse_sha256(&text)
        {
            found = Some((name, digest));
            break;
        }
    }
    let (name, expected) =
        found.ok_or_else(|| format!("Release {version} has no disk image for this Mac yet."))?;

    std::fs::create_dir_all(work_dir)
        .map_err(|e| format!("Could not prepare a download folder: {e}"))?;
    let dest = work_dir.join(&name);
    transport.file(&asset_url(version, &name), &dest).await?;
    let actual = hash_file(&dest).await?;
    if actual != expected {
        let _ = std::fs::remove_file(&dest);
        return Err("The download did not match its checksum, so it was discarded.".to_owned());
    }
    opener(&dest)?;
    Ok(Outcome::ImageOpened(dest))
}

async fn hash_file(path: &Path) -> Result<[u8; 32], String> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let mut file =
            std::fs::File::open(&path).map_err(|e| format!("Could not read the download: {e}"))?;
        let mut hash = Sha256::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let n = file
                .read(&mut buf)
                .map_err(|e| format!("Could not read the download: {e}"))?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        Ok(hash.finalize().into())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Where downloads go: a folder of its own in the system temp directory.
pub fn default_work_dir() -> PathBuf {
    std::env::temp_dir().join("rushdino-update")
}

/// Opens a path with the system opener: `open` on macOS (a disk image mounts and its window
/// shows), `xdg-open` elsewhere.
pub fn system_opener() -> Opener {
    Arc::new(|path| {
        let program = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(program)
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Could not open {}: {e}", path.display()))
    })
}

/// The real transport: HTTPS to GitHub's release hosts.
pub struct HttpsTransport;

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("RushDino-Desktop/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(900))
        .build()
        .map_err(|e| e.to_string())
}

impl Transport for HttpsTransport {
    fn text(&self, url: &str) -> Fut<String> {
        let url = url.to_owned();
        Box::pin(async move {
            let response = client()?
                .get(&url)
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|e| format!("Could not download the checksum: {e}"))?;
            if response.content_length().is_some_and(|n| n > 4096) {
                return Err("The checksum file is not the expected size.".to_owned());
            }
            response.text().await.map_err(|e| e.to_string())
        })
    }

    fn file(&self, url: &str, dest: &Path) -> Fut<()> {
        let url = url.to_owned();
        let dest = dest.to_owned();
        Box::pin(async move {
            let response = client()?
                .get(&url)
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|e| format!("Could not download the update: {e}"))?;
            if response.content_length().is_some_and(|n| n > MAX_DMG_BYTES) {
                return Err("The update is larger than expected.".to_owned());
            }
            let mut file = tokio::fs::File::create(&dest)
                .await
                .map_err(|e| format!("Could not save the update: {e}"))?;
            let mut stream = response.bytes_stream();
            let mut total = 0u64;
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(|e| format!("The download was interrupted: {e}"))?;
                total += chunk.len() as u64;
                if total > MAX_DMG_BYTES {
                    let _ = tokio::fs::remove_file(&dest).await;
                    return Err("The update is larger than expected.".to_owned());
                }
                file.write_all(&chunk)
                    .await
                    .map_err(|e| format!("Could not save the update: {e}"))?;
            }
            file.flush().await.map_err(|e| e.to_string())?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// Serves canned files and records every request; never touches the network.
    struct Fake {
        texts: HashMap<String, String>,
        files: HashMap<String, Vec<u8>>,
        requested: Mutex<Vec<String>>,
    }

    impl Transport for Fake {
        fn text(&self, url: &str) -> Fut<String> {
            self.requested.lock().unwrap().push(url.to_owned());
            let found = self.texts.get(url).cloned();
            Box::pin(async move { found.ok_or_else(|| "404".to_owned()) })
        }
        fn file(&self, url: &str, dest: &Path) -> Fut<()> {
            self.requested.lock().unwrap().push(url.to_owned());
            let bytes = self.files.get(url).cloned();
            let dest = dest.to_owned();
            Box::pin(async move {
                std::fs::write(&dest, bytes.ok_or_else(|| "404".to_owned())?)
                    .map_err(|e| e.to_string())
            })
        }
    }

    fn digest_of(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    fn recording_opener() -> (Opener, Arc<Mutex<Vec<PathBuf>>>) {
        let opened = Arc::new(Mutex::new(Vec::new()));
        let log = opened.clone();
        (
            Arc::new(move |p: &Path| {
                log.lock().unwrap().push(p.to_owned());
                Ok(())
            }),
            opened,
        )
    }

    fn fake_release(dmg: &[u8], claimed: &str) -> Fake {
        let url = asset_url("0.2.1", "RushDino-Mac-Apple-Silicon.dmg");
        Fake {
            texts: HashMap::from([(
                format!("{url}.sha256"),
                format!("{claimed}  RushDino-Mac-Apple-Silicon.dmg\n"),
            )]),
            files: HashMap::from([(url, dmg.to_vec())]),
            requested: Mutex::new(Vec::new()),
        }
    }

    #[tokio::test]
    async fn a_verified_image_is_opened() {
        let dir = tempfile::tempdir().unwrap();
        let dmg = b"disk image bytes";
        let transport = fake_release(dmg, &digest_of(dmg));
        let (opener, opened) = recording_opener();
        let outcome = run("0.2.1", "macos", "aarch64", dir.path(), &transport, &opener)
            .await
            .unwrap();
        let path = dir.path().join("RushDino-Mac-Apple-Silicon.dmg");
        assert_eq!(outcome, Outcome::ImageOpened(path.clone()));
        assert_eq!(*opened.lock().unwrap(), vec![path.clone()]);
        assert_eq!(std::fs::read(path).unwrap(), dmg);
    }

    #[tokio::test]
    async fn a_digest_mismatch_discards_the_download_and_opens_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let transport = fake_release(b"tampered", &digest_of(b"original"));
        let (opener, opened) = recording_opener();
        let err = run("0.2.1", "macos", "aarch64", dir.path(), &transport, &opener)
            .await
            .unwrap_err();
        assert!(err.contains("checksum"));
        assert!(opened.lock().unwrap().is_empty());
        assert!(!dir.path().join("RushDino-Mac-Apple-Silicon.dmg").exists());
    }

    #[tokio::test]
    async fn a_release_without_a_disk_image_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let transport = Fake {
            texts: HashMap::new(),
            files: HashMap::new(),
            requested: Mutex::new(Vec::new()),
        };
        let (opener, opened) = recording_opener();
        let err = run("0.2.1", "macos", "x86_64", dir.path(), &transport, &opener)
            .await
            .unwrap_err();
        assert!(err.contains("no disk image"));
        assert_eq!(transport.requested.lock().unwrap().len(), 3);
        assert!(opened.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn other_platforms_open_the_release_page_without_any_request() {
        let dir = tempfile::tempdir().unwrap();
        let transport = Fake {
            texts: HashMap::new(),
            files: HashMap::new(),
            requested: Mutex::new(Vec::new()),
        };
        let (opener, _) = recording_opener();
        let outcome = run("0.2.1", "linux", "x86_64", dir.path(), &transport, &opener)
            .await
            .unwrap();
        assert_eq!(
            outcome,
            Outcome::OpenReleasePage(
                "https://github.com/kienhaminh/rush_dino/releases/tag/desktop-v0.2.1".to_owned()
            )
        );
        assert!(transport.requested.lock().unwrap().is_empty());
    }

    #[test]
    fn names_cover_both_architectures_and_the_installer_script() {
        let arm = dmg_names("0.2.1", "aarch64");
        assert_eq!(arm[0], "RushDino-Mac-Apple-Silicon.dmg");
        assert!(arm.contains(&"RushDino-0.2.1-arm64.dmg".to_owned()));
        let intel = dmg_names("0.2.1", "x86_64");
        assert_eq!(intel[0], "RushDino-Mac-Intel.dmg");
        assert!(dmg_names("0.2.1", "riscv64").is_empty());
    }

    #[test]
    fn checksum_files_parse_in_the_shipped_format() {
        let hex64 = "ab".repeat(32);
        assert!(parse_sha256(&format!("{hex64}  RushDino.dmg\n")).is_some());
        assert!(parse_sha256(&hex64).is_some());
        assert!(parse_sha256("not a digest").is_none());
        assert!(parse_sha256(&"zz".repeat(32)).is_none());
        assert!(parse_sha256("").is_none());
    }
}
