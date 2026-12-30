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
pub(crate) mod verify;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub use releases::{ServerFetcher, github_fetcher};

use crate::desktop_updates::DesktopRelease;
use crate::models::UpdateStatusSnapshot;
use crate::models::chat::ServerHost;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Compatibility {
    pub api_version: u32,
    pub api_level: u32,
    pub min_client_api_version: u32,
}

impl Compatibility {
    pub fn desktop() -> Self {
        use crate::client::backend::{DESKTOP_API_LEVEL, DESKTOP_API_VERSION};
        Self {
            api_version: DESKTOP_API_VERSION,
            api_level: DESKTOP_API_LEVEL,
            min_client_api_version: 1,
        }
    }

    pub fn running(h: &crate::models::HealthResponse) -> Option<Self> {
        Some(Self {
            api_version: h.api_version?,
            api_level: h.api_level?,
            min_client_api_version: h.min_client_api_version?,
        })
    }

    pub fn supports(self, app: Self) -> bool {
        (self.min_client_api_version..=self.api_version).contains(&app.api_version)
            && self.api_level >= app.api_level
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ServerRelease {
    pub version: semver::Version,
    pub compatibility: Option<Compatibility>,
}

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ServerWork {
    #[default]
    Idle,
    Checking,
    Downloading,
    SavingMode,
    Retrying,
    Installing,
}

impl ServerWork {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Checking => "Checking for updates",
            Self::Downloading => "Downloading update",
            Self::SavingMode => "Saving update settings",
            Self::Retrying => "Requesting retry",
            Self::Installing => "Updating server",
        }
    }
}

/// What `AppState` knows about updates.
pub struct UpdatesState {
    /// The footer popover is open.
    pub open: bool,
    /// The server's own update status (`/api/version/status`), fetched at launch, after each
    /// (re)connect, hourly and when opening the popover; Settings › Server shows the same value.
    pub server_status: Option<UpdateStatusSnapshot>,
    /// Where the server runs (for "Server (Railway)").
    pub server_host: Option<ServerHost>,
    /// The newest stable server release, once looked up (hosted servers, API mismatch).
    pub latest_server: Option<semver::Version>,
    pub server_compatibility: Option<Compatibility>,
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
    pub work: ServerWork,
    pub server_check_error: Option<String>,
    /// Changes when the operator selects a different server.
    pub server_scope_revision: u64,
    /// Prevent a slower background lookup from restoring a pre-deployment snapshot.
    pub(crate) status_revision: u64,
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
    // A reconnect invalidates reads. An installation can span a reconnect to
    // the same profile, but must never continue into another server.
    pub(crate) fn invalidate_server(&mut self, switched: bool) {
        self.server_status = None;
        self.server_host = None;
        self.server_check_error = None;
        self.feedback = None;
        if switched {
            self.server_scope_revision = self.server_scope_revision.wrapping_add(1);
        }
        if switched || self.work != ServerWork::Installing {
            self.status_revision = self.status_revision.wrapping_add(1);
            self.work = ServerWork::Idle;
        }
    }

    pub(crate) fn begin(&mut self, work: ServerWork) -> Option<u64> {
        if self.work != ServerWork::Idle {
            return None;
        }
        self.status_revision = self.status_revision.wrapping_add(1);
        self.work = work;
        self.feedback = None;
        Some(self.status_revision)
    }

    pub(crate) fn finish(&mut self, revision: u64) -> bool {
        if revision != self.status_revision || self.work == ServerWork::Idle {
            return false;
        }
        self.work = ServerWork::Idle;
        true
    }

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
        let (desktop_checker, server_fetcher) = crate::desktop_updates::shared_checkers();
        Self {
            open: false,
            server_status: None,
            server_host: None,
            latest_server: None,
            server_compatibility: None,
            desktop_release: None,
            desktop_checked: false,
            desktop_checking: false,
            desktop_check_error: None,
            app: AppPhase::Idle,
            work: ServerWork::Idle,
            server_check_error: None,
            server_scope_revision: 0,
            status_revision: 0,
            feedback: None,
            server_fetcher,
            desktop_checker,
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
    fn late_reads_cannot_finish_a_new_request_or_clear_its_busy_state() {
        let mut u = UpdatesState::default();
        let old = u.begin(ServerWork::Checking).unwrap();
        u.invalidate_server(true);
        let new = u.begin(ServerWork::Checking).unwrap();
        assert!(!u.finish(old));
        assert_eq!(u.work, ServerWork::Checking);
        assert!(u.finish(new));
        let install = u.begin(ServerWork::Installing).unwrap();
        u.invalidate_server(false);
        assert!(u.begin(ServerWork::Checking).is_none());
        assert!(u.finish(install));
        let old_install = u.begin(ServerWork::Installing).unwrap();
        u.invalidate_server(true);
        assert!(!u.finish(old_install));
        assert_eq!(u.work, ServerWork::Idle);
    }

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
