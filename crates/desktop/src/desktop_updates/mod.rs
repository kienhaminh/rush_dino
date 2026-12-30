//! Independent stable desktop release discovery and verified asset downloads.
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::updates::{DesktopChecker, ServerFetcher, releases::latest_server};

use anyhow::{Context, bail, ensure};
use futures::{FutureExt, Stream, StreamExt, future::WeakShared};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::{Builder, TempPath};
use tokio::io::AsyncWriteExt;

const API: &str = "https://api.github.com/repos/kienhaminh/rush_dino/releases";
const RELEASE_BASE: &str = "https://github.com/kienhaminh/rush_dino/releases/download";
const MAX_METADATA: usize = 2 * 1024 * 1024;
const MAX_ASSET: u64 = 1024 * 1024 * 1024;
const PAGE_SIZE: usize = 50;
const MAX_PAGES: usize = 10;

#[derive(Clone, Debug)]
pub struct DesktopRelease {
    pub version: String,
    url: String,
    digest: [u8; 32],
    size: u64,
    suffix: &'static str,
}

impl DesktopRelease {
    /// A release that was never downloadable, for captures and tests that set state directly.
    #[cfg(any(test, feature = "visual-snapshot"))]
    pub fn fixture(version: &str) -> Self {
        Self {
            version: version.to_owned(),
            url: String::new(),
            digest: [0; 32],
            size: 0,
            suffix: ".zip",
        }
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
    size: u64,
}

fn platform_asset() -> anyhow::Result<(&'static [&'static str], &'static str)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Ok((
            &[
                "RushDino-Mac-Apple-Silicon.zip",
                "rushdino-desktop-macos-aarch64.zip",
            ],
            ".zip",
        )),
        ("macos", "x86_64") => Ok((
            &[
                "RushDino-Mac-Intel.zip",
                "rushdino-desktop-macos-x86_64.zip",
            ],
            ".zip",
        )),
        ("linux", "x86_64") => Ok((
            &[
                "RushDino-Linux-x64.tar.gz",
                "rushdino-desktop-linux-x86_64.tar.gz",
            ],
            ".tar.gz",
        )),
        ("windows", "x86_64") => Ok((
            &[
                "RushDino-Windows-x64.exe",
                "rushdino-desktop-windows-x86_64.exe",
            ],
            ".exe",
        )),
        (os, arch) => bail!("Desktop updates are not supported on {os}/{arch}"),
    }
}

fn client(timeout: Duration) -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .user_agent(concat!("RushDino-Desktop/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .no_gzip()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let url = attempt.url();
            if attempt.previous().len() < 5
                && url.scheme() == "https"
                && url.port().is_none()
                && matches!(
                    url.host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                            | "github-releases.githubusercontent.com"
                    )
                )
            {
                attempt.follow()
            } else {
                attempt.error("untrusted or excessive release redirect")
            }
        }))
        .build()?)
}

fn select_release(
    releases: Vec<Release>,
    current: &str,
    asset_names: &[&str],
    suffix: &'static str,
) -> anyhow::Result<Option<DesktopRelease>> {
    let current = Version::parse(current).context("Invalid installed desktop version")?;
    let selected = releases
        .into_iter()
        .filter_map(|release| {
            if release.draft
                || release.prerelease
                || !release
                    .assets
                    .iter()
                    .any(|a| asset_names.contains(&a.name.as_str()))
            {
                return None;
            }
            let version = Version::parse(release.tag_name.strip_prefix("desktop-v")?).ok()?;
            if !version.pre.is_empty()
                || version.cmp_precedence(&current) != std::cmp::Ordering::Greater
            {
                return None;
            }
            Some((version, release))
        })
        .max_by(|a, b| a.0.cmp_precedence(&b.0));
    let Some((version, release)) = selected else {
        return Ok(None);
    };
    // Prefer the friendly name within the newest release, while older releases
    // that only have the compatibility name remain discoverable.
    let asset_name = asset_names
        .iter()
        .copied()
        .find(|name| release.assets.iter().any(|asset| asset.name == *name))
        .context("Desktop release has no asset for this platform")?;
    let mut matches = release.assets.into_iter().filter(|a| a.name == asset_name);
    let asset = matches
        .next()
        .context("Desktop release has no asset for this platform")?;
    ensure!(
        matches.next().is_none(),
        "Desktop release has duplicate assets for this platform"
    );
    let expected_url = format!("{RELEASE_BASE}/{}/{asset_name}", release.tag_name);
    ensure!(
        asset.browser_download_url == expected_url,
        "Desktop asset URL is not the trusted release URL"
    );
    ensure!(
        asset.size > 0 && asset.size <= MAX_ASSET,
        "Desktop asset size is invalid or exceeds the limit"
    );
    let digest = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .context("Desktop release asset is missing a SHA-256 digest")?;
    let digest: [u8; 32] = hex::decode(digest)
        .context("Invalid desktop asset SHA-256 digest")?
        .try_into()
        .map_err(|_| anyhow::anyhow!("Invalid desktop asset SHA-256 digest length"))?;
    Ok(Some(DesktopRelease {
        version: version.to_string(),
        url: expected_url,
        digest,
        size: asset.size,
        suffix,
    }))
}

async fn fetch_page(client: &reqwest::Client, page: usize) -> anyhow::Result<Vec<u8>> {
    let response = client
        .get(API)
        .header("Accept", "application/vnd.github+json")
        .query(&[("per_page", PAGE_SIZE), ("page", page)])
        .send()
        .await
        .context("Could not check releases")?
        .error_for_status()
        .context("Release check failed")?;
    if let Some(size) = response.content_length() {
        ensure!(
            size <= MAX_METADATA as u64,
            "Release metadata exceeds the size limit"
        );
    }
    let mut stream = response.bytes_stream();
    let mut data = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.context("Could not read release metadata")?;
        ensure!(
            data.len().saturating_add(chunk.len()) <= MAX_METADATA,
            "Release metadata exceeds the size limit"
        );
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

// Server discovery only reads the first 100 entries. Keep the raw pages so the
// two consumers can validate their own schemas independently.
const SERVER_PAGES: usize = 100 / PAGE_SIZE;

struct Listing {
    client: reqwest::Client,
    pages: Vec<Vec<u8>>,
}

async fn fetch_listing() -> anyhow::Result<Listing> {
    let client = client(Duration::from_secs(30))?;
    let mut pages = Vec::new();
    for page in 1..=SERVER_PAGES {
        let data = fetch_page(&client, page).await?;
        let entries: Vec<serde::de::IgnoredAny> =
            serde_json::from_slice(&data).context("Invalid release list")?;
        pages.push(data);
        if entries.len() < PAGE_SIZE {
            break;
        }
    }
    Ok(Listing { client, pages })
}

async fn check_listing(listing: &Listing) -> anyhow::Result<Option<DesktopRelease>> {
    let (name, suffix) = platform_asset()?;
    let mut releases = Vec::new();
    for page in 1..=MAX_PAGES {
        let extra;
        let data = if let Some(data) = listing.pages.get(page - 1) {
            data
        } else {
            extra = fetch_page(&listing.client, page).await?;
            &extra
        };
        let page_releases: Vec<Release> =
            serde_json::from_slice(data).context("Invalid desktop release metadata")?;
        let complete = page_releases.len() < PAGE_SIZE;
        releases.extend(page_releases);
        if complete {
            return select_release(releases, env!("CARGO_PKG_VERSION"), name, suffix);
        }
    }
    bail!("Desktop release history exceeds the page limit")
}

/// Find the newest stable desktop release with an asset for this platform.
pub async fn check() -> anyhow::Result<Option<DesktopRelease>> {
    platform_asset()?;
    check_listing(&fetch_listing().await?).await
}

pub(crate) fn shared_checkers() -> (DesktopChecker, ServerFetcher) {
    checkers_with(fetch_listing)
}

fn checkers_with<F>(
    fetch: impl Fn() -> F + Send + Sync + 'static,
) -> (DesktopChecker, ServerFetcher)
where
    F: Future<Output = anyhow::Result<Listing>> + Send + 'static,
{
    // A weak handle lets the last cancelled waiter drop the request. A slow
    // waiter may still hold a completed future, so skip those explicitly.
    let pending = Mutex::new(None::<WeakShared<_>>);
    let listing = Arc::new(move || {
        let mut pending = pending.lock().map_err(|_| "Release lookup interrupted")?;
        if let Some(active) = pending.as_ref().and_then(WeakShared::upgrade)
            && active.peek().is_none()
        {
            return Ok::<_, String>(active);
        }
        let request = fetch()
            .map(|result| result.map(Arc::new).map_err(|e| format!("{e:#}")))
            .shared();
        *pending = request.downgrade();
        Ok(request)
    });
    let desktop = listing.clone();
    (
        Arc::new(move || {
            let listing = desktop.clone();
            Box::pin(async move {
                platform_asset().map_err(|e| e.to_string())?;
                let data = listing()?.await?;
                check_listing(&data).await.map_err(|e| format!("{e:#}"))
            })
        }),
        Arc::new(move || {
            let listing = listing.clone();
            Box::pin(async move {
                let data = tokio::time::timeout(Duration::from_secs(20), listing()?)
                    .await
                    .map_err(|_| "Release lookup timed out")??;
                latest_server(&data.pages)
            })
        }),
    )
}

async fn write_verified<S, B, E>(release: &DesktopRelease, stream: S) -> anyhow::Result<TempPath>
where
    S: Stream<Item = Result<B, E>>,
    B: AsRef<[u8]>,
    E: std::error::Error + Send + Sync + 'static,
{
    let temp = Builder::new()
        .prefix("rushdino-update-")
        .suffix(release.suffix)
        .tempfile()
        .context("Could not create private desktop update file")?;
    let file = temp
        .reopen()
        .context("Could not open desktop update file")?;
    let mut file = tokio::fs::File::from_std(file);
    let mut stream = std::pin::pin!(stream);
    let mut hash = Sha256::new();
    let mut size = 0u64;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.context("Desktop update download was interrupted")?;
        let bytes = chunk.as_ref();
        size = size
            .checked_add(bytes.len() as u64)
            .context("Desktop update size overflow")?;
        ensure!(
            size <= release.size && size <= MAX_ASSET,
            "Desktop update exceeds its declared size"
        );
        hash.update(bytes);
        file.write_all(bytes)
            .await
            .context("Could not write desktop update")?;
    }
    ensure!(size == release.size, "Desktop update download is truncated");
    ensure!(
        hash.finalize().as_slice() == release.digest,
        "Desktop update SHA-256 verification failed"
    );
    file.flush()
        .await
        .context("Could not flush desktop update")?;
    drop(file);
    Ok(temp.into_temp_path())
}

/// Download into a private temporary file, verifying size and GitHub's SHA-256 digest.
pub async fn download(release: &DesktopRelease) -> anyhow::Result<TempPath> {
    let response = client(Duration::from_secs(600))?
        .get(&release.url)
        .send()
        .await
        .context("Could not download desktop update")?
        .error_for_status()
        .context("Desktop update download failed")?;
    if let Some(size) = response.content_length() {
        ensure!(
            size == release.size,
            "Desktop update content length does not match release metadata"
        );
    }
    write_verified(release, response.bytes_stream()).await
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
