//! A page of My Space as it runs: in a web view inside the app's window, or out of sight when a
//! bot looks at it.
//!
//! The page runs its own scripts but reaches no network: the only things it can load are files of
//! My Space ([`PageFiles`]), over a scheme of the app's own that gives every page a separate
//! origin. A content rule list blocks every other load, a policy header says the same to the page,
//! and it cannot leave its own address. The app's script runs in a world of its own, so the page
//! can neither see nor imitate what it reports.
//!
//! What a page keeps, and what it asks of the user's connectors and the bot, goes through the app
//! ([`PageHost`]): `page.js` gives it a `localStorage` kept in a file beside it, and `rush`. A
//! frame of a canvas has neither.
//!
//! Only macOS runs pages. Elsewhere a page opens as its source.

use crate::client::{PageFiles, PageHost};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::{WebPage, appearance, with_rules};

/// Whether this computer can run pages.
pub const RUNS: bool = cfg!(target_os = "macos");

/// What runs as a page.
pub struct PageSource {
    files: PageFiles,
    /// Its path among the files, which others are found from.
    name: String,
    host: Option<PageHost>,
}

impl PageSource {
    /// A page of My Space.
    pub fn page(host: PageHost) -> Self {
        Self {
            files: host.files(),
            name: host.page().to_owned(),
            host: Some(host),
        }
    }

    /// A frame of a canvas, which keeps nothing and asks for nothing.
    pub fn frame(files: PageFiles, name: String) -> Self {
        Self {
            files,
            name,
            host: None,
        }
    }
}

/// What a page says while it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEvent {
    /// It starts, or starts again.
    Started,
    /// It has loaded, or loaded again.
    Loaded,
    /// A script failed, or something it asked for was not there or not allowed.
    Problem(String),
    /// The user followed a link out of it.
    Link(String),
    /// The user followed a link to another of the files it can load, by its path among them.
    File(String),
    /// What the app's own script beside a canvas board or an Office file tells it, as JSON.
    Board(String),
    /// Its process stopped, so it shows nothing any more.
    Stopped,
}

/// The window a page is looked at in, in CSS pixels, scrolled down by `top`.
#[derive(Debug, Clone, Copy)]
pub struct LookAt {
    pub width: u32,
    pub height: u32,
    pub top: u32,
    /// How large the picture is beside the window.
    pub scale: f64,
    /// The picture has as many pixels as that on every screen, not more on a sharper one.
    pub exact: bool,
    /// What the page gets to draw itself after it has loaded.
    pub settle: std::time::Duration,
    pub take: Take,
}

/// What is made of a page out of sight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Take {
    /// A PNG of the window.
    Picture,
    /// A PDF with all of it on one page.
    Sheet,
    /// A PDF of A4 pages, for a page as wide as they are ([`PAPER_WIDTH`]).
    Paper,
    /// A PNG of the window without its words, and what these say, as JSON.
    Words,
}

/// An A4 page in points.
const PAPER: (f64, f64) = (595.0, 842.0);
pub const PAPER_WIDTH: u32 = PAPER.0 as u32;

impl LookAt {
    /// As a bot sees a page: at its own size, once it has settled.
    pub fn window(width: u32, height: u32, top: u32) -> Self {
        Self {
            width,
            height,
            top,
            scale: 1.0,
            exact: false,
            settle: std::time::Duration::from_millis(500),
            take: Take::Picture,
        }
    }

    /// For a small picture among others, which is soon followed by another.
    pub fn picture(scale: f64) -> Self {
        Self {
            scale,
            settle: std::time::Duration::from_millis(150),
            ..Self::window(1, 1, 0)
        }
    }

    /// The width of the picture.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn across(&self) -> f64 {
        (f64::from(self.width) * self.scale).max(1.0)
    }
}

/// A file's path as an address names it.
pub fn encoded(path: &str) -> String {
    path.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'/' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A colour as a page names it.
pub fn css(color: gpui::Hsla) -> String {
    let color = gpui::Rgba::from(color);
    let byte = |part: f32| (part * 255.0).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        byte(color.r),
        byte(color.g),
        byte(color.b),
        byte(color.a)
    )
}

/// What a bot saw.
#[derive(Debug, Clone)]
pub struct Seen {
    /// The picture or the PDF that was taken.
    pub picture: Vec<u8>,
    /// What the app read out of the page, as JSON: the words that are not in the picture, or the
    /// pictures that a document on paper goes without.
    pub told: Option<String>,
    pub page_height: u32,
    pub problems: Vec<String>,
}

/// Problems told of one page or frame until its text changes; the rest say nothing new.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MAX_PROBLEMS: usize = 20;

/// Runs a page out of sight with this `text` and takes its picture. Call from the app's Tokio
/// runtime.
pub async fn look(source: PageSource, text: String, at: LookAt) -> Result<Seen, String> {
    #[cfg(target_os = "macos")]
    return mac::look(source, text, at).await;
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (source.files, source.name, source.host, text, at);
        Err("Pages run only in the macOS app".to_owned())
    }
}

/// Binds PDFs of a page each into one.
pub fn bind(pages: Vec<Vec<u8>>) -> Result<Vec<u8>, String> {
    #[cfg(target_os = "macos")]
    return mac::bind(&pages);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pages;
        Err("Pages run only in the macOS app".to_owned())
    }
}
