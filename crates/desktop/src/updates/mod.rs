//! Updates for the two things that update separately: this desktop app and the server it talks
//! to. This module is the data and the decisions (no UI, no gpui):
//!
//! - [`releases`]: the latest stable GitHub releases, fetched through an injectable
//!   [`ReleaseFetcher`] so tests never touch the network;
//! - [`decide`]: which footer state and which popover rows to show, as pure functions;
//! - [`app_action`]: the desktop's own update action (download, verify, open the disk image).
//!
//! `AppState` keeps the live [`UpdatesState`]; `shell::updates` draws it.

pub mod app_action;
pub mod decide;
pub mod releases;

pub use releases::{LatestReleases, ReleaseFetcher, github_fetcher};

use crate::models::UpdateStatusSnapshot;
use crate::models::chat::ServerHost;

/// How often the status and the releases are looked up again while the app runs.
pub const REFRESH_EVERY: std::time::Duration = std::time::Duration::from_secs(60 * 60);

/// Where the desktop's own update stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum AppPhase {
    #[default]
    Idle,
    /// Downloading and verifying the release.
    Working,
    /// The disk image is open (or the release page): the operator finishes the install.
    Handed,
    Failed(String),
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
    /// The latest stable GitHub releases, once looked up.
    pub latest: LatestReleases,
    pub app: AppPhase,
    /// A server request (check, install, retry, mode) is in flight.
    pub server_busy: bool,
    /// A check the operator asked for is running.
    pub checking: bool,
    /// The last note or error from a server action, for Settings › Server.
    pub feedback: Option<(String, bool)>,
    pub fetcher: ReleaseFetcher,
    /// Replaces the placement worked out from the connection. A seam for captures and tests,
    /// which have no real backend process to be "app-bound".
    pub placement_override: Option<decide::ServerPlacement>,
    /// The hourly loop is running.
    pub(crate) loop_started: bool,
}

impl Default for UpdatesState {
    fn default() -> Self {
        Self {
            open: false,
            server_status: None,
            server_host: None,
            latest: LatestReleases::default(),
            app: AppPhase::Idle,
            server_busy: false,
            checking: false,
            feedback: None,
            fetcher: github_fetcher(),
            placement_override: None,
            loop_started: false,
        }
    }
}

/// This app's version.
pub fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
