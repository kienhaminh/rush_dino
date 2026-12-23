//! Where the bots' cursors rest on the canvas board: on the frame or layer their calls work on.

use std::collections::HashMap;
use std::time::Instant;

use gpui::{AnyElement, Context, Window};

use super::super::cursors::Resting;
use super::FilePage;
use crate::models::canvas::cursors::{describe_change, frame_spot, target_name};
use crate::models::canvas::{
    FrameContent, FrameKind, LayerProps, PlacedFrame, find_layer, index, key_path,
};
use crate::models::cursors::{Change, ChangeVerb, FileCursor, find_area, parked_spot};
use crate::theme::RushTheme;

/// Where bots that work on no frame wait: this far under the top of the board.
const PARKED_TOP: f32 = 22.0;

impl FilePage {
    /// Frames that appeared since the last read are being drawn by a bot.
    pub(super) fn note_new_frames(&mut self, added: Vec<String>) {
        let now = Instant::now();
        for path in added {
            let drawn = Change {
                verb: ChangeVerb::Drawing,
                what: None,
                about: String::new(),
                spots: Vec::new(),
            };
            self.cursors.note_changes(&path, vec![drawn], now);
        }
    }

    /// The canvas was read again: `before` is where its frames were. Those someone else moved are
    /// where the bot that wrote the index works.
    pub(super) fn note_moved_frames(&mut self, before: &[PlacedFrame]) {
        let Some(detail) = &self.canvas.detail else {
            return;
        };
        let index = format!("{}/{}", self.path, index::FILE);
        let mut moved = Vec::new();
        for frame in before {
            let path = &frame.frame.path;
            let Some(place) = detail.index.places.get(index::key(&self.path, path)) else {
                continue;
            };
            let size = place.size.unwrap_or(frame.size);
            if (place.x, place.y) != (frame.x, frame.y)
                || frame.frame.kind == FrameKind::Html && size != frame.size
            {
                moved.push(Change {
                    verb: ChangeVerb::Moving,
                    what: Some(frame.frame.name.clone()),
                    about: frame.frame.name.clone(),
                    spots: vec![path.clone()],
                });
            }
        }
        self.cursors.note_changes(&index, moved, Instant::now());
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
            self.cursors
                .note_changes(&path, vec![change], Instant::now());
        }
    }

    /// The frame a bot works on, of these.
    pub(super) fn frame_of_cursor<'a>(
        &self,
        cursor: &FileCursor,
        placed: &'a [PlacedFrame],
    ) -> Option<&'a PlacedFrame> {
        let worked_on = cursor.at.as_ref().and_then(|step| step.path.as_deref());
        // Who moves frames works on the index, and is at the frame they moved.
        let moved = self
            .cursors
            .change_for(cursor)
            .and_then(|c| c.spots.first());
        placed
            .iter()
            .find(|p| Some(p.frame.path.as_str()) == worked_on)
            .or_else(|| placed.iter().find(|p| Some(&p.frame.path) == moved))
            .or_else(|| {
                // A bot that touched no frame yet is at the one it said it works on.
                let area = cursor.area.as_deref()?;
                let ix = find_area(area, placed.iter().map(|p| p.frame.name.as_str()))?;
                placed.get(ix)
            })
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
        let pages = self
            .canvas
            .detail
            .as_ref()
            .map(|d| d.pages.clone())
            .unwrap_or_default();
        let board = format!(
            "{}@{zoom:.3}",
            self.canvas
                .page()
                .map(|p| p.folder.clone())
                .unwrap_or_default()
        );
        let mut parked = 0;
        let mut on_frame: HashMap<String, usize> = HashMap::new();
        let mut resting = Vec::new();
        for cursor in self.shown_cursors(cx) {
            let frame = self.frame_of_cursor(&cursor, placed);
            if frame.is_none()
                && self
                    .frame_of_cursor(&cursor, &self.canvas.placed())
                    .is_some()
            {
                // It is at another slide, and the list shows it there.
                continue;
            }
            let change = self.cursors.change_for(&cursor);
            let mut layer = frame.and_then(|f| {
                let id = change?.spots.first()?;
                find_layer(&self.canvas.parsed(&f.frame)?.layers, id).cloned()
            });
            // A running frame knows where its elements lie, whatever its markup says of it.
            if let (Some(f), Some(layer)) = (frame, &mut layer)
                && let Some([x, y, w, h]) = self.live.bounds_of(&f.frame.path, layer.node)
            {
                layer.props = LayerProps {
                    x: Some(x),
                    y: Some(y),
                    width: Some(w),
                    height: Some(h),
                };
            }
            let spot = match frame {
                Some(f) => {
                    let slot = on_frame.entry(f.frame.path.clone()).or_default();
                    let origin = (margin + f.x as f32 * zoom, top + f.y as f32 * zoom);
                    let spot = frame_spot(
                        origin,
                        f.size,
                        layer.as_ref().map(|l| &l.props),
                        zoom,
                        *slot,
                        self.is_changing(&cursor, now),
                    );
                    *slot += 1;
                    spot
                }
                None => {
                    parked += 1;
                    parked_spot((super::MARGIN, PARKED_TOP), parked - 1)
                }
            };
            let label = self.cursor_label(
                &cursor,
                frame.map(|f| f.frame.name.as_str()),
                |path| target_name(path, &self.path, &pages),
                now,
                cx,
            );
            // The board under it moved, or shows something else.
            let ground = frame.map_or((0.0, 0.0), |_| (margin, top));
            let on = (board.clone(), ground);
            let carried = self
                .cursors
                .shown
                .get(&cursor.bot_id)
                .is_some_and(|shown| shown.aimed_on.as_ref() != Some(&on));
            resting.push(Resting {
                cursor,
                spot,
                label,
                on,
                carried,
            });
        }
        self.draw_cursors(resting, rush, window, cx)
    }
}
