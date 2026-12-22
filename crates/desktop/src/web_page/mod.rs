//! A page of My Space as it runs: in a web view inside the app's window, or out of sight when a
//! bot looks at it.
//!
//! The page runs its own scripts but reaches nothing outside itself: the only things it can load
//! are the files beside it ([`PageFiles`]), over a scheme of the app's own that gives every page a
//! separate origin. A content rule list blocks every other load, a policy header says the same to
//! the page, nothing it stores outlives it, and it cannot leave its own address. The app's script
//! runs in a world of its own, so the page can neither see nor imitate what it reports.
//!
//! Only macOS runs pages. Elsewhere a page opens as its source.

use crate::client::PageFiles;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::{WebPage, with_rules};

/// Whether this computer can run pages.
pub const RUNS: bool = cfg!(target_os = "macos");

/// What a page says while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEvent {
    /// It has loaded, or loaded again.
    Loaded,
    /// A script failed, or something it asked for was not there or not allowed.
    Problem(String),
    /// The user followed a link out of it.
    Link(String),
    /// The user followed a link to another file beside it.
    Page(String),
    /// Its process stopped, so it shows nothing any more.
    Stopped,
}

/// The window a bot looks at a page in, in CSS pixels, scrolled down by `top`.
#[derive(Debug, Clone, Copy)]
pub struct LookAt {
    pub width: u32,
    pub height: u32,
    pub top: u32,
}

/// What a bot saw.
#[derive(Debug, Clone)]
pub struct Seen {
    /// A PNG of the window.
    pub picture: Vec<u8>,
    pub page_height: u32,
    pub problems: Vec<String>,
}

/// Problems told of one page; the rest say nothing new.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MAX_PROBLEMS: usize = 20;

/// Runs the page called `name` out of sight and takes its picture. Call from the app's Tokio
/// runtime.
pub async fn look(
    files: PageFiles,
    name: String,
    text: String,
    at: LookAt,
) -> Result<Seen, String> {
    #[cfg(target_os = "macos")]
    return mac::look(files, name, text, at).await;
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (files, name, text, at);
        Err("Pages run only in the macOS app".to_owned())
    }
}
