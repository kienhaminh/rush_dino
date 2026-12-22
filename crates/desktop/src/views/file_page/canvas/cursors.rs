//! Bot cursors on the canvas board (`models::canvas::cursors`): each bot working in the canvas's
//! chat shows an arrow in its color with its avatar and a tag saying what it does, resting on
//! the frame or layer its calls really work on, gliding when it moves and fading once the bot
//! stops.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, Styled as _, Task, Window,
    div, px, svg, white,
};
use gpui_component::h_flex;

use super::{FilePage, spawn_api};
use crate::assets::{CURSOR_FILL, CURSOR_OUTLINE};
use crate::models::AgentSummary;
use crate::models::board::board_agent_name;
use crate::models::canvas::cursors::{
    CURSOR_POLL, ChangeVerb, CursorAction, CursorStatus, FrameChange, Glide, Spot, describe_change,
    frame_spot, layer_label, parked_spot, step_label, target_name,
};
use crate::models::canvas::{FrameContent, PlacedFrame, find_layer, key_path};
use crate::theme::TypeScale as _;
use crate::theme::{RADIUS_PILL, RushTheme, TYPE_MICRO};
use crate::views::chat::avatar::{bot_accent, render_bot_avatar};

const AVATAR: f32 = 20.0;
const ARROW: f32 = 20.0;
/// The arrow's tip inside its 24-unit drawing, scaled to [`ARROW`].
const TIP: (f32, f32) = (5.0 * ARROW / 24.0, 3.0 * ARROW / 24.0);
const TAG_MAX_WIDTH: f32 = 280.0;
/// Where the avatar and tag start, from the arrow's tip.
const TAG_OFFSET: (f32, f32) = (10.0, 14.0);
const TAG_HEIGHT: f32 = 20.0;
const TAG_PADDING: f32 = 7.0;
const TAG_GAP: f32 = 4.0;
/// About how wide one character of a tag is drawn, a little over, so an estimate never falls
/// short.
const TAG_CHAR_WIDTH: f32 = 6.5;
/// Room kept between two cursors pushed apart.
const APART: f32 = 4.0;
/// Slower cursor polling interval when the canvas is idle or backing off from errors.
const IDLE_CURSOR_POLL: Duration = Duration::from_secs(3);
/// Consecutive cursor errors before clearing stale cursors and suppressing further error noise.
const CURSOR_ERROR_THRESHOLD: u8 = 3;

/// Backoff and error-suppression state for canvas cursor polling.
#[derive(Default)]
pub(in super::super) struct CursorPollState {
    consecutive_errors: u8,
    error_shown: bool,
    idle: bool,
}

impl CursorPollState {
    fn next_delay(&self, working: bool) -> Duration {
        if self.consecutive_errors >= CURSOR_ERROR_THRESHOLD || (!working && self.idle) {
            IDLE_CURSOR_POLL
        } else {
            CURSOR_POLL
        }
    }

    fn record_success(&mut self, idle: bool) {
        self.consecutive_errors = 0;
        self.error_shown = false;
        self.idle = idle;
    }

    /// Records a poll error and returns `(clear_cursors, log_error)`.
    fn record_error(&mut self) -> (bool, bool) {
        self.consecutive_errors = self.consecutive_errors.saturating_add(1);
        if self.consecutive_errors >= CURSOR_ERROR_THRESHOLD {
            let log_once = !self.error_shown;
            self.error_shown = true;
            (true, log_once)
        } else {
            (false, false)
        }
    }

    pub(in super::super) fn reset(&mut self) {
        *self = Self::default();
    }
}

/// The box a cursor covers on the board: its arrow and the avatar and tag beside it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Footprint {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
}

impl Footprint {
    /// The cursor with its tip at `point` and a tag reading `text`.
    fn of(point: (f32, f32), text: &str) -> Self {
        let pill =
            (text.chars().count() as f32 * TAG_CHAR_WIDTH + TAG_PADDING * 2.0).min(TAG_MAX_WIDTH);
        Self {
            left: point.0 - TIP.0,
            top: point.1 - TIP.1,
            right: point.0 + TAG_OFFSET.0 + AVATAR + TAG_GAP + pill,
            bottom: point.1 + TAG_OFFSET.1 + TAG_HEIGHT,
        }
    }

    fn overlaps(&self, other: &Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }
}

/// Moves a cursor's tip down until it clears every cursor already placed, so no tag covers
/// another; the cursor still points into the place it works on.
fn keep_apart(point: (f32, f32), text: &str, placed: &[Footprint]) -> (f32, f32) {
    let mut y = point.1;
    for _ in 0..=placed.len() {
        let here = Footprint::of((point.0, y), text);
        match placed
            .iter()
            .filter(|p| here.overlaps(p))
            .map(|p| p.bottom)
            .reduce(f32::max)
        {
            Some(bottom) => y = bottom + APART + TIP.1,
            None => break,
        }
    }
    (point.0, y)
}

/// A cursor ready to draw.
struct DrawnCursor {
    bot_id: String,
    agent: Option<AgentSummary>,
    name: String,
    label: String,
    point: (f32, f32),
    outline: Option<(f32, f32, f32, f32)>,
    opacity: f32,
}

impl FilePage {
    /// Asks where the bots are every [`CURSOR_POLL`] while active, backing off to
    /// [`IDLE_CURSOR_POLL`] when idle or after [`CURSOR_ERROR_THRESHOLD`] errors.
    pub(in super::super) fn poll_cursors(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let delay = this
                    .update(cx, |this, _| this.cursor_poll.next_delay(this.working()))
                    .unwrap_or(IDLE_CURSOR_POLL);
                cx.background_executor().timer(delay).await;
                let Ok(orphaned) = this.update(cx, |this, cx| {
                    let orphaned = this.orphaned(cx);
                    if !orphaned {
                        this.load_cursors(cx);
                    }
                    orphaned
                }) else {
                    break;
                };
                if orphaned {
                    break;
                }
            }
        })
    }

    fn load_cursors(&mut self, cx: &mut Context<Self>) {
        if self.cursors.loading || self.detail.is_none() || self.orphaned(cx) {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        self.cursors.loading = true;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        let expected_path = path.clone();
        let path_epoch = self.path_epoch;
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_cursors(&id, &path).await },
            move |this, result, cx| {
                if this.path_epoch != path_epoch || this.path != expected_path {
                    return;
                }
                this.cursors.loading = false;
                if this.detached_reason.is_some() {
                    return;
                }
                match result {
                    // A bot just finished changing a frame: read it now so its cursor lands on the change.
                    Ok(list) => {
                        let any_active = list.iter().any(|c| c.active);
                        let reread = this.cursors.apply(list, Instant::now());
                        let idle = !this.working() && !any_active && this.cursors.shown.is_empty();
                        this.cursor_poll.record_success(idle);
                        if reread {
                            this.load_canvas(cx);
                        }
                    }
                    Err(err) => {
                        let (clear, log_once) = this.cursor_poll.record_error();
                        if clear {
                            this.cursors.cursors.clear();
                            this.cursors.shown.clear();
                        }
                        if log_once {
                            log::warn!(
                                "Canvas cursor polling hit {CURSOR_ERROR_THRESHOLD} consecutive errors for {}: {}",
                                expected_path,
                                err.message
                            );
                        }
                    }
                }
            },
        );
    }

    /// Frames that appeared since the last read are being drawn by a bot.
    pub(super) fn note_new_frames(&mut self, added: Vec<String>) {
        let now = Instant::now();
        for path in added {
            self.cursors.note_change(
                &path,
                FrameChange {
                    layer: None,
                    verb: ChangeVerb::Drawing,
                },
                now,
            );
        }
    }

    /// The frame at `key` was read again after a change: find where it changed.
    pub(super) fn note_frame_read(&mut self, key: &str) {
        let path = key_path(key).to_owned();
        let Some(old) = self.canvas.previous.remove(&path) else {
            return;
        };
        if let Some(FrameContent::Ready { content, parsed }) = self.canvas.frames.get(key)
            && let Some(change) = describe_change(&old, content, parsed)
        {
            self.cursors.note_change(&path, change, Instant::now());
        }
    }

    /// The cursors over the board: `placed` are the shown page's frames, drawn from `margin`
    /// (left) and `top` at `zoom`.
    pub(super) fn render_cursors(
        &mut self,
        placed: &[PlacedFrame],
        (margin, top): (f32, f32),
        zoom: f32,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let now = Instant::now();
        let reduced = cx.reduce_motion();
        let agents = self.app_state.read(cx).agents.clone();
        let pages = self
            .canvas
            .detail
            .as_ref()
            .map(|d| d.pages.clone())
            .unwrap_or_default();
        let aimed_on = (
            self.canvas
                .page()
                .map(|p| p.folder.clone())
                .unwrap_or_default(),
            (zoom * 1000.0).round() as u32,
        );
        let mut parked = 0;
        let mut on_frame: HashMap<String, usize> = HashMap::new();
        let mut placed_cursors: Vec<Footprint> = Vec::new();
        let mut drawn = Vec::new();
        for cursor in self.cursors.cursors.clone() {
            let opacity = self.cursors.opacity(&cursor.bot_id, now, reduced);
            if opacity <= 0.0 {
                continue;
            }
            let change = self.cursors.change_for(&cursor).cloned();
            let rest = cursor
                .at
                .as_ref()
                .and_then(|step| Some((step, step.path.as_deref()?)));
            let frame = rest.and_then(|(_, path)| placed.iter().find(|p| p.frame.path == path));
            let layer = frame.and_then(|f| {
                let id = change.as_ref()?.layer.as_ref()?;
                find_layer(&self.canvas.parsed(&f.frame)?.layers, id).cloned()
            });
            let status = self.cursors.status(&cursor, now);
            // The box outline shows only while the bot's current call is the change there.
            let changing = matches!(status, CursorStatus::Step(step)
                if rest.is_some_and(|(at, _)| at.seq == step.seq)
                    && matches!(step.action, CursorAction::Edit | CursorAction::Create));
            let spot: Spot = match frame {
                Some(f) => {
                    let slot = on_frame.entry(f.frame.path.clone()).or_default();
                    let origin = (margin + f.x as f32 * zoom, top + f.y as f32 * zoom);
                    let spot = frame_spot(
                        origin,
                        f.size,
                        layer.as_ref().map(|l| &l.props),
                        zoom,
                        *slot,
                        changing,
                    );
                    *slot += 1;
                    spot
                }
                None => {
                    parked += 1;
                    parked_spot(margin, parked - 1)
                }
            };
            let label = match status {
                CursorStatus::Done => "Done".to_owned(),
                CursorStatus::Thinking => "Thinking".to_owned(),
                CursorStatus::Step(step) => {
                    let target = step
                        .path
                        .as_deref()
                        .map(|p| target_name(p, &self.path, &pages));
                    let resting = cursor.at.as_ref().is_some_and(|at| at.seq == step.seq);
                    let named = layer.as_ref().map(layer_label);
                    let seen = change
                        .as_ref()
                        .filter(|_| resting)
                        .map(|c| (c.verb, named.as_deref()));
                    let to = step.to.as_deref().map(|id| board_agent_name(id, &agents));
                    step_label(step, target.as_deref(), seen, to.as_deref())
                }
            };
            let Some(shown) = self.cursors.shown.get_mut(&cursor.bot_id) else {
                continue;
            };
            let name = board_agent_name(&cursor.bot_id, &agents);
            let tag = format!("{name}: {label}");
            let target = keep_apart((spot.x, spot.y), &tag, &placed_cursors);
            placed_cursors.push(Footprint::of(target, &tag));
            let snap =
                reduced || shown.glide.is_none() || shown.aimed_on.as_ref() != Some(&aimed_on);
            let glide = shown.glide.get_or_insert(Glide::at(target, now));
            glide.aim(target, now, snap);
            shown.aimed_on = Some(aimed_on.clone());
            let point = glide.position(now);
            drawn.push(DrawnCursor {
                agent: agents.iter().find(|a| a.id == cursor.bot_id).cloned(),
                name,
                bot_id: cursor.bot_id.clone(),
                label,
                point,
                outline: spot.outline,
                opacity,
            });
        }
        if self.cursors.animating(now) {
            window.request_animation_frame();
        }
        drawn
            .into_iter()
            .flat_map(|c| cursor_elements(c, rush, cx))
            .collect()
    }
}

/// One cursor: the box it changes, its arrow, and its avatar with the tag.
fn cursor_elements(cursor: DrawnCursor, rush: RushTheme, cx: &gpui::App) -> Vec<AnyElement> {
    let accent = bot_accent(cursor.agent.as_ref(), &cursor.bot_id, rush.is_dark);
    let (x, y) = cursor.point;
    let mut out = Vec::new();
    if let Some((l, t, w, h)) = cursor.outline {
        out.push(
            div()
                .absolute()
                .left(px(l))
                .top(px(t))
                .w(px(w))
                .h(px(h))
                .border_1()
                .border_color(accent.fill.opacity(cursor.opacity))
                .into_any_element(),
        );
    }
    out.push(
        div()
            .absolute()
            .left(px(x - TIP.0))
            .top(px(y - TIP.1))
            .size(px(ARROW))
            .opacity(cursor.opacity)
            .child(
                svg()
                    .path(CURSOR_OUTLINE)
                    .absolute()
                    .size(px(ARROW))
                    .text_color(white()),
            )
            .child(
                svg()
                    .path(CURSOR_FILL)
                    .absolute()
                    .size(px(ARROW))
                    .text_color(accent.fill),
            )
            .into_any_element(),
    );
    out.push(
        h_flex()
            .absolute()
            .left(px(x + TAG_OFFSET.0))
            .top(px(y + TAG_OFFSET.1))
            .gap(px(TAG_GAP))
            .items_center()
            .opacity(cursor.opacity)
            .child(render_bot_avatar(
                cursor.agent.as_ref(),
                &cursor.bot_id,
                AVATAR,
                cx,
            ))
            .child(
                h_flex()
                    .h(px(TAG_HEIGHT))
                    .max_w(px(TAG_MAX_WIDTH))
                    .px(px(TAG_PADDING))
                    .gap_1()
                    .items_center()
                    .rounded(RADIUS_PILL)
                    .bg(accent.fill)
                    .type_size(TYPE_MICRO)
                    .text_color(accent.on_fill)
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child(cursor.name),
                    )
                    .child(div().min_w_0().pl_1p5().truncate().child(cursor.label)),
            )
            .into_any_element(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_moves_down_until_its_tag_clears_the_ones_placed_before() {
        let builder = Footprint::of((366.0, 305.0), "Builder: Moving Sign up button");
        let dino = keep_apart((560.0, 297.0), "Dino: Talking to Builder", &[builder]);
        assert_eq!(dino.0, 560.0);
        assert!(!Footprint::of(dino, "Dino: Talking to Builder").overlaps(&builder));
        assert!(dino.1 >= builder.bottom, "moved below the tag it covered");
        let far = keep_apart((900.0, 40.0), "Dino: Planning", &[builder]);
        assert_eq!(far, (900.0, 40.0), "a cursor clear of the others stays put");
        // Pushed past one cursor onto another, it moves on below both.
        let lower = Footprint::of((560.0, 350.0), "Architect: Looking at Hero");
        let next = keep_apart(
            (560.0, 297.0),
            "Dino: Talking to Builder",
            &[builder, lower],
        );
        let here = Footprint::of(next, "Dino: Talking to Builder");
        assert!(!here.overlaps(&builder) && !here.overlaps(&lower));
    }

    #[test]
    fn a_tag_estimate_covers_its_text_and_stops_at_the_widest_tag() {
        let short = Footprint::of((0.0, 0.0), "Dino: Done");
        assert!(short.right > TAG_OFFSET.0 + AVATAR + 11.0 * 5.9);
        let long = Footprint::of((0.0, 0.0), &"x".repeat(200));
        assert_eq!(long.right, TAG_OFFSET.0 + AVATAR + TAG_GAP + TAG_MAX_WIDTH);
    }

    #[test]
    fn a_cursor_without_a_frame_waits_along_the_top() {
        let first = parked_spot(60.0, 0);
        let second = parked_spot(60.0, 1);
        assert_eq!((first.x, first.y), (60.0, 22.0));
        assert!(second.x > first.x + 100.0 && first.outline.is_none());
    }

    #[test]
    fn cursor_poll_backs_off_when_idle_or_after_three_errors() {
        let mut poll = CursorPollState::default();
        assert_eq!(poll.next_delay(false), CURSOR_POLL);

        poll.record_success(true);
        assert_eq!(poll.next_delay(false), IDLE_CURSOR_POLL);
        assert_eq!(poll.next_delay(true), CURSOR_POLL);

        assert_eq!(poll.record_error(), (false, false));
        assert_eq!(poll.record_error(), (false, false));
        assert_eq!(poll.next_delay(true), CURSOR_POLL);

        assert_eq!(poll.record_error(), (true, true));
        assert_eq!(poll.next_delay(true), IDLE_CURSOR_POLL);
        assert_eq!(poll.record_error(), (true, false));

        poll.record_success(false);
        assert_eq!(poll.next_delay(false), CURSOR_POLL);
    }
}
