//! Built-in Browser runtime for browsing live web pages and placing element-anchored feedback
//! pins for RushDino bots and groups.
//!
//! Strictly isolated from My Space pages (`crate::runtime::sandbox`): it never installs the `rushpage://`
//! scheme, never reads `PageFiles`, never injects `window.rush`, and blocks access to RushDino's
//! own local API server port when connected to a loopback server.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

pub mod pins;

#[cfg(target_os = "macos")]
mod cef_runtime;
#[cfg(target_os = "macos")]
mod cef_tab;
#[cfg(target_os = "macos")]
pub use cef_runtime::{init_runtime, pump_events, shutdown};
#[cfg(target_os = "macos")]
pub use cef_tab::BrowserTab;

#[cfg(not(target_os = "macos"))]
pub fn init_runtime() -> Result<(), String> {
    Ok(())
}
#[cfg(not(target_os = "macos"))]
pub fn pump_events() {}
#[cfg(not(target_os = "macos"))]
pub fn shutdown() {}

/// Whether this computer supports the embedded Built-in Browser.
pub const AVAILABLE: bool = cfg!(target_os = "macos");

/// Information about a picked element or dragged region on a live web page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PickedPoint {
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub selector: String,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub aria_label: String,
    #[serde(default)]
    pub styles: BTreeMap<String, String>,
    /// Element bounding box in CSS pixels: `[x, y, width, height]`.
    pub rect: [f64; 4],
    /// Relative anchor coordinates inside `rect` in `0.0..=1.0`.
    pub rel: [f64; 2],
    /// Document-relative fallback coordinates: `[x + scrollX, y + scrollY]`.
    pub doc: [f64; 2],
    /// Viewport dimensions in CSS pixels: `[width, height]`.
    pub viewport: [u32; 2],
    /// Optional dragged region in CSS pixels: `[x, y, width, height]`.
    #[serde(default)]
    pub region: Option<[f64; 4]>,
}

impl PickedPoint {
    /// Short human-readable summary of the picked target (no separator dots).
    pub fn short_label(&self) -> String {
        let tag = if self.tag.is_empty() {
            "element"
        } else {
            &self.tag
        };
        let label = self.label.trim();
        if label.is_empty() || label.eq_ignore_ascii_case(tag) {
            format!("<{tag}>")
        } else {
            let clipped: String = label.chars().take(48).collect();
            format!("<{tag}> \"{clipped}\"")
        }
    }
}

/// Minimal visual data sent into the isolated `inspector.js` world so pins track elements at
/// 60fps without ever exposing chat text or bot replies to WebKit.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PinOverlaySpec {
    pub id: String,
    pub number: usize,
    pub selector: String,
    pub rel: [f64; 2],
    pub doc: [f64; 2],
    /// `"draft"`, `"waiting"`, `"replied"`, or `"sent"`.
    pub state: &'static str,
    pub badge: String,
}

/// Events emitted by a running browser tab.
pub enum BrowserEvent {
    Navigated {
        url: String,
        title: String,
        can_go_back: bool,
        can_go_forward: bool,
        is_loading: bool,
        progress: f64,
    },
    PageError(String),
    SelectionChanged(String),
    PointPicked(Box<PickedPoint>),
    PinClicked {
        pin_id: String,
        x: f64,
        y: f64,
    },
    PinPosition {
        pin_id: String,
        x: f64,
        y: f64,
        visible: bool,
    },
    OpenUrlInNewTab(String),
    DownloadFinished {
        filename: String,
        path: PathBuf,
    },
    DownloadFailed(String),
    ProcessTerminated,
}

/// Normalizes user input from the address bar into a safe `http://` or `https://` URL.
/// Rejects `javascript:`, `file:`, `data:`, and other non-web schemes.
pub fn normalize_url(input: &str) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("javascript:")
        || lower.starts_with("file:")
        || lower.starts_with("data:")
        || lower.starts_with("vbscript:")
        || lower.starts_with("about:")
    {
        return None;
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return reqwest::Url::parse(trimmed)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"))
            .map(|u| u.to_string());
    }
    if is_loopback_input(&lower) {
        let candidate = format!("http://{trimmed}");
        return reqwest::Url::parse(&candidate).ok().map(|u| u.to_string());
    }
    // Treat single tokens containing a dot as domain names (no whitespace).
    if !trimmed.chars().any(char::is_whitespace) && trimmed.contains('.') {
        let candidate = format!("https://{trimmed}");
        if let Ok(parsed) = reqwest::Url::parse(&candidate)
            && parsed.host_str().is_some_and(|h| h.contains('.'))
        {
            return Some(parsed.to_string());
        }
    }
    // Otherwise search Google with percent-encoded query.
    let encoded = percent_encode_query(trimmed);
    Some(format!("https://www.google.com/search?q={encoded}"))
}

fn is_loopback_input(lower: &str) -> bool {
    lower == "localhost"
        || lower.starts_with("localhost:")
        || lower.starts_with("localhost/")
        || lower.starts_with("127.0.0.1")
        || lower.starts_with("[::1]")
}

fn percent_encode_query(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    for byte in query.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte));
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Returns a canonical key (`scheme://host[:port]/path`) for storing and re-attaching pins
/// across page reloads while ignoring `#hash` fragments and trailing slashes (except root).
pub fn canonical_page_key(url: &str) -> String {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return url.trim().to_owned();
    };
    let scheme = parsed.scheme().to_ascii_lowercase();
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return url.trim().to_owned();
    };
    let port_part = match parsed.port() {
        Some(port) => format!(":{port}"),
        None => String::new(),
    };
    let raw_path = parsed.path();
    let path = if raw_path.len() > 1 {
        raw_path.trim_end_matches('/')
    } else if raw_path.is_empty() {
        "/"
    } else {
        raw_path
    };
    format!("{scheme}://{host}{port_part}{path}")
}

/// Returns the loopback port of RushDino's API server, if `api_url` points to localhost.
pub fn loopback_api_port(api_url: Option<&str>) -> Option<u16> {
    let parsed = reqwest::Url::parse(api_url?.trim()).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let is_loopback = matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1" | "[::1]");
    if !is_loopback {
        return None;
    }
    parsed.port_or_known_default()
}

/// Returns `true` when `url_str` targets RushDino's own loopback API server port.
pub fn url_is_blocked_api(url_str: &str, blocked_port: Option<u16>) -> bool {
    let Some(blocked) = blocked_port else {
        return false;
    };
    loopback_api_port(Some(url_str)) == Some(blocked)
}

/// Returns `true` when a top-level browser navigation scheme is permitted.
pub fn url_scheme_allowed(url_str: &str) -> bool {
    let lower = url_str.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("about:")
        || lower.starts_with("blob:")
        || lower.starts_with("data:")
        || lower.starts_with("devtools:")
        || lower.starts_with("chrome-extension:")
}

/// Draws a crisp accent/red rectangle around the picked element or region on a PNG snapshot.
pub fn annotate_screenshot(
    png_bytes: &[u8],
    viewport: [u32; 2],
    rect: Option<[f64; 4]>,
    region: Option<[f64; 4]>,
) -> Result<Vec<u8>, String> {
    let target = region.or(rect);
    let Some([x, y, w, h]) = target.filter(|r| r[2] > 0.5 && r[3] > 0.5) else {
        return Ok(png_bytes.to_vec());
    };
    let mut rgba = image::load_from_memory(png_bytes)
        .map_err(|e| format!("Could not decode screenshot: {e}"))?
        .to_rgba8();
    let img_w = rgba.width();
    let img_h = rgba.height();
    let vw = f64::from(viewport[0].max(1));
    let vh = f64::from(viewport[1].max(1));
    let sx = f64::from(img_w) / vw;
    let sy = f64::from(img_h) / vh;

    let pad = 3.0;
    let left = ((x - pad) * sx).round().clamp(0.0, f64::from(img_w - 1)) as u32;
    let top = ((y - pad) * sy).round().clamp(0.0, f64::from(img_h - 1)) as u32;
    let right = ((x + w + pad) * sx)
        .round()
        .clamp(f64::from(left), f64::from(img_w - 1)) as u32;
    let bottom = ((y + h + pad) * sy)
        .round()
        .clamp(f64::from(top), f64::from(img_h - 1)) as u32;

    let stroke = (3.0 * sx.min(sy)).round().clamp(2.0, 6.0) as u32;
    let color = image::Rgba([239, 68, 68, 255]);
    for t in 0..stroke {
        let ty_top = top.saturating_add(t).min(img_h - 1);
        let ty_bot = bottom.saturating_sub(t).min(img_h - 1);
        for px_x in left..=right {
            rgba.put_pixel(px_x, ty_top, color);
            rgba.put_pixel(px_x, ty_bot, color);
        }
        let tx_left = left.saturating_add(t).min(img_w - 1);
        let tx_right = right.saturating_sub(t).min(img_w - 1);
        for px_y in top..=bottom {
            rgba.put_pixel(tx_left, px_y, color);
            rgba.put_pixel(tx_right, px_y, color);
        }
    }

    let mut out = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut out);
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| format!("Could not encode annotated screenshot: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_url_handles_web_loopback_domains_search_and_blocks_unsafe_schemes() {
        assert_eq!(
            normalize_url("https://example.com/path?a=1"),
            Some("https://example.com/path?a=1".to_owned())
        );
        assert_eq!(
            normalize_url("localhost:3000"),
            Some("http://localhost:3000/".to_owned())
        );
        assert_eq!(
            normalize_url("127.0.0.1:5173/app"),
            Some("http://127.0.0.1:5173/app".to_owned())
        );
        assert_eq!(
            normalize_url("rushdino.app"),
            Some("https://rushdino.app/".to_owned())
        );
        assert_eq!(
            normalize_url("rust gpui native view"),
            Some("https://www.google.com/search?q=rust+gpui+native+view".to_owned())
        );
        for blocked in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,hi",
            "   ",
        ] {
            assert_eq!(normalize_url(blocked), None, "should reject {blocked}");
        }
    }

    #[test]
    fn canonical_page_key_strips_hash_query_and_trailing_slash() {
        assert_eq!(
            canonical_page_key("https://Example.COM/docs/start/?ref=1#intro"),
            "https://example.com/docs/start"
        );
        assert_eq!(
            canonical_page_key("http://localhost:3000/"),
            "http://localhost:3000/"
        );
        assert_eq!(
            canonical_page_key("http://localhost:3000#top"),
            "http://localhost:3000/"
        );
    }

    #[test]
    fn url_is_blocked_api_targets_only_loopback_api_port() {
        let port = loopback_api_port(Some("http://127.0.0.1:4321"));
        assert_eq!(port, Some(4321));
        assert!(url_is_blocked_api("http://127.0.0.1:4321/api/health", port));
        assert!(url_is_blocked_api("http://localhost:4321/api/chats", port));
        assert!(url_is_blocked_api("http://[::1]:4321/", port));
        assert!(!url_is_blocked_api("http://localhost:5173/", port));
        assert!(!url_is_blocked_api("https://example.com:4321/", port));
        assert!(loopback_api_port(Some("https://api.rushdino.app")).is_none());
        assert!(loopback_api_port(None).is_none());
    }

    #[test]
    fn url_scheme_allowed_accepts_web_and_rejects_local_or_js_schemes() {
        for ok in [
            "https://example.com",
            "http://localhost:3000",
            "about:blank",
            "blob:https://example.com/123",
            "data:text/html,hi",
        ] {
            assert!(url_scheme_allowed(ok), "should allow {ok}");
        }
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "vbscript:x"] {
            assert!(!url_scheme_allowed(bad), "should reject {bad}");
        }
    }

    #[test]
    fn annotate_screenshot_draws_visible_border_pixels() {
        let img = image::RgbaImage::from_pixel(200, 100, image::Rgba([255, 255, 255, 255]));
        let mut raw = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut raw), image::ImageFormat::Png)
            .unwrap();
        let annotated =
            annotate_screenshot(&raw, [200, 100], Some([40.0, 20.0, 60.0, 30.0]), None).unwrap();
        let decoded = image::load_from_memory(&annotated).unwrap().to_rgba8();
        let pixel = decoded.get_pixel(37, 17);
        assert_eq!(pixel[0], 239);
        assert_eq!(pixel[1], 68);
        assert_eq!(pixel[2], 68);
    }
}
