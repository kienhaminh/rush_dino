//! Enter transitions for transcript rows: newly arriving messages expand their layout height
//! smoothly from `0 -> H` so the bottom-aligned stack pushes upward in sync with `opacity` and a
//! subtle inner lift. Optimistic-to-server row swaps inherit the active reveal state without
//! restarting or snapping. GPUI and `theme::motion_allowed` skip motion under `reduce_motion` and
//! `visual-snapshot` builds.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, ContentMask, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, ParentElement as _, Pixels, Point, SharedString,
    Style, Styled as _, Window, div, px, relative, size,
};

use crate::theme::{
    DAY_DIVIDER_ENTER, RECEIVED_MESSAGE_ENTER, ROW_ENTER_WINDOW, RowEnter, SENT_MESSAGE_ENTER,
    ease_out_quart, motion_allowed, send_progress,
};
use crate::views::chat::transcript::TranscriptRow;

/// Only pace new replies at the end of an open chat. The transcript remains
/// authoritative, so edits, deletions and older pages need no queue of copies.
#[derive(Default)]
pub(crate) struct ReplyPacer {
    initialized: bool,
    pub(super) last_visible: Option<String>,
    pub(super) upcoming: Option<(String, String)>,
    next: Option<Instant>,
    pub(crate) wake_at: Option<Instant>,
}

impl ReplyPacer {
    pub(crate) fn visible(
        &mut self,
        ids: &[&str],
        now: Instant,
        markdown: impl Fn(usize) -> String,
    ) -> usize {
        self.upcoming = None;
        self.wake_at = None;
        let previous = self
            .last_visible
            .as_deref()
            .and_then(|id| ids.iter().rposition(|&item| item == id));
        let mut count = previous.map_or(0, |i| i + 1);
        if previous.is_none() {
            self.next = None;
        }
        if !self.initialized {
            count = ids.len();
            self.initialized = true;
        } else if count < ids.len() && self.next.is_none_or(|at| now >= at) {
            let gap = if super::bubbles::attachments_only(&markdown(count)) {
                600
            } else {
                900
            };
            self.next = Some(now + Duration::from_millis(gap));
            count += 1;
        }
        if count < ids.len() {
            self.wake_at = self.next;
            self.upcoming = Some((ids[count].to_owned(), markdown(count)));
        }
        self.last_visible = ids[..count].last().map(|id| (*id).to_owned());
        count
    }
}

/// How a new row enters the transcript.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EnterMotion {
    /// The operator's own message: rises smoothly into the stack.
    Sent,
    /// A bot's reply, note, notice or request: expands smoothly into place.
    Received,
    /// A day divider: fades and opens gently with the message it introduces.
    Divider,
}

impl EnterMotion {
    pub(crate) fn for_row(row: &TranscriptRow) -> Option<Self> {
        match row {
            TranscriptRow::LoadOlder { .. } => None,
            TranscriptRow::DayDivider(_) => Some(Self::Divider),
            TranscriptRow::MainUserTurn { .. } | TranscriptRow::PeerOperatorMessage { .. } => {
                Some(Self::Sent)
            }
            TranscriptRow::MainAgentTurn { .. }
            | TranscriptRow::PeerBotReply { .. }
            | TranscriptRow::FailedRun { .. }
            | TranscriptRow::PendingInputRequest { .. } => Some(Self::Received),
        }
    }

    /// The entrance's timing, from the theme.
    fn timing(self) -> RowEnter {
        match self {
            Self::Sent => SENT_MESSAGE_ENTER,
            Self::Received => RECEIVED_MESSAGE_ENTER,
            Self::Divider => DAY_DIVIDER_ENTER,
        }
    }

    pub(crate) fn duration(self) -> Duration {
        self.timing().duration
    }

    /// `(opacity, y offset in px)` at eased progress `t` (`0.0..=1.0`).
    pub(crate) fn frame(self, t: f32) -> (f32, f32) {
        let t = t.clamp(0.0, 1.0);
        let timing = self.timing();
        let opacity = (t / timing.fade_share).min(1.0);
        (opacity, (1.0 - t) * timing.rise)
    }

    /// `(height_progress, opacity, y_offset, finished)` for `elapsed` time since the row entered.
    pub(crate) fn sample(self, elapsed: Duration) -> (f32, f32, f32, bool) {
        let duration_secs = self.duration().as_secs_f32();
        let raw_t = if duration_secs <= f32::EPSILON {
            1.0
        } else {
            (elapsed.as_secs_f32() / duration_secs).clamp(0.0, 1.0)
        };
        let eased = match self {
            Self::Sent | Self::Divider => send_progress(raw_t),
            Self::Received => ease_out_quart(raw_t),
        };
        let (opacity, y_offset) = self.frame(eased);
        (eased, opacity, y_offset, raw_t >= 1.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EnterEntry {
    pub(crate) started_at: Instant,
    pub(crate) reveal_id: u64,
}

/// Keys of rows that appeared since the last sync, with when they appeared and a stable reveal ID.
/// Rows that were already on screen (same key) never count as new.
#[derive(Default)]
pub(crate) struct EnteringRows {
    started: HashMap<String, EnterEntry>,
    next_reveal_id: u64,
}

impl EnteringRows {
    /// Marks keys in `new_keys` that were not in `old_keys`, and forgets marks past their window.
    /// Older history loaded above the rows already shown stays still: only keys after the first
    /// row that was already on screen count. Optimistic rows replaced by server IDs inherit any
    /// active enter entry seamlessly.
    pub(crate) fn note_sync(&mut self, old_keys: &[String], new_keys: &[String], now: Instant) {
        self.started
            .retain(|_, entry| now.saturating_duration_since(entry.started_at) < ROW_ENTER_WINDOW);
        let old: HashSet<&str> = old_keys.iter().map(String::as_str).collect();
        let new_set: HashSet<&str> = new_keys.iter().map(String::as_str).collect();
        let mut replaced_optimistic: HashMap<&str, Vec<Option<EnterEntry>>> = HashMap::new();
        for old_key in old_keys {
            if !new_set.contains(old_key.as_str())
                && let Some((prefix, _)) = old_key.split_once("optimistic-")
            {
                let prev = self.started.remove(old_key);
                replaced_optimistic.entry(prefix).or_default().push(prev);
            }
        }
        let first_kept = new_keys
            .iter()
            .position(|k| old.contains(k.as_str()))
            .unwrap_or(0);
        for key in &new_keys[first_kept..] {
            if !old.contains(key.as_str()) {
                if !key.contains("optimistic-")
                    && let Some((_, entries)) = replaced_optimistic
                        .iter_mut()
                        .find(|(prefix, entries)| !entries.is_empty() && key.starts_with(**prefix))
                {
                    if let Some(prev_entry) = entries.remove(0) {
                        self.started.insert(key.clone(), prev_entry);
                    }
                    continue;
                }
                let reveal_id = self.next_reveal_id;
                self.next_reveal_id = self.next_reveal_id.wrapping_add(1);
                self.started.entry(key.clone()).or_insert(EnterEntry {
                    started_at: now,
                    reveal_id,
                });
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.started.clear();
    }

    pub(crate) fn entry(&self, key: &str, now: Instant) -> Option<EnterEntry> {
        self.started
            .get(key)
            .copied()
            .filter(|entry| now.saturating_duration_since(entry.started_at) < ROW_ENTER_WINDOW)
    }

    pub(crate) fn is_animating(&self, key: &str, motion: EnterMotion, now: Instant) -> bool {
        self.entry(key, now).is_some_and(|entry| {
            now.saturating_duration_since(entry.started_at) < motion.duration()
        })
    }

    #[cfg(test)]
    pub(crate) fn is_entering(&self, key: &str, now: Instant) -> bool {
        self.entry(key, now).is_some()
    }
}

/// A measured, clipped vertical reveal that expands layout height smoothly (`0 -> H`) without
/// invoking `layout_as_root` inside GPUI's `request_measured_layout` pass.
pub(crate) struct StackPushReveal {
    id: ElementId,
    progress: f32,
    slide_y: f32,
    child: AnyElement,
}

#[derive(Clone, Copy, Default)]
struct RevealState {
    height: Option<Pixels>,
}

impl StackPushReveal {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        progress: f32,
        slide_y: f32,
        child: AnyElement,
    ) -> Self {
        Self {
            id: id.into(),
            progress: progress.clamp(0.0, 1.0),
            slide_y,
            child,
        }
    }
}

impl Element for StackPushReveal {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let height = window.with_element_state(
            global_id.expect("StackPushReveal must have an id"),
            |state: Option<RevealState>, _| {
                let state = state.unwrap_or_default();
                (state.height, state)
            },
        );
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = match height {
            None => px(0.0).into(),
            Some(h) => (h * self.progress).into(),
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let measured = self.child.layout_as_root(
            size(
                AvailableSpace::Definite(bounds.size.width),
                AvailableSpace::MinContent,
            ),
            window,
            cx,
        );
        let changed = window.with_element_state(
            global_id.expect("StackPushReveal must have an id"),
            |state: Option<RevealState>, _| {
                let mut state = state.unwrap_or_default();
                let changed = state.height != Some(measured.height);
                state.height = Some(measured.height);
                (changed, state)
            },
        );
        if changed {
            window.request_animation_frame();
        }
        let origin = Point::new(bounds.origin.x, bounds.origin.y + px(self.slide_y));
        if self.progress < 0.999 {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                self.child.prepaint_at(origin, window, cx);
            });
        } else {
            self.child.prepaint_at(origin, window, cx);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.progress < 0.999 {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                self.child.paint(window, cx);
            });
        } else {
            self.child.paint(window, cx);
        }
    }
}

/// Wraps a transcript row so its layout height expands smoothly from `0 -> H` while fading and
/// lifting into place.
pub(crate) fn animate_enter(
    row: AnyElement,
    entry: EnterEntry,
    motion: EnterMotion,
    now: Instant,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    if !motion_allowed(cx) {
        return row;
    }
    let elapsed = now.saturating_duration_since(entry.started_at);
    let (height_progress, opacity, slide_y, finished) = motion.sample(elapsed);
    if finished {
        return row;
    }
    window.request_animation_frame();
    let wrapped = div()
        .w_full()
        .opacity(opacity)
        .child(row)
        .into_any_element();
    StackPushReveal::new(
        SharedString::from(format!("enter-row-{}", entry.reveal_id)),
        height_progress,
        slide_y,
        wrapped,
    )
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_pacer_preserves_deadline_across_refreshes_and_history_prepend() {
        let mut pacer = ReplyPacer::default();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let content = |i| {
            if i == 3 {
                format!("[file.mp4](rushdino://source/{})", "a".repeat(64))
            } else {
                "hello".to_owned()
            }
        };
        assert_eq!(pacer.visible(&["old"], at(0), content), 1);
        assert_eq!(pacer.visible(&["old", "a"], at(1), content), 2);
        assert_eq!(pacer.visible(&["old", "a", "b"], at(80), content), 2);
        let ids = ["older", "old", "a", "b", "c"];
        assert_eq!(pacer.visible(&ids, at(900), content), 3);
        assert_eq!(pacer.wake_at, Some(at(901)));
        assert_eq!(pacer.visible(&ids, at(901), content), 4);
        assert_eq!(pacer.visible(&ids, at(1501), content), 5);
        assert!(pacer.wake_at.is_none());
        assert_eq!(pacer.visible(&[], at(1502), content), 0);
        assert_eq!(pacer.visible(&["new"], at(1503), content), 1);
    }

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn entering_rows_marks_only_new_tail_keys_until_window_expires() {
        let mut entering = EnteringRows::default();
        let t0 = Instant::now();
        entering.note_sync(
            &keys(&["day:Today", "user:1", "working"]),
            &keys(&["day:Today", "user:1", "agent:1"]),
            t0,
        );
        assert!(entering.is_entering("agent:1", t0));
        assert!(!entering.is_entering("user:1", t0));
        assert!(!entering.is_entering("agent:1", t0 + ROW_ENTER_WINDOW));
    }

    #[test]
    fn entering_rows_skips_prepended_history_keys() {
        let mut entering = EnteringRows::default();
        let t0 = Instant::now();
        entering.note_sync(
            &keys(&["user:5", "agent:5"]),
            &keys(&["user:4", "agent:4", "user:5", "agent:5"]),
            t0,
        );
        assert!(!entering.is_entering("user:4", t0));
        assert!(!entering.is_entering("agent:4", t0));
    }

    #[test]
    fn entering_rows_preserves_in_flight_entry_across_resync() {
        let mut entering = EnteringRows::default();
        let t0 = Instant::now();
        entering.note_sync(&keys(&["a"]), &keys(&["a", "b"]), t0);
        let first = entering.entry("b", t0).unwrap();
        entering.note_sync(
            &keys(&["a"]),
            &keys(&["a", "b"]),
            t0 + Duration::from_millis(100),
        );
        assert_eq!(entering.entry("b", t0), Some(first));
        assert!(!entering.is_entering("b", t0 + ROW_ENTER_WINDOW));
    }

    #[test]
    fn enter_motion_sent_reaches_full_opacity_before_rise_ends() {
        let (opacity, offset) = EnterMotion::Sent.frame(0.5);
        assert_eq!(opacity, 1.0);
        assert!(offset > 0.0);
        assert_eq!(EnterMotion::Sent.frame(0.0), (0.0, 6.0));
        assert_eq!(EnterMotion::Sent.frame(1.0), (1.0, 0.0));
    }

    #[test]
    fn enter_motion_sample_progresses_monotonically_and_settles() {
        for motion in [EnterMotion::Sent, EnterMotion::Divider] {
            let sample = |ms| motion.sample(Duration::from_millis(ms));
            assert!(sample(33).0 < 0.07);
            let mut previous = sample(0);
            for ms in (16..=256).step_by(16) {
                let next = sample(ms);
                assert!((0.0..=0.11).contains(&(next.0 - previous.0)));
                assert!(next.1 >= previous.1 && next.2 <= previous.2);
                previous = next;
            }
            assert_eq!(previous, (1.0, 1.0, 0.0, true));
        }
    }

    #[test]
    fn optimistic_row_replaced_by_server_id_inherits_mid_flight_and_skips_after_expiry() {
        let mut entering = EnteringRows::default();
        let t0 = Instant::now();
        entering.note_sync(
            &keys(&["user:1"]),
            &keys(&["user:1", "user:optimistic-1"]),
            t0,
        );
        let opt_entry = entering.entry("user:optimistic-1", t0).unwrap();

        // Mid-animation replacement preserves the exact started_at and reveal_id without snapping.
        let t1 = t0 + Duration::from_millis(40);
        entering.note_sync(
            &keys(&["user:1", "user:optimistic-1"]),
            &keys(&["user:1", "user:2", "working"]),
            t1,
        );
        assert_eq!(entering.entry("user:2", t1), Some(opt_entry));
        assert!(entering.is_entering("working", t1));

        // Replacement after ROW_ENTER_WINDOW does not re-enter.
        let mut late_entering = EnteringRows::default();
        late_entering.note_sync(
            &keys(&["user:1"]),
            &keys(&["user:1", "user:optimistic-2"]),
            t0,
        );
        let t_late = t0 + ROW_ENTER_WINDOW;
        late_entering.note_sync(
            &keys(&["user:1", "user:optimistic-2"]),
            &keys(&["user:1", "user:3"]),
            t_late,
        );
        assert_eq!(late_entering.entry("user:3", t_late), None);
    }
}
