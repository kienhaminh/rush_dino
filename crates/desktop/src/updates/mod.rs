//! Updates for the two things that update separately: this desktop app and the server it talks
//! to. This module is the data and the decisions (no UI, no gpui):
//!
//! - [`releases`]: the latest stable server release on GitHub, fetched through an injectable
//!   [`ServerFetcher`] so tests never touch the network;
//! - [`decide`]: which footer state and which popover rows to show, as pure functions.
//!
//! The desktop's own update is the verified pipeline in `desktop_updates` (check, download) and
//! `desktop_install` (in-place install); its state lives here and `AppState` drives it.
//! `AppState` keeps the live [`UpdatesState`]; `shell::updates` and Settings › App draw it.

pub mod decide;
pub mod releases;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub use releases::{ServerFetcher, github_fetcher};

use crate::desktop_updates::DesktopRelease;
use crate::models::UpdateStatusSnapshot;
use crate::models::chat::ServerHost;

/// How often the status and the releases are looked up again while the app runs.
pub const REFRESH_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Where the desktop's own update stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AppPhase {
    #[default]
    Idle,
    /// Downloading and verifying, waiting for the confirmation, or installing.
    Working,
    /// Installing here is not possible: the verified download was saved at this path.
    Saved(String),
    Failed(String),
}

pub type DesktopCheckFuture =
    Pin<Box<dyn Future<Output = Result<Option<DesktopRelease>, String>> + Send>>;

/// Looks for a newer installable desktop release. The default is `desktop_updates::check`.
pub type DesktopChecker = Arc<dyn Fn() -> DesktopCheckFuture + Send + Sync>;

/// The real lookup: GitHub releases, a platform asset and its SHA-256 digest.
pub fn github_desktop_checker() -> DesktopChecker {
    Arc::new(|| {
        Box::pin(async {
            crate::desktop_updates::check()
                .await
                .map_err(|error| format!("{error:#}"))
        })
    })
}

/// A checker that answers with `release` and never touches the network.
#[cfg(any(test, feature = "visual-snapshot"))]
pub fn fixed_desktop_checker(release: Option<DesktopRelease>) -> DesktopChecker {
    Arc::new(move || {
        let release = release.clone();
        Box::pin(async move { Ok(release) })
    })
}

/// What `AppState` knows about updates.
pub struct UpdatesState {
    /// The footer popover is open.
    pub open: bool,
    /// The server's own update status (`/api/version/status`), fetched at launch, after each
    /// (re)connect and hourly; Settings › Server shows the same value.
    pub server_status: Option<UpdateStatusSnapshot>,
    /// Where the server runs (for "Server · Railway").
    pub server_host: Option<ServerHost>,
    /// The newest stable server release, once looked up (hosted servers, API mismatch).
    pub latest_server: Option<semver::Version>,
    /// The newer desktop release with an installable asset for this platform, if any. The one
    /// answer both the footer and Settings › App read.
    pub desktop_release: Option<DesktopRelease>,
    /// A desktop lookup finished successfully (even if it found nothing).
    pub desktop_checked: bool,
    /// A desktop lookup is running.
    pub desktop_checking: bool,
    /// Why the last desktop lookup failed.
    pub desktop_check_error: Option<String>,
    pub app: AppPhase,
    /// A server request (check, install, retry, mode) is in flight.
    pub server_busy: bool,
    /// A check the operator asked for is running.
    pub checking: bool,
    /// The last note or error from a server action, for Settings › Server.
    pub feedback: Option<(String, bool)>,
    pub server_fetcher: ServerFetcher,
    pub desktop_checker: DesktopChecker,
    /// Replaces the placement worked out from the connection. A seam for captures and tests,
    /// which have no real backend process to be "app-bound".
    pub placement_override: Option<decide::ServerPlacement>,
    /// The hourly loop is running.
    pub(crate) loop_started: bool,
}

impl UpdatesState {
    /// The newer desktop version, when one is installable.
    pub fn desktop_version(&self) -> Option<semver::Version> {
        semver::Version::parse(&self.desktop_release.as_ref()?.version).ok()
    }

    /// The desktop update's note or error for Settings › App.
    pub fn desktop_feedback(&self) -> Option<(String, bool)> {
        match &self.app {
            AppPhase::Failed(message) => Some((message.clone(), true)),
            AppPhase::Saved(path) => Some((
                format!("Update downloaded to {path}. Open it to install the new version."),
                false,
            )),
            _ => self.desktop_check_error.clone().map(|error| (error, true)),
        }
    }
}

impl Default for UpdatesState {
    fn default() -> Self {
        Self {
            open: false,
            server_status: None,
            server_host: None,
            latest_server: None,
            desktop_release: None,
            desktop_checked: false,
            desktop_checking: false,
            desktop_check_error: None,
            app: AppPhase::Idle,
            server_busy: false,
            checking: false,
            feedback: None,
            server_fetcher: github_fetcher(),
            desktop_checker: github_desktop_checker(),
            placement_override: None,
            loop_started: false,
        }
    }
}

/// This app's version.
pub fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_feedback_follows_the_update_phase() {
        let mut state = UpdatesState::default();
        assert_eq!(state.desktop_feedback(), None);
        state.desktop_check_error = Some("offline".to_owned());
        assert_eq!(state.desktop_feedback(), Some(("offline".to_owned(), true)));
        state.app = AppPhase::Saved("/tmp/x.zip".to_owned());
        let (note, is_error) = state.desktop_feedback().unwrap();
        assert!(!is_error && note.contains("/tmp/x.zip"));
        state.app = AppPhase::Failed("bad".to_owned());
        assert_eq!(state.desktop_feedback(), Some(("bad".to_owned(), true)));
    }

    #[test]
    fn the_desktop_version_comes_from_the_release() {
        let mut state = UpdatesState::default();
        assert_eq!(state.desktop_version(), None);
        state.desktop_release = Some(DesktopRelease::fixture("0.2.0"));
        assert_eq!(state.desktop_version(), Some(semver::Version::new(0, 2, 0)));
    }
}
