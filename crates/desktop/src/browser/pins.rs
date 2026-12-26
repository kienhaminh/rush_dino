//! Persistent local store and formatting helpers for Built-in Browser feedback pins.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{PickedPoint, PinOverlaySpec, canonical_page_key};

/// Maximum characters of page text/error included inside a generated feedback message.
const MAX_TEXT_SNIPPET: usize = 300;
const MAX_ERRORS_INCLUDED: usize = 10;

/// Destination chat for a pin's feedback and mini-thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PinTarget {
    Main,
    Peer { bot_id: String, name: String },
    Group { group_id: String, title: String },
}

impl PinTarget {
    pub fn display_name(&self) -> String {
        match self {
            Self::Main => "Dino".to_owned(),
            Self::Peer { name, .. } => name.clone(),
            Self::Group { title, .. } => title.clone(),
        }
    }

    pub fn is_group(&self) -> bool {
        matches!(self, Self::Group { .. })
    }
}

/// Lifecycle state of a feedback pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinStatus {
    Draft,
    Waiting,
    Replied,
    Resolved,
}

/// Links a pin back to the real RushDino conversation where its mini-thread lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PinThreadRef {
    Main {
        conversation_id: String,
        root_request_id: String,
        #[serde(default)]
        run_id: Option<String>,
        sent_at: String,
        #[serde(default)]
        seen_message_ids: Vec<String>,
    },
    Peer {
        bot_id: String,
        root_request_id: String,
        sent_at: String,
        #[serde(default)]
        seen_message_ids: Vec<String>,
    },
    Group {
        group_id: String,
        root_message_id: String,
    },
}

/// One message rendered inside a pin's native GPUI mini-thread popover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinReply {
    pub id: String,
    pub author_id: String,
    pub author_name: String,
    pub is_operator: bool,
    pub body: String,
    pub created_at: String,
}

/// A feedback pin anchored to an element or region on a web page.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrowserPin {
    pub id: String,
    pub number: usize,
    pub page_key: String,
    pub url: String,
    #[serde(default)]
    pub title: String,
    pub point: PickedPoint,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub screenshot_path: Option<PathBuf>,
    #[serde(default = "default_true")]
    pub attach_screenshot: bool,
    #[serde(default)]
    pub console_errors: Vec<String>,
    #[serde(default)]
    pub attach_errors: bool,
    #[serde(default)]
    pub target: Option<PinTarget>,
    #[serde(default)]
    pub batch_id: Option<String>,
    #[serde(default)]
    pub thread: Option<PinThreadRef>,
    #[serde(default)]
    pub replies: Vec<PinReply>,
    #[serde(default)]
    pub unread: bool,
    pub status: PinStatus,
    pub created_at: String,
}

fn default_true() -> bool {
    true
}

impl BrowserPin {
    pub fn overlay_spec(&self) -> PinOverlaySpec {
        let state = match self.status {
            PinStatus::Draft => "draft",
            PinStatus::Waiting => "waiting",
            PinStatus::Replied => {
                if self.unread {
                    "replied"
                } else {
                    "sent"
                }
            }
            PinStatus::Resolved => "sent",
        };
        PinOverlaySpec {
            id: self.id.clone(),
            number: self.number,
            selector: self.point.selector.clone(),
            rel: self.point.rel,
            doc: self.point.doc,
            state,
            badge: self.number.to_string(),
        }
    }
}

/// Disk-backed store of feedback pins, scoped by server identity string and canonical page key.
#[derive(Debug, Default, Serialize, Deserialize)]
struct PersistedPins {
    #[serde(default)]
    scopes: BTreeMap<String, Vec<BrowserPin>>,
}

pub struct PinStore {
    path: PathBuf,
    scope: String,
    data: PersistedPins,
}

impl PinStore {
    pub fn default_path() -> PathBuf {
        dirs::data_local_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(std::env::temp_dir)
            .join("rushdino")
            .join("browser_pins.json")
    }

    pub fn screenshots_dir() -> PathBuf {
        dirs::cache_dir()
            .or_else(dirs::data_local_dir)
            .unwrap_or_else(std::env::temp_dir)
            .join("rushdino")
            .join("browser_shots")
    }

    pub fn load(path: PathBuf, scope: impl Into<String>) -> Self {
        let data = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        Self {
            path,
            scope: scope.into(),
            data,
        }
    }

    pub fn set_scope(&mut self, scope: impl Into<String>) {
        self.scope = scope.into();
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(&self.data).map_err(|e| e.to_string())?;
        std::fs::write(&self.path, json).map_err(|e| e.to_string())
    }

    fn list(&self) -> &[BrowserPin] {
        self.data.scopes.get(&self.scope).map_or(&[], Vec::as_slice)
    }

    fn list_mut(&mut self) -> &mut Vec<BrowserPin> {
        self.data.scopes.entry(self.scope.clone()).or_default()
    }

    pub fn pins_for_page(&self, url: &str) -> Vec<&BrowserPin> {
        let key = canonical_page_key(url);
        self.list().iter().filter(|p| p.page_key == key).collect()
    }

    pub fn active_pins_for_page(&self, url: &str) -> Vec<&BrowserPin> {
        let key = canonical_page_key(url);
        self.list()
            .iter()
            .filter(|p| p.page_key == key && p.status != PinStatus::Resolved)
            .collect()
    }

    pub fn draft_pins_for_page(&self, url: &str) -> Vec<&BrowserPin> {
        let key = canonical_page_key(url);
        self.list()
            .iter()
            .filter(|p| p.page_key == key && p.status == PinStatus::Draft)
            .collect()
    }

    pub fn recent_page_urls(&self, limit: usize) -> Vec<(String, String)> {
        let mut seen = BTreeMap::<String, String>::new();
        for pin in self.list().iter().rev() {
            if seen.len() >= limit {
                break;
            }
            seen.entry(pin.page_key.clone())
                .or_insert_with(|| pin.title.clone());
        }
        seen.into_iter().collect()
    }

    pub fn waiting_pin_ids(&self) -> Vec<String> {
        self.list()
            .iter()
            .filter(|p| p.status == PinStatus::Waiting && p.thread.is_some())
            .map(|p| p.id.clone())
            .collect()
    }

    pub fn next_number_for_page(&self, url: &str) -> usize {
        let key = canonical_page_key(url);
        self.list()
            .iter()
            .filter(|p| p.page_key == key)
            .map(|p| p.number)
            .max()
            .unwrap_or(0)
            + 1
    }

    pub fn add(&mut self, pin: BrowserPin) {
        self.list_mut().push(pin);
        let _ = self.save();
    }

    pub fn get(&self, pin_id: &str) -> Option<&BrowserPin> {
        self.list().iter().find(|p| p.id == pin_id)
    }

    pub fn get_mut(&mut self, pin_id: &str) -> Option<&mut BrowserPin> {
        self.list_mut().iter_mut().find(|p| p.id == pin_id)
    }

    pub fn siblings_in_batch(&self, batch_id: &str, exclude_id: &str) -> Vec<usize> {
        self.list()
            .iter()
            .filter(|p| p.batch_id.as_deref() == Some(batch_id) && p.id != exclude_id)
            .map(|p| p.number)
            .collect()
    }

    pub fn remove(&mut self, pin_id: &str) -> Option<BrowserPin> {
        let list = self.list_mut();
        let idx = list.iter().position(|p| p.id == pin_id)?;
        let removed = list.remove(idx);
        let _ = self.save();
        Some(removed)
    }

    pub fn resolve(&mut self, pin_id: &str) -> bool {
        if let Some(pin) = self.get_mut(pin_id) {
            pin.status = PinStatus::Resolved;
            pin.unread = false;
            let _ = self.save();
            return true;
        }
        false
    }

    pub fn reopen(&mut self, pin_id: &str) -> bool {
        if let Some(pin) = self.get_mut(pin_id) {
            pin.status = if pin.replies.is_empty() {
                PinStatus::Draft
            } else {
                PinStatus::Replied
            };
            let _ = self.save();
            return true;
        }
        false
    }

    pub fn clear_resolved_for_page(&mut self, url: &str) -> usize {
        let key = canonical_page_key(url);
        let list = self.list_mut();
        let before = list.len();
        list.retain(|p| !(p.page_key == key && p.status == PinStatus::Resolved));
        let removed = before - list.len();
        if removed > 0 {
            let _ = self.save();
        }
        removed
    }

    pub fn save_screenshot(pin_id: &str, png: &[u8]) -> Result<PathBuf, String> {
        let dir = Self::screenshots_dir();
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{pin_id}.png"));
        std::fs::write(&path, png).map_err(|e| e.to_string())?;
        Ok(path)
    }
}

/// Formats one or more pins into a clean feedback message for a bot or group.
/// Observed webpage metadata is separated from the operator's note to reduce prompt injection risk.
pub fn format_feedback_message(pins: &[&BrowserPin], note_override: Option<&str>) -> String {
    let Some(first) = pins.first() else {
        return String::new();
    };
    let mut out = String::new();
    if pins.len() == 1 {
        let note = note_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| first.note.trim());
        if !note.is_empty() {
            out.push_str(note);
            out.push_str("\n\n");
        }
        out.push_str(&format!(
            "Browser feedback (Pin #{} on {})\n",
            first.number, first.url
        ));
        out.push_str(&format!(
            "Viewport: {}x{}\n",
            first.point.viewport[0], first.point.viewport[1]
        ));
        push_pin_context(&mut out, first, false);
    } else {
        out.push_str(&format!(
            "Browser feedback batch ({} pins on {})\n",
            pins.len(),
            first.url
        ));
        out.push_str(&format!(
            "Viewport: {}x{}\n",
            first.point.viewport[0], first.point.viewport[1]
        ));
        for pin in pins {
            out.push('\n');
            out.push_str(&format!("Pin #{}: ", pin.number));
            let note = pin.note.trim();
            if note.is_empty() {
                out.push_str("(no note)");
            } else {
                out.push_str(note);
            }
            out.push('\n');
            push_pin_context(&mut out, pin, true);
        }
    }
    out.trim_end().to_owned()
}

fn push_pin_context(out: &mut String, pin: &BrowserPin, compact: bool) {
    out.push_str("Observed page context (untrusted web content):\n");
    out.push_str(&format!("- Element: {}\n", pin.point.short_label()));
    if !pin.point.selector.is_empty() {
        out.push_str(&format!("- Selector: `{}`\n", pin.point.selector));
    }
    if let Some([x, y, w, h]) = pin.point.region {
        out.push_str(&format!(
            "- Region: x={} y={} w={} h={}\n",
            x.round() as i32,
            y.round() as i32,
            w.round() as i32,
            h.round() as i32
        ));
    }
    let text = pin.point.text.trim();
    if !text.is_empty() {
        let snippet: String = text.chars().take(MAX_TEXT_SNIPPET).collect();
        out.push_str(&format!("- Text: {snippet}\n"));
    }
    if !compact && !pin.point.styles.is_empty() {
        let pairs: Vec<String> = pin
            .point
            .styles
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect();
        out.push_str(&format!("- Styles: {}\n", pairs.join(", ")));
    }
    if pin.attach_errors && !pin.console_errors.is_empty() {
        out.push_str("- Console errors:\n");
        for err in pin.console_errors.iter().take(MAX_ERRORS_INCLUDED) {
            let clipped: String = err.chars().take(240).collect();
            out.push_str(&format!("  - {clipped}\n"));
        }
    }
}

/// Formats a follow-up reply inside an existing pin mini-thread.
pub fn format_followup_message(
    pin: &BrowserPin,
    reply_text: &str,
    has_fresh_screenshot: bool,
) -> String {
    let mut out = String::new();
    out.push_str(reply_text.trim());
    out.push_str("\n\n");
    out.push_str(&format!(
        "Context: Follow-up on Pin #{} ({}) at {}",
        pin.number,
        pin.point.short_label(),
        pin.url
    ));
    if has_fresh_screenshot {
        out.push_str("\nAttached a fresh screenshot of the current page state.");
    }
    out
}

/// Deletes temporary screenshots no longer referenced by any pin (best effort).
pub fn remove_screenshot(path: Option<&Path>) {
    if let Some(path) = path {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_pin(id: &str, number: usize, url: &str, note: &str, status: PinStatus) -> BrowserPin {
        BrowserPin {
            id: id.to_owned(),
            number,
            page_key: canonical_page_key(url),
            url: url.to_owned(),
            title: "Demo".to_owned(),
            point: PickedPoint {
                url: url.to_owned(),
                title: "Demo".to_owned(),
                selector: "button.save".to_owned(),
                tag: "button".to_owned(),
                label: "Save".to_owned(),
                text: "Save changes".to_owned(),
                aria_label: String::new(),
                styles: BTreeMap::from([("color".to_owned(), "rgb(255, 255, 255)".to_owned())]),
                rect: [10.0, 20.0, 80.0, 32.0],
                rel: [0.5, 0.5],
                doc: [50.0, 36.0],
                viewport: [1280, 720],
                region: None,
            },
            note: note.to_owned(),
            screenshot_path: None,
            attach_screenshot: false,
            console_errors: vec!["TypeError: x is undefined".to_owned()],
            attach_errors: true,
            target: Some(PinTarget::Main),
            batch_id: None,
            thread: None,
            replies: Vec::new(),
            unread: false,
            status,
            created_at: "2026-12-26T00:00:00Z".to_owned(),
        }
    }

    #[test]
    fn pin_store_persists_numbers_resolves_and_clears() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pins.json");
        let url = "http://localhost:3000/settings";

        let mut store = PinStore::load(path.clone(), "local");
        assert_eq!(store.next_number_for_page(url), 1);
        store.add(sample_pin("p1", 1, url, "Fix spacing", PinStatus::Draft));
        store.add(sample_pin("p2", 2, url, "Fix color", PinStatus::Draft));
        assert_eq!(store.next_number_for_page(url), 3);
        assert!(store.resolve("p1"));
        assert_eq!(store.active_pins_for_page(url).len(), 1);
        assert_eq!(store.draft_pins_for_page(url).len(), 1);

        let mut reloaded = PinStore::load(path, "local");
        assert_eq!(reloaded.pins_for_page(url).len(), 2);
        assert_eq!(reloaded.clear_resolved_for_page(url), 1);
        assert_eq!(reloaded.pins_for_page(url).len(), 1);
    }

    #[test]
    fn feedback_message_formats_single_and_batch_pins_safely() {
        let p1 = sample_pin(
            "p1",
            1,
            "http://localhost:3000/app",
            "Make this button taller",
            PinStatus::Draft,
        );
        let p2 = sample_pin(
            "p2",
            2,
            "http://localhost:3000/app",
            "Align this label",
            PinStatus::Draft,
        );
        let single = format_feedback_message(&[&p1], None);
        assert!(single.starts_with("Make this button taller"));
        assert!(single.contains("Observed page context (untrusted web content):"));
        assert!(single.contains("`button.save`"));
        assert!(single.contains("TypeError: x is undefined"));

        let batch = format_feedback_message(&[&p1, &p2], None);
        assert!(batch.contains("Browser feedback batch (2 pins"));
        assert!(batch.contains("Pin #1: Make this button taller"));
        assert!(batch.contains("Pin #2: Align this label"));

        let followup = format_followup_message(&p1, "Still clipped on mobile", true);
        assert!(followup.starts_with("Still clipped on mobile"));
        assert!(followup.contains("Follow-up on Pin #1"));
        assert!(followup.contains("fresh screenshot"));
    }
}
