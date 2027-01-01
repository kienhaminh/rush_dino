//! The canvas on screen while its frames run: the board, the bots' cursors over it, and the dock.
use gpui::{
    AnyElement, Context, IntoElement as _, ParentElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _,
};
use gpui_component::{Disableable as _, Selectable as _};
use gpui_kit_assets::IconName;
use serde_json::json;

use super::deck::turn_by;
use super::{FilePage, Panel};
use crate::models::canvas::edit::ShapeKind;
use crate::models::canvas::{
    FrameContent, Layer, PlacedFrame, find_layer, frame_key, markup, parts,
};
use crate::theme::{RushTheme, action_icon, dock, dock_gap, dock_number, ghost_button};
use crate::views::composer::Picked;
use crate::views::file_page::header::notice_line;

/// A frame's layers up to this many are all listed. Of more, only those around the picked one.
const ALL_LAYERS: usize = 100;

fn count(layers: &[Layer]) -> usize {
    layers.iter().map(|layer| 1 + count(&layer.children)).sum()
}

fn holds(layer: &Layer, id: &str) -> bool {
    layer.id == id || layer.children.iter().any(|child| holds(child, id))
}

/// The layers the list shows, each with its depth. A long list opens only what leads to the
/// picked layer, and what is in it.
pub(super) fn listed<'a>(layers: &'a [Layer], picked: Option<&str>) -> Vec<(usize, &'a Layer)> {
    fn list<'a>(
        layers: &'a [Layer],
        picked: Option<&str>,
        all: bool,
        depth: usize,
        out: &mut Vec<(usize, &'a Layer)>,
    ) {
        for layer in layers {
            out.push((depth, layer));
            let leads = match picked {
                Some(id) => holds(layer, id),
                // With nothing picked, down to where the frame branches.
                None => layers.len() == 1,
            };
            if all || leads {
                list(&layer.children, picked, all, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    list(layers, picked, count(layers) <= ALL_LAYERS, 1, &mut out);
    out
}

/// `, line 4` or `, lines 4 to 9`.
fn lines_text((from, to): (usize, usize)) -> String {
    if from == to {
        format!(", line {from}")
    } else {
        format!(", lines {from} to {to}")
    }
}

impl FilePage {
    pub(super) fn render_running_board(
        &mut self,
        placed: &[PlacedFrame],
        layers_open: bool,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.hide_board(false, cx);
        #[cfg(target_os = "macos")]
        let board = self.board_view(window, cx);
        #[cfg(not(target_os = "macos"))]
        let board: Option<gpui::Div> = None;
        self.tell_board(&rush, cx);
        let cursors = match self.live.view {
            Some(view) => {
                let origin = (view.x as f32, view.y as f32);
                self.render_cursors(placed, origin, view.z as f32, rush, window, cx)
            }
            None => Vec::new(),
        };
        self.live.followed = !cursors.is_empty();
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rush.sunken)
            .children(board.map(|board| div().absolute().inset_0().child(board)))
            // Without frames there is one thing to say or do, in the middle of the board.
            .when(placed.is_empty(), |this| {
                this.child(self.render_no_frames(rush, cx))
            })
            .children(cursors)
            .when(!placed.is_empty(), |this| {
                this.child(dock(self.board_tools(layers_open, &rush, cx), &rush))
            })
            .into_any_element()
    }

    /// Keys nothing on the page took while the app has them, not the board.
    pub(in super::super) fn canvas_key(&mut self, keys: &gpui::Keystroke, cx: &mut Context<Self>) {
        let command = keys.modifiers.platform;
        let turn = turn_by(&keys.key).filter(|_| self.is_deck());
        if let Some(to) = turn {
            self.turn_slide(to, cx);
            return cx.stop_propagation();
        }
        match keys.key.as_str() {
            "z" if command => self.canvas_undo(keys.modifiers.shift, cx),
            "d" if command && self.live.runs() => self.duplicate_picked(cx),
            "backspace" | "delete" if !command && self.live.runs() => self.delete_picked(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The picked element, frame or frames, and where in which file the bots find it.
    pub(in super::super) fn canvas_selection(&self) -> Option<Picked> {
        let label = self.canvas.selection_label()?;
        let picked = self.canvas.picked_frames();
        let mut place = picked
            .iter()
            .map(|placed| placed.frame.path.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if let [frame] = picked.as_slice() {
            let frame = &frame.frame;
            let layer = self.canvas.selected_layer.as_deref();
            let layer = layer.and_then(|id| find_layer(&self.canvas.parsed(frame)?.layers, id));
            let element = self.live.element().map(|(_, info)| (info.node, &info.tag));
            let shared = &self.canvas_editor.shared;
            let part = element.and_then(|(node, tag)| Some((shared.script_of(node)?, tag)));
            if let Some(((script, node), tag)) = part {
                let lines = shared.text(script).and_then(|js| parts::lines(js, node));
                let lines = lines.map(lines_text).unwrap_or_default();
                place = format!("<{tag}> of {place}, which {script}{lines} draws");
            } else if let Some((node, tag)) =
                element.or(layer.map(|layer| (layer.node, &layer.tag)))
                && let Some(FrameContent::Ready { content, .. }) =
                    self.canvas.frames.get(&frame_key(frame))
                && let Some((from, to)) = markup::lines(content, frame.kind, node)
            {
                place = format!("<{tag}> in {place}{}", lines_text((from, to)));
            }
        }
        Some(Picked {
            label,
            place: Some(place),
        })
    }

    pub(in super::super) fn drop_canvas_selection(&mut self) {
        self.canvas.select_frame(None);
        self.live.let_go();
    }

    /// What there is to say of the frames: that they do not run, that they cannot be moved, or
    /// what went wrong in them.
    pub(super) fn board_notice(
        &self,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(failed) = &self.live.failed {
            let again = ghost_button("canvas-run-again")
                .label("Run Again")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.live.try_again();
                    cx.notify();
                }))
                .into_any_element();
            return Some(notice_line(self.said(failed), true, vec![again], rush));
        }
        if let Some(problem) = self.canvas.deck().and_then(|deck| deck.problem.as_ref()) {
            let said = format!("The slides are in the order of their names: {problem}");
            return Some(notice_line(said, true, Vec::new(), rush));
        }
        let index = self.canvas.detail.as_ref().map(|detail| &detail.index);
        if let Some(problem) = index.and_then(|index| index.problem.as_ref()) {
            let said = format!("Frames lie in rows, not where they were put: {problem}");
            return Some(notice_line(said, true, Vec::new(), rush));
        }
        let problems = self.live.problems();
        let first = problems.first()?;
        let said = match problems.len() {
            1 => self.said("Something in a frame failed.") + " " + first,
            count => {
                format!("{count} ") + &self.said("things in these frames failed. First: ") + first
            }
        };
        let actions = vec![
            ghost_button("canvas-problems-ask")
                .label("Ask the Team to Fix It")
                .on_click(cx.listener(|this, _, window, cx| {
                    let problems = this.live.problems().join("\n");
                    let text = this.said("Fix what fails in these frames:") + "\n" + &problems;
                    this.team
                        .update(cx, |team, cx| team.suggest(text, window, cx));
                    this.canvas_editor.panel = Panel::Team;
                    this.canvas_editor.open = Some(true);
                    cx.notify();
                }))
                .into_any_element(),
            action_icon("canvas-problems-hide", IconName::X, "Hide")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.live.problems_hidden = true;
                    cx.notify();
                }))
                .into_any_element(),
        ];
        Some(notice_line(said, false, actions, rush))
    }

    fn board_tools(
        &self,
        layers_open: bool,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let using = self.live.using;
        let picked = self.canvas.picked_frames();
        let busy = self.canvas_is_creating() || using;
        let can_draw =
            matches!(picked.as_slice(), [frame] if self.canvas_source(&frame.frame.path).is_ok());
        let deck = self.is_deck();
        // On a deck these are for what is on the slide. Slides have the list, where nobody deletes
        // one for having thought something on it was picked.
        let nothing = picked.is_empty() || (deck && self.live.element().is_none());
        let layers = self.layers_toggle(layers_open, cx);
        let shape = |id: &'static str, icon, label: &'static str, kind: ShapeKind| {
            action_icon(id, icon, label)
                .disabled(busy || !can_draw)
                .on_click(cx.listener(move |this, _, _, cx| this.add_canvas_shape(kind, cx)))
                .into_any_element()
        };
        let zoom = |id: &'static str, icon, label: &'static str, how: serde_json::Value| {
            action_icon(id, icon, label)
                .on_click(cx.listener(move |this, _, _, _| this.live.tell("zoom", &how)))
                .into_any_element()
        };
        vec![
            layers,
            dock_gap(rush).into_any_element(),
            self.new_frame_button()
                .disabled(busy)
                .on_click(cx.listener(|this, _, _, cx| this.create_canvas_frame(cx)))
                .into_any_element(),
            shape(
                "canvas-add-rect",
                IconName::Square,
                "Add rectangle",
                ShapeKind::Rect,
            ),
            shape(
                "canvas-add-ellipse",
                IconName::Circle,
                "Add ellipse",
                ShapeKind::Ellipse,
            ),
            shape(
                "canvas-add-text",
                IconName::Type,
                "Add text",
                ShapeKind::Text,
            ),
            action_icon("canvas-duplicate", IconName::Copy, "Duplicate  ⌘D")
                .disabled(busy || nothing)
                .on_click(cx.listener(|this, _, _, cx| this.duplicate_picked(cx)))
                .into_any_element(),
            action_icon("canvas-delete", IconName::Trash, "Delete  ⌫")
                .disabled(busy || nothing)
                .on_click(cx.listener(|this, _, _, cx| this.delete_picked(cx)))
                .into_any_element(),
            dock_gap(rush).into_any_element(),
            action_icon(
                "canvas-use",
                IconName::Play,
                if using {
                    "Back to editing  esc"
                } else if deck {
                    "Try the slide"
                } else {
                    "Try the frames"
                },
            )
            .selected(using)
            .toggled(using)
            .on_click(cx.listener(move |this, _, _, cx| this.use_frames(!using, cx)))
            .into_any_element(),
            dock_gap(rush).into_any_element(),
            zoom(
                "canvas-zoom-out",
                IconName::Minus,
                "Zoom out  ⌘−",
                json!({ "by": -1 }),
            ),
            dock_number(
                format!("{}%", (self.live.zoom() * 100.0).round()),
                40.0,
                rush,
            ),
            zoom(
                "canvas-zoom-in",
                IconName::Plus,
                "Zoom in  ⌘+",
                json!({ "by": 1 }),
            ),
            zoom(
                "canvas-fit",
                IconName::Scan,
                if deck {
                    "Fit slide  ⌘1"
                } else {
                    "Fit canvas  ⌘1"
                },
                json!({ "fit": true }),
            ),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::canvas::{FrameKind, parse_frame};

    #[test]
    fn listed_layers_collapse_long_lists_and_expand_around_selection() {
        let items = "<li><b>one</b></li>".repeat(60);
        let page = format!("<main><ul>{items}</ul><p>end</p></main>");
        let layers = parse_frame(&page, FrameKind::Html).layers;
        let names = |picked: Option<&str>| {
            listed(&layers, picked)
                .iter()
                .map(|(depth, layer)| (*depth, layer.tag.clone()))
                .collect::<Vec<_>>()
        };
        let tag = |depth: usize, tag: &str| (depth, tag.to_owned());
        assert_eq!(
            names(None),
            [tag(1, "main"), tag(2, "ul"), tag(2, "p")],
            "down to where it branches"
        );
        let second = layers[0].children[0].children[1].children[0].id.clone();
        let shown = names(Some(&second));
        assert_eq!(shown.len(), 3 + 60 + 1);
        assert_eq!(shown[4], tag(4, "b"));

        let short = parse_frame("<main><p>a <b>b</b></p></main>", FrameKind::Html).layers;
        assert_eq!(listed(&short, None).len(), 3);
    }
}
