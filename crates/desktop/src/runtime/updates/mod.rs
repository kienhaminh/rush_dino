//! Desktop app self-update state and compatibility decisions (no UI, no gpui).
//!
//! - [`apply`]: stable desktop release discovery and verified asset downloads;
//! - [`install`]: in-place desktop installation;
//! - [`verify`]: live server compatibility check before installing a desktop update;
//! - [`decide`]: footer state and popover rows as pure functions.

pub mod apply;
pub mod decide;
pub mod install;
pub(crate) mod verify;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::runtime::updates::apply::DesktopRelease;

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

/// How often desktop releases are checked while the app runs.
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

/// Looks for a newer installable desktop release.
pub type DesktopChecker = Arc<dyn Fn() -> DesktopCheckFuture + Send + Sync>;

/// The real lookup: GitHub releases, a platform asset and its SHA-256 digest.
pub fn github_desktop_checker() -> DesktopChecker {
    Arc::new(|| {
        Box::pin(async {
            crate::runtime::updates::apply::check()
                .await
                .map_err(|error| format!("{error:#}"))
        })
    })
}

/// What `AppState` knows about desktop updates.
pub struct UpdatesState {
    /// The footer popover is open.
    pub open: bool,
    /// The newer desktop release with an installable asset for this platform, if any.
    pub desktop_release: Option<DesktopRelease>,
    /// A desktop lookup finished successfully (even if it found nothing).
    pub desktop_checked: bool,
    /// A desktop lookup is running.
    pub desktop_checking: bool,
    /// Why the last desktop lookup failed.
    pub desktop_check_error: Option<String>,
    pub app: AppPhase,
    pub desktop_checker: DesktopChecker,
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
            desktop_release: None,
            desktop_checked: false,
            desktop_checking: false,
            desktop_check_error: None,
            app: AppPhase::Idle,
            desktop_checker: github_desktop_checker(),
            loop_started: false,
        }
    }
}

/// This app's version.
pub fn app_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
