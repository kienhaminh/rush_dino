//! Enter transitions for transcript rows, modelled on a phone chat: a sent message rises out of
//! the composer and fades in, the typing bubble fades up, and a reply fades in where the typing
//! bubble stood. Only rows that arrive while the chat is open animate; history, a conversation
//! switch and rows scrolled back into view render still. GPUI skips the motion under
//! `reduce_motion`.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, AnyElement, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, px,
};

use crate::views::chat::transcript::TranscriptRow;

/// How a new row enters the transcript.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EnterMotion {
    /// The operator's own message: rises from the composer.
    Sent,
    /// A bot's reply, note, notice or request: settles in place.
    Received,
    /// The typing bubble: a short, small fade up.
    Typing,
    /// A day divider: fades in with the message it introduces.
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
            TranscriptRow::PeerWorking { .. } => Some(Self::Typing),
            TranscriptRow::ActiveRun { live_text, .. } => {
                Some(if live_text.as_ref().is_some_and(|t| !t.is_empty()) {
                    Self::Received
                } else {
                    Self::Typing
                })
            }
            TranscriptRow::MainAgentTurn { .. }
            | TranscriptRow::AgentNote { .. }
            | TranscriptRow::PeerHandoffNote { .. }
            | TranscriptRow::PeerBotReply { .. }
            | TranscriptRow::FailedRun { .. }
            | TranscriptRow::PendingInputRequest { .. } => Some(Self::Received),
        }
    }

    pub(crate) fn duration(self) -> Duration {
        Duration::from_millis(match self {
            Self::Sent => 200,
            Self::Received => 280,
            Self::Typing => 200,
            Self::Divider => 240,
        })
    }

    /// Distance the row travels up while it enters, in px.
    fn rise(self) -> f32 {
        match self {
            Self::Sent => 12.0,
            Self::Received => 8.0,
            Self::Typing => 6.0,
            Self::Divider => 0.0,
        }
    }

    /// Share of the transition over which opacity reaches 1, so the bubble is solid before it
    /// stops moving (in the reference the sent bubble is opaque after ~1/3 of its travel).
    fn fade_share(self) -> f32 {
        match self {
            Self::Sent => 0.4,
            Self::Received => 0.7,
            Self::Typing | Self::Divider => 1.0,
        }
    }

    /// `(opacity, y offset in px)` at eased progress `t` (`0.0..=1.0`).
    pub(crate) fn frame(self, t: f32) -> (f32, f32) {
        let t = t.clamp(0.0, 1.0);
        let opacity = (t / self.fade_share()).min(1.0);
        (opacity, (1.0 - t) * self.rise())
    }
}

/// Keys of rows that appeared since the last sync, with when they appeared. Rows that were
/// already on screen (same key) never count as new.
#[derive(Default)]
pub(crate) struct EnteringRows {
    started: HashMap<String, Instant>,
}

/// How long a key stays marked after it appears: the longest transition plus slack for the
/// first frame to land.
const ENTER_WINDOW: Duration = Duration::from_millis(600);

impl EnteringRows {
    /// Marks keys in `new_keys` that were not in `old_keys`, and forgets marks past their window.
    /// Older history loaded above the rows already shown stays still: only keys after the first
    /// row that was already on screen count.
    pub(crate) fn note_sync(&mut self, old_keys: &[String], new_keys: &[String], now: Instant) {
        self.started
            .retain(|_, at| now.saturating_duration_since(*at) < ENTER_WINDOW);
        let old: HashSet<&str> = old_keys.iter().map(String::as_str).collect();
        let new_set: HashSet<&str> = new_keys.iter().map(String::as_str).collect();
        let mut replaced_optimistic: HashMap<&str, usize> = HashMap::new();
        for old_key in old_keys {
            if !new_set.contains(old_key.as_str())
                && let Some((prefix, _)) = old_key.split_once("optimistic-")
            {
                *replaced_optimistic.entry(prefix).or_insert(0) += 1;
            }
        }
        let first_kept = new_keys
            .iter()
            .position(|k| old.contains(k.as_str()))
            .unwrap_or(0);
        for key in &new_keys[first_kept..] {
            if !old.contains(key.as_str()) {
                if !key.contains("optimistic-")
                    && let Some((_, count)) = replaced_optimistic
                        .iter_mut()
                        .find(|(prefix, count)| **count > 0 && key.starts_with(**prefix))
                {
                    *count -= 1;
                    continue;
                }
                self.started.entry(key.clone()).or_insert(now);
            }
        }
    }

    pub(crate) fn clear(&mut self) {
        self.started.clear();
    }

    pub(crate) fn is_entering(&self, key: &str, now: Instant) -> bool {
        self.started
            .get(key)
            .is_some_and(|at| now.saturating_duration_since(*at) < ENTER_WINDOW)
    }
}

/// Wraps a transcript row so it plays its enter transition once.
pub(crate) fn animate_enter(row: AnyElement, key: &str, motion: EnterMotion) -> AnyElement {
    div()
        .w_full()
        .child(row)
        .with_animation(
            SharedString::from(format!("enter-{key}")),
            Animation::new(motion.duration()).with_easing(gpui::ease_out_quint()),
            move |this, t| {
                let (opacity, offset) = motion.frame(t);
                this.relative().top(px(offset)).opacity(opacity)
            },
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn only_new_keys_enter_and_marks_expire() {
        let mut entering = EnteringRows::default();
        let t0 = Instant::now();
        entering.note_sync(
            &keys(&["day:Today", "user:1", "working"]),
            &keys(&["day:Today", "user:1", "agent:1"]),
            t0,
        );
        assert!(entering.is_entering("agent:1", t0));
        assert!(!entering.is_entering("user:1", t0));
        assert!(!entering.is_entering("agent:1", t0 + ENTER_WINDOW));
    }

    #[test]
    fn older_history_loaded_above_does_not_enter() {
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
    fn a_re_sync_does_not_restart_a_running_mark() {
        let mut entering = EnteringRows::default();
        let t0 = Instant::now();
        entering.note_sync(&keys(&["a"]), &keys(&["a", "b"]), t0);
        entering.note_sync(
            &keys(&["a"]),
            &keys(&["a", "b"]),
            t0 + Duration::from_millis(100),
        );
        assert!(!entering.is_entering("b", t0 + ENTER_WINDOW));
    }

    #[test]
    fn sent_bubble_is_solid_before_it_stops_rising() {
        let (opacity, offset) = EnterMotion::Sent.frame(0.5);
        assert_eq!(opacity, 1.0);
        assert!(offset > 0.0);
        assert_eq!(EnterMotion::Sent.frame(0.0), (0.0, 12.0));
        assert_eq!(EnterMotion::Sent.frame(1.0), (1.0, 0.0));
    }

    #[test]
    fn dividers_fade_without_moving() {
        assert_eq!(EnterMotion::Divider.frame(0.25), (0.25, 0.0));
    }

    #[test]
    fn optimistic_row_replaced_by_server_id_does_not_reenter() {
        let mut entering = EnteringRows::default();
        let t0 = Instant::now();
        entering.note_sync(
            &keys(&["user:1"]),
            &keys(&["user:1", "user:optimistic-1"]),
            t0,
        );
        assert!(entering.is_entering("user:optimistic-1", t0));

        let t1 = t0 + Duration::from_millis(80);
        entering.note_sync(
            &keys(&["user:1", "user:optimistic-1"]),
            &keys(&["user:1", "user:2", "working"]),
            t1,
        );
        assert!(!entering.is_entering("user:2", t1));
        assert!(entering.is_entering("working", t1));
    }
}
