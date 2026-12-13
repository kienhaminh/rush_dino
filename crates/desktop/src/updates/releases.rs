//! The latest stable releases on GitHub: `desktop-v*` tags for this app, `v*` tags for the
//! server. Drafts and prereleases are skipped. The lookup is a [`ReleaseFetcher`] so tests and
//! captures inject their own answer.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use semver::Version;
use serde::Deserialize;

const RELEASES_API: &str =
    "https://api.github.com/repos/kienhaminh/rush_dino/releases?per_page=100";
/// The public page of a release, where other platforms go for the app.
pub const RELEASES_PAGE: &str = "https://github.com/kienhaminh/rush_dino/releases";

/// The newest stable version of each part, when known.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LatestReleases {
    pub desktop: Option<Version>,
    pub server: Option<Version>,
    /// A lookup finished (even if it found nothing).
    pub checked: bool,
}

pub type FetchFuture = Pin<Box<dyn Future<Output = Result<LatestReleases, String>> + Send>>;

/// Looks up [`LatestReleases`]. Cloneable and cheap; the default asks GitHub.
pub type ReleaseFetcher = Arc<dyn Fn() -> FetchFuture + Send + Sync>;

/// A fetcher that answers with `releases` and never touches the network.
pub fn fixed_fetcher(releases: LatestReleases) -> ReleaseFetcher {
    Arc::new(move || {
        let releases = releases.clone();
        Box::pin(async move { Ok(releases) })
    })
}

/// The unauthenticated GitHub lookup.
pub fn github_fetcher() -> ReleaseFetcher {
    Arc::new(|| Box::pin(fetch_github()))
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

async fn fetch_github() -> Result<LatestReleases, String> {
    let client = reqwest::Client::builder()
        .user_agent(concat!("RushDino-Desktop/", env!("CARGO_PKG_VERSION")))
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client
        .get(RELEASES_API)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Could not look up releases: {e}"))?;
    let releases: Vec<GhRelease> = response
        .json()
        .await
        .map_err(|e| format!("Could not read the release list: {e}"))?;
    Ok(latest_from(&releases))
}

fn latest_from(releases: &[GhRelease]) -> LatestReleases {
    latest_from_tags(
        releases
            .iter()
            .filter(|r| !r.draft && !r.prerelease)
            .map(|r| r.tag_name.as_str()),
    )
}

/// The newest stable version among `tags` for each part. `desktop-v1.2.3` is the app, `v1.2.3`
/// the server; a tag with a prerelease suffix or any other shape is ignored.
pub fn latest_from_tags<'a>(tags: impl IntoIterator<Item = &'a str>) -> LatestReleases {
    let mut out = LatestReleases {
        checked: true,
        ..LatestReleases::default()
    };
    for tag in tags {
        let (slot, text) = if let Some(rest) = tag.strip_prefix("desktop-v") {
            (&mut out.desktop, rest)
        } else if let Some(rest) = tag.strip_prefix('v') {
            (&mut out.server, rest)
        } else {
            continue;
        };
        let Ok(version) = Version::parse(text) else {
            continue;
        };
        if !version.pre.is_empty() {
            continue;
        }
        if slot.as_ref().is_none_or(|best| version > *best) {
            *slot = Some(version);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_newest_stable_version_of_each_part() {
        let latest = latest_from_tags([
            "v0.2.0",
            "desktop-v0.2.1",
            "desktop-v0.10.0",
            "v0.2.1",
            "desktop-v0.3.0-rc.1",
            "nightly",
            "v",
        ]);
        assert_eq!(latest.desktop, Some(Version::new(0, 10, 0)));
        assert_eq!(latest.server, Some(Version::new(0, 2, 1)));
        assert!(latest.checked);
    }

    #[test]
    fn drafts_and_prereleases_are_skipped() {
        let json = r#"[
            {"tag_name":"desktop-v9.0.0","draft":true,"prerelease":false},
            {"tag_name":"v9.0.0","draft":false,"prerelease":true},
            {"tag_name":"desktop-v0.2.1","draft":false,"prerelease":false},
            {"tag_name":"v0.2.0"}
        ]"#;
        let releases: Vec<GhRelease> = serde_json::from_str(json).unwrap();
        let latest = latest_from(&releases);
        assert_eq!(latest.desktop, Some(Version::new(0, 2, 1)));
        assert_eq!(latest.server, Some(Version::new(0, 2, 0)));
    }

    #[test]
    fn no_releases_is_checked_but_empty() {
        let latest = latest_from_tags([]);
        assert!(latest.checked && latest.desktop.is_none() && latest.server.is_none());
    }

    #[test]
    fn the_fixed_fetcher_answers_without_a_network() {
        let wanted = latest_from_tags(["v1.0.0"]);
        let fetch = fixed_fetcher(wanted.clone());
        let got = futures::executor::block_on(fetch()).unwrap();
        assert_eq!(got, wanted);
    }
}
