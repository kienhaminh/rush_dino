//! The latest stable server release on GitHub (`v*` tags), for servers that cannot install
//! themselves (hosted, Railway) and for the API-mismatch case. Drafts and prereleases are
//! skipped. The lookup is a [`ServerFetcher`] so tests and captures inject their own answer.
//! The desktop's own release comes from `desktop_updates::check`, not from here.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use semver::Version;
use serde::Deserialize;

const RELEASES_API: &str =
    "https://api.github.com/repos/kienhaminh/rush_dino/releases?per_page=100";

pub type FetchFuture = Pin<Box<dyn Future<Output = Result<Option<Version>, String>> + Send>>;

/// Looks up the newest stable server version. Cloneable and cheap; the default asks GitHub.
pub type ServerFetcher = Arc<dyn Fn() -> FetchFuture + Send + Sync>;

/// A fetcher that answers with `version` and never touches the network.
pub fn fixed_fetcher(version: Option<Version>) -> ServerFetcher {
    Arc::new(move || {
        let version = version.clone();
        Box::pin(async move { Ok(version) })
    })
}

/// The unauthenticated GitHub lookup.
pub fn github_fetcher() -> ServerFetcher {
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

async fn fetch_github() -> Result<Option<Version>, String> {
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
    Ok(latest_server_from(&releases))
}

fn latest_server_from(releases: &[GhRelease]) -> Option<Version> {
    latest_server_from_tags(
        releases
            .iter()
            .filter(|r| !r.draft && !r.prerelease)
            .map(|r| r.tag_name.as_str()),
    )
}

/// The newest stable server version among `tags`. `v1.2.3` is the server; a prerelease suffix,
/// a `desktop-v*` tag or any other shape is ignored.
pub fn latest_server_from_tags<'a>(tags: impl IntoIterator<Item = &'a str>) -> Option<Version> {
    tags.into_iter()
        .filter_map(|tag| Version::parse(tag.strip_prefix('v')?).ok())
        .filter(|version| version.pre.is_empty())
        .max()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_newest_stable_server_version() {
        let latest = latest_server_from_tags([
            "v0.2.0",
            "desktop-v0.10.0",
            "v0.2.1",
            "v0.3.0-rc.1",
            "nightly",
            "v",
        ]);
        assert_eq!(latest, Some(Version::new(0, 2, 1)));
    }

    #[test]
    fn drafts_and_prereleases_are_skipped() {
        let json = r#"[
            {"tag_name":"v9.0.0","draft":true,"prerelease":false},
            {"tag_name":"v9.1.0","draft":false,"prerelease":true},
            {"tag_name":"desktop-v0.2.1","draft":false,"prerelease":false},
            {"tag_name":"v0.2.0"}
        ]"#;
        let releases: Vec<GhRelease> = serde_json::from_str(json).unwrap();
        assert_eq!(latest_server_from(&releases), Some(Version::new(0, 2, 0)));
    }

    #[test]
    fn no_releases_is_none() {
        assert_eq!(latest_server_from_tags([]), None);
    }

    #[test]
    fn the_fixed_fetcher_answers_without_a_network() {
        let fetch = fixed_fetcher(Some(Version::new(1, 0, 0)));
        let got = futures::executor::block_on(fetch()).unwrap();
        assert_eq!(got, Some(Version::new(1, 0, 0)));
    }
}
