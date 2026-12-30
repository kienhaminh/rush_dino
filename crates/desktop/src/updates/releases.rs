//! The latest stable server release on GitHub (`v*` tags), for servers that cannot install
//! themselves (hosted, Railway) and for the API-mismatch case. Drafts and prereleases are
//! skipped. The lookup is a [`ServerFetcher`] so tests and captures inject their own answer.
//! The desktop's own release comes from `desktop_updates::check`, not from here.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use semver::Version;
use serde::Deserialize;

pub type FetchFuture = Pin<Box<dyn Future<Output = Result<Option<Version>, String>> + Send>>;

/// Looks up the newest stable server version. Cloneable and cheap; the default asks GitHub.
pub type ServerFetcher = Arc<dyn Fn() -> FetchFuture + Send + Sync>;

/// The unauthenticated GitHub lookup.
pub fn github_fetcher() -> ServerFetcher {
    crate::desktop_updates::shared_checkers().1
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

pub(crate) fn latest_server(pages: &[Vec<u8>]) -> Result<Option<Version>, String> {
    let mut releases = Vec::new();
    for page in pages {
        let entries: Vec<GhRelease> = serde_json::from_slice(page)
            .map_err(|e| format!("Could not read the release list: {e}"))?;
        releases.extend(entries);
    }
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
}
