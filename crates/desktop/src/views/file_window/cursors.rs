//! Bot cursors on the canvas board (`models::canvas_cursors`): each bot working in the canvas's
//! chat shows an arrow in its color with its avatar and a tag saying what it does, resting on
//! the frame or layer its calls really work on, gliding when it moves and fading once the bot
//! stops.

use std::collections::HashMap;
use std::time::Instant;

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement as _, Styled as _, Task, Window, div, px, svg, white,
};
use gpui_component::h_flex;

use super::{FileWindow, spawn_api};
use crate::assets::{CURSOR_FILL, CURSOR_OUTLINE};
use crate::models::AgentSummary;
use crate::models::board::board_agent_name;
use crate::models::canvas::{FrameContent, PlacedFrame, find_layer, key_path};
use crate::models::canvas_cursors::{
    CURSOR_POLL, ChangeVerb, CursorAction, CursorStatus, FrameChange, Glide, Spot, describe_change, frame_spot,
    layer_label, parked_spot, step_label, target_name,
};
use crate::theme::{RADIUS_PILL, RushTheme, TYPE_MICRO};
use crate::views::chat::avatar::bot_accent;
use crate::views::chat::presence::{BotPresence, render_presence_avatar};

const AVATAR: f32 = 20.0;
const ARROW: f32 = 20.0;
/// The arrow's tip inside its 24-unit drawing, scaled to [`ARROW`].
const TIP: (f32, f32) = (5.0 * ARROW / 24.0, 3.0 * ARROW / 24.0);
const TAG_MAX_WIDTH: f32 = 280.0;

/// A cursor ready to draw.
struct DrawnCursor {
    bot_id: String,
    agent: Option<AgentSummary>,
    name: String,
    label: String,
    point: (f32, f32),
    outline: Option<(f32, f32, f32, f32)>,
    opacity: f32,
    presence: BotPresence,
    tool: Option<String>,
}

impl FileWindow {
    /// Asks where the bots are every [`CURSOR_POLL`] while the canvas is open.
    pub(super) fn poll_cursors(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CURSOR_POLL).await;
                if this.update(cx, |this, cx| this.load_cursors(cx)).is_err() {
                    break;
                }
            }
        })
    }

    fn load_cursors(&mut self, cx: &mut Context<Self>) {
        if self.cursors.loading || self.detail.is_none() {
            return;
        }
        let Some(api) = self.api(cx) else { return };
        self.cursors.loading = true;
        let (id, path) = (self.space_id.clone(), self.path.clone());
        spawn_api(&self.app_state, cx, async move { api.space_cursors(&id, &path).await }, |this, result, cx| {
            this.cursors.loading = false;
            // A bot just finished changing a frame: read it now so its cursor lands on the change.
            if let Ok(list) = result
                && this.cursors.apply(list, Instant::now())
            {
                this.load_canvas(cx);
            }
        });
    }

    /// Frames that appeared since the last read are being drawn by a bot.
    pub(super) fn note_new_frames(&mut self, added: Vec<String>) {
        let now = Instant::now();
        for path in added {
            self.cursors.note_change(&path, FrameChange { layer: None, verb: ChangeVerb::Drawing }, now);
        }
    }

    /// The frame at `key` was read again after a change: find where it changed.
    pub(super) fn note_frame_read(&mut self, key: &str) {
        let path = key_path(key).to_owned();
        let Some(old) = self.canvas.previous.remove(&path) else { return };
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
        let pages = self.canvas.detail.as_ref().map(|d| d.pages.clone()).unwrap_or_default();
        let aimed_on = (self.canvas.page().map(|p| p.folder.clone()).unwrap_or_default(), (zoom * 1000.0).round() as u32);
        let mut parked = 0;
        let mut on_frame: HashMap<String, usize> = HashMap::new();
        let mut drawn = Vec::new();
        for cursor in self.cursors.cursors.clone() {
            let opacity = self.cursors.opacity(&cursor.bot_id, now, reduced);
            if opacity <= 0.0 {
                continue;
            }
            let change = self.cursors.change_for(&cursor).cloned();
            let rest = cursor.at.as_ref().and_then(|step| Some((step, step.path.as_deref()?)));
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
                    let spot = frame_spot(origin, f.size, layer.as_ref().map(|l| &l.props), zoom, *slot, changing);
                    *slot += 1;
                    spot
                }
                None => {
                    parked += 1;
                    parked_spot(margin, parked - 1)
                }
            };
            let (label, presence, tool) = match status {
                CursorStatus::Done => ("Done".to_owned(), BotPresence::Done, None),
                CursorStatus::Thinking => ("Thinking".to_owned(), BotPresence::Thinking, None),
                CursorStatus::Step(step) => {
                    let target = step.path.as_deref().map(|p| target_name(p, &self.path, &pages));
                    let resting = cursor.at.as_ref().is_some_and(|at| at.seq == step.seq);
                    let named = layer.as_ref().map(layer_label);
                    let seen = change.as_ref().filter(|_| resting).map(|c| (c.verb, named.as_deref()));
                    let to = step.to.as_deref().map(|id| board_agent_name(id, &agents));
                    (step_label(step, target.as_deref(), seen, to.as_deref()), BotPresence::Working, Some(step.tool.clone()))
                }
            };
            let Some(shown) = self.cursors.shown.get_mut(&cursor.bot_id) else { continue };
            let snap = reduced || shown.glide.is_none() || shown.aimed_on.as_ref() != Some(&aimed_on);
            let glide = shown.glide.get_or_insert(Glide::at((spot.x, spot.y), now));
            glide.aim((spot.x, spot.y), now, snap);
            shown.aimed_on = Some(aimed_on.clone());
            let point = glide.position(now);
            drawn.push(DrawnCursor {
                agent: agents.iter().find(|a| a.id == cursor.bot_id).cloned(),
                name: board_agent_name(&cursor.bot_id, &agents),
                bot_id: cursor.bot_id.clone(),
                label,
                point,
                outline: spot.outline,
                opacity,
                presence,
                tool,
            });
        }
        if self.cursors.animating(now) {
            window.request_animation_frame();
        }
        drawn.into_iter().flat_map(|c| cursor_elements(c, rush)).collect()
    }
}

/// One cursor: the box it changes, its arrow, and its avatar with the tag.
fn cursor_elements(cursor: DrawnCursor, rush: RushTheme) -> Vec<AnyElement> {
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
            .child(svg().path(CURSOR_OUTLINE).absolute().size(px(ARROW)).text_color(white()))
            .child(svg().path(CURSOR_FILL).absolute().size(px(ARROW)).text_color(accent.fill))
            .into_any_element(),
    );
    out.push(
        h_flex()
            .absolute()
            .left(px(x + 10.0))
            .top(px(y + 14.0))
            .gap_1()
            .items_center()
            .opacity(cursor.opacity)
            .child(render_presence_avatar(
                format!("canvas-cursor-{}", cursor.bot_id),
                cursor.agent.as_ref(),
                &cursor.bot_id,
                AVATAR,
                cursor.presence,
                cursor.tool.as_deref(),
                false,
            ))
            .child(
                h_flex()
                    .h(px(20.0))
                    .max_w(px(TAG_MAX_WIDTH))
                    .px(px(7.0))
                    .gap_1()
                    .items_center()
                    .rounded(RADIUS_PILL)
                    .bg(accent.fill)
                    .text_size(TYPE_MICRO)
                    .text_color(accent.on_fill)
                    .whitespace_nowrap()
                    .child(div().flex_shrink_0().font_weight(FontWeight::MEDIUM).child(cursor.name))
                    .child(div().min_w_0().truncate().child(format!("· {}", cursor.label))),
            )
            .into_any_element(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrow_tip_sits_on_the_spot() {
        // The drawing's tip is at (5, 3) of 24 units.
        assert!((TIP.0 - 4.1667).abs() < 0.01 && (TIP.1 - 2.5).abs() < 0.01);
    }

    #[test]
    fn a_cursor_without_a_frame_waits_along_the_top() {
        let first = parked_spot(60.0, 0);
        let second = parked_spot(60.0, 1);
        assert_eq!((first.x, first.y), (60.0, 22.0));
        assert!(second.x > first.x + 100.0 && first.outline.is_none());
    }
}
