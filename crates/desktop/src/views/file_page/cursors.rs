//! Bot cursors over an open file (`models::cursors`): each bot working in the file's chat shows
//! an arrow in its color with its avatar and a tag saying what it does, resting on what it works
//! on, gliding when it moves and fading once the bot stops.
//!
//! A view [`FilePage::mark`]s what it draws; the layer over the page then finds, by the marks of
//! the same frame, where each cursor rests. The canvas draws its frames as pictures, so it works
//! out its own spots and shares the rest.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Bounds, Context, FontWeight, IntoElement, ParentElement as _, Pixels, Styled as _,
    Task, Window, div, px, svg, white,
};
use gpui_component::h_flex;

use super::{FilePage, spawn_api};
use crate::assets::{CURSOR_FILL, CURSOR_OUTLINE};
use crate::models::AgentSummary;

fn board_agent_name(id: &str, agents: &[AgentSummary]) -> String {
    agents
        .iter()
        .find(|a| a.matches_id(id))
        .map(|a| a.name.clone())
        .unwrap_or_else(|| id.to_owned())
}
use crate::models::cursors::{
    CURSOR_POLL, Change, CursorAction, CursorStatus, FileCursor, Glide, Spot, find_area,
    parked_spot, step_label,
};
use crate::models::spaces::{FileKind, file_stem};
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

/// The room kept for a tag beside a cursor at the page's right edge.
const TAG_ROOM: f32 = 200.0;
/// Where bots that work nowhere on the page wait: in from its left edge, up from its bottom.
const PARKED: (f32, f32) = (72.0, 48.0);

/// How often a file no bot works on asks, and one whose server does not answer.
const IDLE_CURSOR_POLL: Duration = Duration::from_secs(3);
/// Failed reads in a row before the cursors, by then out of date, go.
const CURSOR_ERROR_THRESHOLD: u8 = 3;

/// When to ask next where the bots are, and what to do about failed reads.
#[derive(Default)]
pub(super) struct CursorPollState {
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

    /// Records a failed read and returns `(clear_cursors, log_error)`.
    fn record_error(&mut self) -> (bool, bool) {
        self.consecutive_errors = self.consecutive_errors.saturating_add(1);
        if self.consecutive_errors < CURSOR_ERROR_THRESHOLD {
            return (false, false);
        }
        (true, !std::mem::replace(&mut self.error_shown, true))
    }
}

/// The box a cursor covers on the page: its arrow and the avatar and tag beside it.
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

/// What a page drew in this frame that a cursor can rest on.
#[derive(Clone, Default)]
pub(super) struct Marks(Rc<RefCell<Vec<Mark>>>);

struct Mark {
    key: String,
    /// What the page calls it, for a bot that named the place it works on.
    name: String,
    /// The part of it on screen.
    area: Bounds<Pixels>,
}

impl Marks {
    /// Forgets what the last frame drew.
    pub(super) fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    /// Notes something drawn at `area`, of which `shown` is on screen.
    pub(super) fn add(
        &self,
        key: String,
        name: String,
        area: Bounds<Pixels>,
        shown: Bounds<Pixels>,
    ) {
        let area = area.intersect(&shown);
        if area.size.width > px(0.0) && area.size.height > px(0.0) {
            self.0.borrow_mut().push(Mark { key, name, area });
        }
    }

    /// The best place for a bot that made `change`, or that took on `area`.
    fn find(
        &self,
        change: Option<&Change>,
        area: Option<&str>,
    ) -> Option<(String, String, Bounds<Pixels>)> {
        let marks = self.0.borrow();
        let changed = change
            .into_iter()
            .flat_map(|change| &change.spots)
            .find_map(|key| marks.iter().find(|mark| mark.key == *key));
        let mark = changed.or_else(|| {
            let ix = find_area(area?, marks.iter().map(|mark| mark.name.as_str()))?;
            marks.get(ix)
        })?;
        Some((mark.key.clone(), mark.name.clone(), mark.area))
    }
}

/// A cursor with its spot, before the ones in one place are kept apart.
pub(super) struct Resting {
    pub cursor: FileCursor,
    pub spot: Spot,
    pub label: String,
    /// What it rests on, and where that is drawn now.
    pub on: (String, (f32, f32)),
    /// What it rests on moved under it, so it goes along at once instead of gliding after it.
    pub carried: bool,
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
    /// Asks where the bots are while the file is open: every [`CURSOR_POLL`] when one is at
    /// work, less often otherwise.
    pub(super) fn poll_cursors(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let delay = this
                    .update(cx, |this, cx| {
                        this.cursor_poll.next_delay(this.team.read(cx).working())
                    })
                    .unwrap_or(IDLE_CURSOR_POLL);
                cx.background_executor().timer(delay).await;
                let open = this.update(cx, |this, cx| {
                    this.load_cursors(cx);
                    !this.orphaned(cx)
                });
                if !matches!(open, Ok(true)) {
                    break;
                }
            }
        })
    }

    fn load_cursors(&mut self, cx: &mut Context<Self>) {
        if self.cursors.loading
            || self.detail.is_none()
            || self.detached_reason.is_some()
            || self.orphaned(cx)
        {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        self.cursors.loading = true;
        let path_epoch = self.path_epoch;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(
            &self.app_state,
            cx,
            async move { api.space_cursors(&id, &path).await },
            move |this, result, cx| {
                if this.path_epoch != path_epoch {
                    return;
                }
                this.cursors.loading = false;
                if this.detached_reason.is_some() {
                    return;
                }
                match result {
                    Ok(list) => {
                        let reread = this.cursors.apply(list, Instant::now());
                        this.cursor_poll
                            .record_success(this.cursors.shown.is_empty());
                        // A bot just finished a change: read it now so its cursor lands on it.
                        if reread {
                            this.load_contents(cx);
                        }
                    }
                    Err(err) => {
                        let (clear, log) = this.cursor_poll.record_error();
                        if clear {
                            this.cursors.cursors.clear();
                            this.cursors.shown.clear();
                        }
                        if log {
                            log::warn!(
                                "{CURSOR_ERROR_THRESHOLD} cursor reads in a row failed: {}",
                                err.message
                            );
                        }
                    }
                }
            },
        );
    }

    /// What the tag of `cursor` says: `place` is what the page calls the part it took on,
    /// `target` names the file or part of it a call works on.
    pub(super) fn cursor_label(
        &self,
        cursor: &FileCursor,
        place: Option<&str>,
        target: impl Fn(&str) -> String,
        now: Instant,
        cx: &gpui::App,
    ) -> String {
        match self.cursors.status(cursor, now) {
            CursorStatus::Done => "Done".to_owned(),
            CursorStatus::Thinking => match place.or(cursor.area.as_deref()) {
                Some(area) => format!("Working on {area}"),
                None => "Thinking".to_owned(),
            },
            CursorStatus::Step(step) => {
                let target = step.path.as_deref().map(target);
                let resting = cursor.at.as_ref().is_some_and(|at| at.seq == step.seq);
                let change = self.cursors.change_for(cursor).filter(|_| resting);
                let agents = &self.app_state.read(cx).agents;
                let to = step.to.as_deref().map(|id| board_agent_name(id, agents));
                step_label(step, target.as_deref(), change, to.as_deref())
            }
        }
    }

    /// The bot's call under way is the change where its cursor rests, so that is outlined.
    pub(super) fn is_changing(&self, cursor: &FileCursor, now: Instant) -> bool {
        matches!(self.cursors.status(cursor, now), CursorStatus::Step(step)
            if cursor.at.as_ref().is_some_and(|at| at.seq == step.seq)
                && matches!(step.action, CursorAction::Edit | CursorAction::Create))
    }

    /// Draws the cursors at their spots, each clear of the ones before it.
    pub(super) fn draw_cursors(
        &mut self,
        resting: Vec<Resting>,
        rush: RushTheme,
        window: &mut Window,
        cx: &gpui::App,
    ) -> Vec<AnyElement> {
        let now = Instant::now();
        let reduced = cx.reduce_motion();
        let agents = self.app_state.read(cx).agents.clone();
        let mut placed: Vec<Footprint> = Vec::new();
        let mut drawn = Vec::new();
        for Resting {
            cursor,
            spot,
            label,
            on,
            carried,
        } in resting
        {
            let opacity = self.cursors.opacity(&cursor.bot_id, now, reduced);
            let Some(shown) = self.cursors.shown.get_mut(&cursor.bot_id) else {
                continue;
            };
            let name = board_agent_name(&cursor.bot_id, &agents);
            let tag = format!("{name}: {label}");
            let target = keep_apart((spot.x, spot.y), &tag, &placed);
            placed.push(Footprint::of(target, &tag));
            let snap = reduced || carried || shown.glide.is_none();
            let glide = shown.glide.get_or_insert(Glide::at(target, now));
            glide.aim(target, now, snap);
            shown.aimed_on = Some(on);
            drawn.push(DrawnCursor {
                agent: agents.iter().find(|a| a.id == cursor.bot_id).cloned(),
                name,
                point: glide.position(now),
                bot_id: cursor.bot_id,
                label,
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

    /// The bots whose cursor still shows.
    pub(super) fn shown_cursors(&self, cx: &gpui::App) -> Vec<FileCursor> {
        let (now, reduced) = (Instant::now(), cx.reduce_motion());
        self.cursors
            .cursors
            .iter()
            .filter(|cursor| self.cursors.opacity(&cursor.bot_id, now, reduced) > 0.0)
            .cloned()
            .collect()
    }

    /// Marks the element it is a child of as a place cursors can rest on. Its parent is
    /// positioned. Nothing is drawn while no bot works here.
    pub(super) fn mark(
        &self,
        key: impl Into<String>,
        name: impl Into<String>,
    ) -> Option<AnyElement> {
        if self.cursors.cursors.is_empty() {
            return None;
        }
        let (marks, key, name) = (self.marks.clone(), key.into(), name.into());
        Some(
            gpui::canvas(
                move |area, window, _| marks.add(key, name, area, window.content_mask().bounds),
                |_, (), _, _| {},
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    /// The cursors over a page that marks its places. It is laid out after the page, so a cursor
    /// never trails what it rests on.
    pub(super) fn cursor_layer(&self, rush: RushTheme, cx: &Context<Self>) -> Option<AnyElement> {
        if self.kind.holds_frames() || self.cursors.cursors.is_empty() {
            return None;
        }
        let page = cx.entity();
        Some(
            gpui::canvas(
                move |area, window, cx| {
                    let cursors =
                        page.update(cx, |page, cx| page.rest_cursors(area, rush, window, cx));
                    let mut layer = div()
                        .relative()
                        .w(area.size.width)
                        .h(area.size.height)
                        .overflow_hidden()
                        .children(cursors)
                        .into_any_element();
                    layer.prepaint_as_root(area.origin, area.size.into(), window, cx);
                    layer
                },
                |_, mut layer, window, cx| layer.paint(window, cx),
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    fn rest_cursors(
        &mut self,
        page: Bounds<Pixels>,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let now = Instant::now();
        let size = (f32::from(page.size.width), f32::from(page.size.height));
        let kind = match self.kind {
            FileKind::Song => "the song",
            FileKind::Video => "the video",
            FileKind::Doc => "the page",
            FileKind::Table => "the table",
            _ if crate::models::spaces::is_page(&self.path) => "the page",
            _ => "the file",
        };
        let mut parked = 0;
        let mut resting = Vec::new();
        for cursor in self.shown_cursors(cx) {
            let place = self
                .marks
                .find(self.cursors.last_change(&cursor), cursor.area.as_deref());
            let own = |path: &str| {
                if path == self.path {
                    return kind.to_owned();
                }
                file_stem(path).to_owned()
            };
            let named = place
                .as_ref()
                .map(|(_, name, _)| name.as_str())
                .filter(|name| !name.is_empty());
            let label = self.cursor_label(&cursor, named, own, now, cx);
            let (on, at, spot) = match place {
                Some((key, _, area)) => {
                    let at = (
                        f32::from(area.left() - page.left()),
                        f32::from(area.top() - page.top()),
                    );
                    let wide = (f32::from(area.size.width), f32::from(area.size.height));
                    let outline = self
                        .is_changing(&cursor, now)
                        .then_some((at.0, at.1, wide.0, wide.1));
                    (key, at, inside_page(at, wide, size, outline))
                }
                None => {
                    parked += 1;
                    let spot = parked_spot((PARKED.0, size.1 - PARKED.1), parked - 1);
                    ("edge".to_owned(), (0.0, 0.0), spot)
                }
            };
            let carried = self
                .cursors
                .shown
                .get(&cursor.bot_id)
                .and_then(|shown| shown.aimed_on.as_ref())
                .is_some_and(|(last, was)| *last == on && *was != at);
            resting.push(Resting {
                cursor,
                spot,
                label,
                on: (on, at),
                carried,
            });
        }
        self.draw_cursors(resting, rush, window, cx)
    }
}

/// A tip inside the place at `at`, `wide` px across and down, with room for its tag on a page of
/// `page` px.
fn inside_page(
    at: (f32, f32),
    wide: (f32, f32),
    page: (f32, f32),
    outline: Option<(f32, f32, f32, f32)>,
) -> Spot {
    let tag = (TAG_OFFSET.0 + AVATAR + TAG_ROOM, TAG_OFFSET.1 + TAG_HEIGHT);
    let within = |at: f32, wide: f32, room: f32| {
        let middle = at + wide * 0.5;
        // The tip never leaves the place it points at, even where the tag is cut.
        middle.min(room).max(at + wide.min(8.0) * 0.5)
    };
    Spot {
        x: within(at.0, wide.0, page.0 - tag.0),
        y: within(at.1, wide.1, page.1 - tag.1),
        outline,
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
    fn cursors_without_a_place_wait_in_a_row() {
        let first = parked_spot((60.0, 22.0), 0);
        let second = parked_spot((60.0, 22.0), 1);
        assert_eq!((first.x, first.y), (60.0, 22.0));
        assert!(second.x > first.x + 100.0 && first.outline.is_none());
    }
}
