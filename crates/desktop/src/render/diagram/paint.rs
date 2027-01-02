use std::collections::HashSet;

use gpui::{
    AnyElement, App, Bounds, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, PathBuilder, Pixels, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, canvas, div, fill, outline, point,
    prelude::FluentBuilder as _, px, size,
};
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use rushdino_jsx::UiTone;

use crate::theme::TypeScale as _;
use crate::theme::{
    ICON_SM, RADIUS_MD, RADIUS_PILL, RADIUS_SM, RushTheme, Sideways, SmoothHoverExt as _,
    TYPE_MICRO, TYPE_SECONDARY, corner_icon, floating_surface, on_surface,
};

use super::layout::build_layout;
use super::types::{
    DiagramLayout, EdgeStyle, LaidOutSeqRow, NodeShape, SELF_CALL_REACH, edge_label_width,
    estimate_text_width, tone_palette,
};

/// A cubic curve: its start, its two control points and its end.
pub(super) type Curve = [(f32, f32); 4];

/// The part of `curve` between two of its shares, each 0 to 1, as a curve of its own.
pub(super) fn part_of(curve: Curve, from: f32, to: f32) -> Curve {
    let mix = |a: (f32, f32), b: (f32, f32), t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
    // The curve's blossom: its control points at any mix of the two ends.
    let at = |t: [f32; 3]| {
        let [p, q, r, s] = curve;
        let (a, b, c) = (mix(p, q, t[0]), mix(q, r, t[0]), mix(r, s, t[0]));
        mix(mix(a, b, t[1]), mix(b, c, t[1]), t[2])
    };
    [
        at([from, from, from]),
        at([from, from, to]),
        at([from, to, to]),
        at([to, to, to]),
    ]
}

/// The shares of `curve` that show beside its label, start to end: the line stops short of the
/// words, so they need nothing under them to read, whatever they lie on.
pub(super) fn beside_label(curve: Curve, label: Option<Bounds<Pixels>>) -> Vec<(f32, f32)> {
    const STEPS: u16 = 64;
    let Some(label) = label else {
        return vec![(0.0, 1.0)];
    };
    let share = |step: u16| f32::from(step) / f32::from(STEPS);
    let under: Vec<u16> = (0..=STEPS)
        .filter(|step| {
            let (x, y) = part_of(curve, share(*step), share(*step))[0];
            label.contains(&point(px(x), px(y)))
        })
        .collect();
    let (Some(first), Some(last)) = (under.first(), under.last()) else {
        return vec![(0.0, 1.0)];
    };
    [(0.0, share(*first)), (share(*last), 1.0)]
        .into_iter()
        .filter(|(from, to)| to > from)
        .collect()
}

fn eval_cubic_tangent(
    start: (f32, f32),
    ctrl1: (f32, f32),
    ctrl2: (f32, f32),
    end: (f32, f32),
) -> (f32, f32) {
    let dx = end.0 - ctrl2.0;
    let dy = end.1 - ctrl2.1;
    if dx.abs() > 0.01 || dy.abs() > 0.01 {
        return (dx, dy);
    }
    let dx2 = end.0 - ctrl1.0;
    let dy2 = end.1 - ctrl1.1;
    if dx2.abs() > 0.01 || dy2.abs() > 0.01 {
        return (dx2, dy2);
    }
    (end.0 - start.0, end.1 - start.1)
}

fn paint_arrow_head(ex: f32, ey: f32, dx: f32, dy: f32, color: Hsla, window: &mut Window) {
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.001 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let nx = -uy;
    let ny = ux;
    let size = 7.5_f32;
    let wing = 3.8_f32;
    let mut head = PathBuilder::fill();
    head.move_to(point(px(ex), px(ey)));
    head.line_to(point(
        px(ex - ux * size + nx * wing),
        px(ey - uy * size + ny * wing),
    ));
    head.line_to(point(
        px(ex - ux * size - nx * wing),
        px(ey - uy * size - ny * wing),
    ));
    head.close();
    if let Ok(built) = head.build() {
        window.paint_path(built, color);
    }
}

/// The smallest a diagram is drawn to fit its place: its text stays readable. Past that it
/// scrolls sideways.
pub(super) const LEAST_FIT: f32 = 0.7;
/// How far the zoom buttons go, and one press of them.
const ZOOM_RANGE: std::ops::RangeInclusive<f32> = 0.55..=2.0;
pub(super) const ZOOM_STEP: f32 = 1.15;

/// The room the last diagram had.
struct DiagramRoom(Pixels);

impl gpui::Global for DiagramRoom {}

/// The zoom that shows a diagram `width` wide whole in `shown`, never larger than drawn.
pub(super) fn zoom_to_fit(width: f32, shown: f32) -> f32 {
    (shown / width).clamp(LEAST_FIT, 1.0)
}

/// `zoom` after one press of a zoom button. It stops at 100% on its way past.
pub(super) fn zoom_step(zoom: f32, step: f32) -> f32 {
    let next = (zoom * step).clamp(*ZOOM_RANGE.start(), *ZOOM_RANGE.end());
    let passes = (zoom < 0.995 && next > 1.0) || (zoom > 1.005 && next < 1.0);
    if passes { 1.0 } else { next }
}

#[derive(IntoElement)]
pub struct NativeDiagram {
    id: SharedString,
    source: String,
    rush: RushTheme,
    controls: Vec<AnyElement>,
}

impl NativeDiagram {
    pub fn new(id: SharedString, source: String, rush: RushTheme) -> Self {
        Self {
            id,
            source,
            rush,
            controls: Vec::new(),
        }
    }

    /// Buttons of the caller's (each a `corner_icon`), after the zoom at the top right.
    pub fn controls(mut self, controls: impl IntoIterator<Item = AnyElement>) -> Self {
        self.controls.extend(controls);
        self
    }
}

impl RenderOnce for NativeDiagram {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = self.rush;
        let zoom_state = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "diagram-zoom"),
            cx,
            |_, _| None::<f32>,
        );
        let hover_state = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "diagram-hover"),
            cx,
            |_, _| None::<String>,
        );

        let sideways = Sideways::new(
            SharedString::from(format!("{}-scroll", self.id)),
            window,
            cx,
        );
        let hovered_id = hover_state.read(cx).clone();

        // Until this diagram has been laid out once, it most likely gets the room the last one had.
        if let Some(shown) = sideways.shown() {
            cx.set_global(DiagramRoom(shown));
        }
        let shown = cx.try_global::<DiagramRoom>().map(|room| room.0);

        let layout = match build_layout(&self.source, shown.map(f32::from)) {
            Ok(l) => l,
            Err(err) => {
                return v_flex()
                    .w_full()
                    .p_3()
                    .gap_1p5()
                    .rounded(RADIUS_MD)
                    .bg(rush.attention_surface)
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Icon::new(KitIcon::CircleAlert)
                                    .size(ICON_SM)
                                    .text_color(rush.attention_fill),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .type_size(TYPE_SECONDARY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rush.text)
                                    .child(format!("Could not render diagram: {err}")),
                            )
                            .children(self.controls),
                    )
                    .into_any_element();
            }
        };

        let (base_w, base_h) = layout.dimensions();
        let zoom = zoom_state
            .read(cx)
            .unwrap_or_else(|| shown.map_or(1.0, |shown| zoom_to_fit(base_w, shown.into())));
        let stage_w = base_w * zoom;
        let stage_h = base_h * zoom;
        let wide = shown.is_some_and(|shown| px(stage_w) - shown >= px(1.0));

        let zoom_to = |to: Option<f32>| {
            let zoom_state = zoom_state.clone();
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                zoom_state.update(cx, |zoom, cx| {
                    *zoom = to;
                    cx.notify();
                });
            }
        };

        let hovered_detail = match &layout {
            DiagramLayout::Flow { nodes, .. } => hovered_id
                .as_ref()
                .and_then(|hid| nodes.iter().find(|n| &n.id == hid))
                .and_then(|n| n.detail.clone()),
            _ => None,
        };

        let stage_body: AnyElement = match layout {
            DiagramLayout::Flow {
                groups,
                nodes,
                edges,
                ..
            } => {
                let edges_for_canvas = edges.clone();
                let groups_for_canvas = groups.clone();
                let nodes_for_canvas = nodes.clone();
                let hovered_for_canvas = hovered_id.clone();

                let group_overlays: Vec<AnyElement> = groups
                    .iter()
                    .map(|g| {
                        div()
                            .absolute()
                            .left(px(g.x * zoom + 10.0 * zoom))
                            .top(px(g.y * zoom + 5.0 * zoom))
                            .zoomed_size(TYPE_MICRO, zoom)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text_muted)
                            .child(g.title.clone())
                            .into_any_element()
                    })
                    .collect();

                let edge_label_overlays: Vec<AnyElement> = edges
                    .iter()
                    .filter_map(|e| {
                        let lbl = e.label.as_ref()?.clone();
                        let lw = edge_label_width(&lbl) * zoom;
                        let lh = 20.0 * zoom;
                        let dimmed = hovered_id
                            .as_ref()
                            .is_some_and(|hid| &e.from != hid && &e.to != hid);
                        // Its line stops short of it on both sides ([`beside_label`]).
                        Some(
                            div()
                                .absolute()
                                .left(px(e.label_x * zoom - lw * 0.5))
                                .top(px(e.label_y * zoom - lh * 0.5))
                                .w(px(lw))
                                .h(px(lh))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(dimmed, |d| d.text_color(rush.text_subtle.opacity(0.4)))
                                .when(!dimmed, |d| d.text_color(rush.text_muted))
                                .zoomed_size(TYPE_MICRO, zoom)
                                .child(lbl)
                                .into_any_element(),
                        )
                    })
                    .collect();

                let connected_nodes: HashSet<String> = hovered_id
                    .as_ref()
                    .map(|hid| {
                        let mut set = HashSet::from([hid.clone()]);
                        for e in &edges {
                            if &e.from == hid {
                                set.insert(e.to.clone());
                            } else if &e.to == hid {
                                set.insert(e.from.clone());
                            }
                        }
                        set
                    })
                    .unwrap_or_default();

                let node_overlays: Vec<AnyElement> = nodes
                    .into_iter()
                    .enumerate()
                    .map(|(idx, n)| {
                        if n.shape == NodeShape::Circle && n.lines.is_empty() {
                            return div().into_any_element();
                        }
                        let palette = tone_palette(n.tone, rush);
                        let dimmed = hovered_id.is_some() && !connected_nodes.contains(&n.id);
                        let active = hovered_id.as_deref() == Some(n.id.as_str());
                        let hs = hover_state.clone();
                        let nid = n.id.clone();

                        let card_radius = match n.shape {
                            NodeShape::Pill | NodeShape::Circle => RADIUS_PILL,
                            NodeShape::Rect | NodeShape::Entity => RADIUS_SM,
                            _ => RADIUS_MD,
                        };
                        let custom_canvas_shape =
                            matches!(n.shape, NodeShape::Diamond | NodeShape::Database);

                        div()
                            .id(SharedString::from(format!("{}-node-{idx}", self.id)))
                            .absolute()
                            .left(px(n.x * zoom))
                            .top(px(n.y * zoom))
                            .w(px(n.w * zoom))
                            .h(px(n.h * zoom))
                            .when(!custom_canvas_shape, |d| {
                                d.rounded(card_radius)
                                    .bg(palette.fill)
                                    .border_1()
                                    .border_color(if active {
                                        rush.accent
                                    } else {
                                        gpui::transparent_black()
                                    })
                            })
                            .when(dimmed, |d| d.opacity(0.42))
                            .on_hover(move |entered, _, cx| {
                                hs.update(cx, |cur, cx| {
                                    let changed = if *entered {
                                        if cur.as_deref() != Some(nid.as_str()) {
                                            *cur = Some(nid.clone());
                                            true
                                        } else {
                                            false
                                        }
                                    } else if cur.as_deref() == Some(nid.as_str()) {
                                        *cur = None;
                                        true
                                    } else {
                                        false
                                    };
                                    if changed {
                                        cx.notify();
                                    }
                                });
                            })
                            .child(if n.shape == NodeShape::Entity {
                                v_flex()
                                    .size_full()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .w_full()
                                            .px(px(10.0 * zoom))
                                            .py(px(4.0 * zoom))
                                            .border_b_1()
                                            .border_color(rush.hair2)
                                            .text_center()
                                            .truncate()
                                            .zoomed_size(TYPE_MICRO, zoom)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rush.text)
                                            .child(n.lines.join(" ")),
                                    )
                                    .child(
                                        v_flex()
                                            .px(px(10.0 * zoom))
                                            .py(px(4.0 * zoom))
                                            .gap(px(2.0 * zoom))
                                            .children(n.attrs.into_iter().map(|attr| {
                                                div()
                                                    .truncate()
                                                    .zoomed_size(TYPE_MICRO, zoom)
                                                    .text_color(rush.text_muted)
                                                    .child(attr)
                                            })),
                                    )
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .size_full()
                                    .px_2()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        div()
                                            .text_center()
                                            .zoomed_size(TYPE_MICRO, zoom)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rush.text)
                                            .child(n.lines.join("\n")),
                                    )
                                    .when(!n.sub_lines.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .text_center()
                                                .zoomed_size(TYPE_MICRO, zoom)
                                                .text_color(rush.text_muted)
                                                .child(n.sub_lines.join(", ")),
                                        )
                                    })
                                    .into_any_element()
                            })
                            .into_any_element()
                    })
                    .collect();

                div()
                    .relative()
                    .w(px(stage_w))
                    .h(px(stage_h))
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |_, bounds, window, _| {
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);

                                // Subgraph faces: a step lighter than the nodes on them.
                                for g in &groups_for_canvas {
                                    let face = Bounds::new(
                                        point(px(ox + g.x * zoom), px(oy + g.y * zoom)),
                                        size(px(g.w * zoom), px(g.h * zoom)),
                                    );
                                    let color = match g.tone {
                                        UiTone::Neutral => rush.inset(),
                                        tone => tone_palette(tone, rush).fill.opacity(0.5),
                                    };
                                    window.paint_quad(
                                        fill(face, color).corner_radii(RADIUS_MD * zoom),
                                    );
                                }

                                // Diamond, DB, and start/end Circle node geometries
                                for n in &nodes_for_canvas {
                                    let pal = tone_palette(n.tone, rush);
                                    let x = ox + n.x * zoom;
                                    let y = oy + n.y * zoom;
                                    let w = n.w * zoom;
                                    let h = n.h * zoom;
                                    if n.shape == NodeShape::Circle && n.lines.is_empty() {
                                        let r = (w.min(h) * 0.5).max(4.0);
                                        let cx = x + w * 0.5;
                                        let cy = y + h * 0.5;
                                        let mut dot = PathBuilder::fill();
                                        dot.move_to(point(px(cx - r), px(cy)));
                                        dot.curve_to(
                                            point(px(cx), px(cy - r)),
                                            point(px(cx - r), px(cy - r)),
                                        );
                                        dot.curve_to(
                                            point(px(cx + r), px(cy)),
                                            point(px(cx + r), px(cy - r)),
                                        );
                                        dot.curve_to(
                                            point(px(cx), px(cy + r)),
                                            point(px(cx + r), px(cy + r)),
                                        );
                                        dot.curve_to(
                                            point(px(cx - r), px(cy)),
                                            point(px(cx - r), px(cy + r)),
                                        );
                                        dot.close();
                                        if let Ok(built) = dot.build() {
                                            window.paint_path(built, rush.text_muted);
                                        }
                                    } else if n.shape == NodeShape::Diamond {
                                        let cx = x + w * 0.5;
                                        let cy = y + h * 0.5;
                                        let mut poly = PathBuilder::fill();
                                        poly.move_to(point(px(cx), px(y)));
                                        poly.line_to(point(px(x + w), px(cy)));
                                        poly.line_to(point(px(cx), px(y + h)));
                                        poly.line_to(point(px(x), px(cy)));
                                        poly.close();
                                        if let Ok(built) = poly.build() {
                                            window.paint_path(built, pal.fill);
                                        }
                                    } else if n.shape == NodeShape::Database {
                                        // A can: its lid and foot are half ellipses, and the
                                        // lid's near edge is one fine line.
                                        let lid = 6.0 * zoom;
                                        let bulge = lid * 4.0 / 3.0;
                                        let (left, right) = (px(x), px(x + w));
                                        let (top, foot) = (y + lid, y + h - lid);
                                        let mut body = PathBuilder::fill();
                                        body.move_to(point(left, px(top)));
                                        body.cubic_bezier_to(
                                            point(right, px(top)),
                                            point(left, px(top - bulge)),
                                            point(right, px(top - bulge)),
                                        );
                                        body.line_to(point(right, px(foot)));
                                        body.cubic_bezier_to(
                                            point(left, px(foot)),
                                            point(right, px(foot + bulge)),
                                            point(left, px(foot + bulge)),
                                        );
                                        body.close();
                                        if let Ok(built) = body.build() {
                                            window.paint_path(built, pal.fill);
                                        }
                                        let mut edge = PathBuilder::stroke(px(1.0));
                                        edge.move_to(point(left, px(top)));
                                        edge.cubic_bezier_to(
                                            point(right, px(top)),
                                            point(left, px(top + bulge)),
                                            point(right, px(top + bulge)),
                                        );
                                        if let Ok(built) = edge.build() {
                                            window.paint_path(built, rush.border_strong);
                                        }
                                    }
                                }

                                // Cubic Bezier edges + arrowheads (non-highlighted first, hovered edges on top)
                                for draw_hits in [false, true] {
                                    for e in &edges_for_canvas {
                                        let is_hit = hovered_for_canvas
                                            .as_ref()
                                            .is_some_and(|hid| &e.from == hid || &e.to == hid);
                                        if is_hit != draw_hits {
                                            continue;
                                        }
                                        let is_dim = hovered_for_canvas.is_some() && !is_hit;
                                        let color = if is_hit {
                                            rush.accent
                                        } else if is_dim {
                                            rush.text_muted.opacity(0.25)
                                        } else {
                                            rush.text_muted.opacity(0.85)
                                        };
                                        let sw = match e.style {
                                            EdgeStyle::Thick => 2.2,
                                            _ => {
                                                if is_hit {
                                                    1.9
                                                } else {
                                                    1.4
                                                }
                                            }
                                        };
                                        let sx = ox + e.sx * zoom;
                                        let sy = oy + e.sy * zoom;
                                        let c1x = ox + e.c1x * zoom;
                                        let c1y = oy + e.c1y * zoom;
                                        let c2x = ox + e.c2x * zoom;
                                        let c2y = oy + e.c2y * zoom;
                                        let ex = ox + e.ex * zoom;
                                        let ey = oy + e.ey * zoom;
                                        let curve = [(sx, sy), (c1x, c1y), (c2x, c2y), (ex, ey)];
                                        let label = e.label.as_ref().map(|label| {
                                            let w = edge_label_width(label) * zoom;
                                            let h = 20.0 * zoom;
                                            Bounds::new(
                                                point(
                                                    px(ox + e.label_x * zoom - w * 0.5),
                                                    px(oy + e.label_y * zoom - h * 0.5),
                                                ),
                                                size(px(w), px(h)),
                                            )
                                        });
                                        for (from, to) in beside_label(curve, label) {
                                            let mut pb = PathBuilder::stroke(px(sw));
                                            if e.style == EdgeStyle::Dashed {
                                                pb = pb.dash_array(&[px(5.0), px(4.0)]);
                                            }
                                            let [start, c1, c2, end] = part_of(curve, from, to)
                                                .map(|(x, y)| point(px(x), px(y)));
                                            pb.move_to(start);
                                            pb.cubic_bezier_to(end, c1, c2);
                                            if let Ok(built) = pb.build() {
                                                window.paint_path(built, color);
                                            }
                                        }
                                        if e.arrow {
                                            let (dx, dy) = eval_cubic_tangent(
                                                (sx, sy),
                                                (c1x, c1y),
                                                (c2x, c2y),
                                                (ex, ey),
                                            );
                                            paint_arrow_head(ex, ey, dx, dy, color, window);
                                        }
                                    }
                                }
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(group_overlays)
                    .children(edge_label_overlays)
                    .children(node_overlays)
                    .into_any_element()
            }
            DiagramLayout::Sequence {
                participants,
                rows,
                blocks,
                lifeline_top,
                lifeline_bottom,
                ..
            } => {
                let p_canvas = participants.clone();
                let r_canvas = rows.clone();
                let b_canvas = blocks.clone();

                let p_overlays: Vec<AnyElement> = participants
                    .into_iter()
                    .map(|p| {
                        div()
                            .absolute()
                            .left(px(p.x * zoom))
                            .top(px(p.y * zoom))
                            .w(px(p.w * zoom))
                            .h(px(p.h * zoom))
                            .flex()
                            .items_center()
                            .justify_center()
                            .px_2()
                            .rounded(RADIUS_MD)
                            .bg(rush.fill)
                            .truncate()
                            .zoomed_size(TYPE_MICRO, zoom)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rush.text)
                            .child(p.label)
                            .into_any_element()
                    })
                    .collect();

                let block_overlays: Vec<AnyElement> = blocks
                    .into_iter()
                    .flat_map(|b| {
                        let mut els = Vec::new();
                        els.push(
                            div()
                                .absolute()
                                .left(px((b.x + 8.0) * zoom))
                                .top(px((b.y + 3.0) * zoom))
                                .px_1p5()
                                .py_0p5()
                                .rounded(RADIUS_SM)
                                .bg(rush.accent_surface)
                                .zoomed_size(TYPE_MICRO, zoom)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rush.accent_text)
                                .child(if b.label.is_empty() {
                                    b.kind
                                } else {
                                    format!("{} [{}]", b.kind, b.label)
                                })
                                .into_any_element(),
                        );
                        for (ey, elbl) in b.else_lines {
                            if !elbl.is_empty() {
                                els.push(
                                    div()
                                        .absolute()
                                        .left(px((b.x + 10.0) * zoom))
                                        .top(px((ey + 2.0) * zoom))
                                        .zoomed_size(TYPE_MICRO, zoom)
                                        .text_color(rush.text_muted)
                                        .child(format!("[else: {elbl}]"))
                                        .into_any_element(),
                                );
                            }
                        }
                        els
                    })
                    .collect();

                let row_overlays: Vec<AnyElement> = rows
                    .into_iter()
                    .filter_map(|r| match r {
                        LaidOutSeqRow::Note { x, y, w, h, text } => Some(
                            div()
                                .absolute()
                                .left(px(x * zoom))
                                .top(px(y * zoom))
                                .w(px(w * zoom))
                                .h(px(h * zoom))
                                .flex()
                                .items_center()
                                .justify_center()
                                .px_2()
                                .rounded(RADIUS_SM)
                                .bg(rush.accent_surface)
                                .truncate()
                                .zoomed_size(TYPE_MICRO, zoom)
                                .text_color(rush.text)
                                .child(text)
                                .into_any_element(),
                        ),
                        LaidOutSeqRow::Msg {
                            from_x,
                            to_x,
                            y,
                            text,
                            self_call,
                            ..
                        } => {
                            if text.is_empty() {
                                return None;
                            }
                            let lw = (estimate_text_width(&text, 11.5) + 12.0).max(40.0) * zoom;
                            let lx = if self_call {
                                (from_x + SELF_CALL_REACH) * zoom
                            } else {
                                (from_x + to_x) * 0.5 * zoom - lw * 0.5
                            };
                            let ly = if self_call {
                                (y - 8.0) * zoom
                            } else {
                                (y - 20.0) * zoom
                            };
                            Some(
                                on_surface(div(), None, &rush, Into::into)
                                    .absolute()
                                    .left(px(lx))
                                    .top(px(ly))
                                    .px_1()
                                    .whitespace_nowrap()
                                    .zoomed_size(TYPE_MICRO, zoom)
                                    .text_color(rush.text)
                                    .child(text)
                                    .into_any_element(),
                            )
                        }
                    })
                    .collect();

                div()
                    .relative()
                    .w(px(stage_w))
                    .h(px(stage_h))
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |_, bounds, window, _| {
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);

                                // Alt/opt blocks
                                for b in &b_canvas {
                                    let x = ox + b.x * zoom;
                                    let y = oy + b.y * zoom;
                                    let w = b.w * zoom;
                                    let h = b.h * zoom;
                                    let frame =
                                        Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
                                    window.paint_quad(
                                        outline(frame, rush.hair2, gpui::BorderStyle::Solid)
                                            .corner_radii(RADIUS_MD * zoom),
                                    );
                                    for (ey, _) in &b.else_lines {
                                        let mut div_line = PathBuilder::stroke(px(1.0))
                                            .dash_array(&[px(4.0), px(3.0)]);
                                        div_line.move_to(point(px(x), px(oy + *ey * zoom)));
                                        div_line.line_to(point(px(x + w), px(oy + *ey * zoom)));
                                        if let Ok(built) = div_line.build() {
                                            window.paint_path(built, rush.border);
                                        }
                                    }
                                }

                                // Lifelines
                                for p in &p_canvas {
                                    let mut line = PathBuilder::stroke(px(1.2))
                                        .dash_array(&[px(4.0), px(4.0)]);
                                    line.move_to(point(
                                        px(ox + p.cx * zoom),
                                        px(oy + lifeline_top * zoom),
                                    ));
                                    line.line_to(point(
                                        px(ox + p.cx * zoom),
                                        px(oy + lifeline_bottom * zoom),
                                    ));
                                    if let Ok(built) = line.build() {
                                        window.paint_path(built, rush.border_strong);
                                    }
                                }

                                // Sequence messages
                                for r in &r_canvas {
                                    if let LaidOutSeqRow::Msg {
                                        from_x,
                                        to_x,
                                        y,
                                        dashed,
                                        self_call,
                                        ..
                                    } = r
                                    {
                                        let mut pb = PathBuilder::stroke(px(1.4));
                                        if *dashed {
                                            pb = pb.dash_array(&[px(5.0), px(4.0)]);
                                        }
                                        let fx = ox + from_x * zoom;
                                        let tx = ox + to_x * zoom;
                                        let py = oy + y * zoom;
                                        if *self_call {
                                            pb.move_to(point(px(fx), px(py - 8.0)));
                                            pb.cubic_bezier_to(
                                                point(px(fx + 2.0), px(py + 12.0)),
                                                point(px(fx + 36.0), px(py - 8.0)),
                                                point(px(fx + 36.0), px(py + 12.0)),
                                            );
                                            if let Ok(built) = pb.build() {
                                                window.paint_path(built, rush.text);
                                            }
                                            paint_arrow_head(
                                                fx + 2.0,
                                                py + 12.0,
                                                -1.0,
                                                0.0,
                                                rush.text,
                                                window,
                                            );
                                        } else {
                                            let dir = if tx >= fx { 1.0 } else { -1.0 };
                                            pb.move_to(point(px(fx), px(py)));
                                            pb.line_to(point(px(tx - dir * 3.0), px(py)));
                                            if let Ok(built) = pb.build() {
                                                window.paint_path(built, rush.text);
                                            }
                                            paint_arrow_head(tx, py, dir, 0.0, rush.text, window);
                                        }
                                    }
                                }
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(block_overlays)
                    .children(p_overlays)
                    .children(row_overlays)
                    .into_any_element()
            }
            DiagramLayout::Timeline {
                title,
                axis_y,
                cards,
                ..
            } => {
                let c_canvas = cards.clone();
                let card_overlays: Vec<AnyElement> = cards
                    .into_iter()
                    .enumerate()
                    .map(|(idx, c)| {
                        let pal = tone_palette(c.tone, rush);
                        div()
                            .id(SharedString::from(format!("{}-tl-{idx}", self.id)))
                            .absolute()
                            .left(px(c.x * zoom))
                            .top(px(c.y * zoom))
                            .w(px(c.w * zoom))
                            .h(px(c.h * zoom))
                            .p(px(10.0 * zoom))
                            .rounded(RADIUS_MD)
                            // The step's own colour says the tone; the card stays quiet.
                            .bg(rush.inset())
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .zoomed_size(TYPE_MICRO, zoom)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.fg)
                                            .child(c.step),
                                    )
                                    .child(
                                        div()
                                            .zoomed_size(TYPE_MICRO, zoom)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rush.text)
                                            .child(c.title_lines.join("\n")),
                                    )
                                    .when(!c.detail_lines.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .zoomed_size(TYPE_MICRO, zoom)
                                                .text_color(rush.text_muted)
                                                .child(c.detail_lines.join(" ")),
                                        )
                                    }),
                            )
                            .into_any_element()
                    })
                    .collect();

                div()
                    .relative()
                    .w(px(stage_w))
                    .h(px(stage_h))
                    .when_some(title, |d, t| {
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .top(px(10.0 * zoom))
                                .zoomed_size(TYPE_SECONDARY, zoom)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rush.text)
                                .child(t),
                        )
                    })
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |_, bounds, window, _| {
                                if c_canvas.is_empty() {
                                    return;
                                }
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);
                                let first_x = ox + c_canvas[0].cx * zoom;
                                let last_x = ox + c_canvas[c_canvas.len() - 1].cx * zoom;
                                let ay = oy + axis_y * zoom;

                                let mut axis = PathBuilder::stroke(px(2.0));
                                axis.move_to(point(px(first_x), px(ay)));
                                axis.line_to(point(px(last_x), px(ay)));
                                if let Ok(built) = axis.build() {
                                    window.paint_path(built, rush.border_strong);
                                }
                                for c in &c_canvas {
                                    let pal = tone_palette(c.tone, rush);
                                    let cx = ox + c.cx * zoom;
                                    let r = 5.5_f32;
                                    let mut dot = PathBuilder::fill();
                                    dot.move_to(point(px(cx - r), px(ay)));
                                    dot.curve_to(
                                        point(px(cx), px(ay - r)),
                                        point(px(cx - r), px(ay - r)),
                                    );
                                    dot.curve_to(
                                        point(px(cx + r), px(ay)),
                                        point(px(cx + r), px(ay - r)),
                                    );
                                    dot.curve_to(
                                        point(px(cx), px(ay + r)),
                                        point(px(cx + r), px(ay + r)),
                                    );
                                    dot.curve_to(
                                        point(px(cx - r), px(ay)),
                                        point(px(cx - r), px(ay + r)),
                                    );
                                    dot.close();
                                    if let Ok(built) = dot.build() {
                                        window.paint_path(built, pal.fg);
                                    }
                                }
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(card_overlays)
                    .into_any_element()
            }
        };

        let toolbar = h_flex()
            .w_full()
            .items_center()
            .justify_end()
            .gap_2()
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .child(
                        corner_icon(
                            SharedString::from(format!("{}-zoom-out", self.id)),
                            KitIcon::Minus,
                            "Zoom out",
                        )
                        .on_click(zoom_to(Some(zoom_step(zoom, 1.0 / ZOOM_STEP)))),
                    )
                    .child(
                        div()
                            .w(px(38.0))
                            .text_center()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(format!("{}%", (zoom * 100.0).round() as i32)),
                    )
                    .child(
                        corner_icon(
                            SharedString::from(format!("{}-zoom-in", self.id)),
                            KitIcon::Plus,
                            "Zoom in",
                        )
                        .on_click(zoom_to(Some(zoom_step(zoom, ZOOM_STEP)))),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{}-zoom-reset", self.id)))
                            .px_1p5()
                            .py_0p5()
                            .rounded(RADIUS_SM)
                            .cursor_pointer()
                            .smooth()
                            .hover_bg(rush.fill)
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child("Reset")
                            .on_click(zoom_to(None)),
                    )
                    .children(self.controls),
            );

        // Open on the page like a table or a chart: its boxes are all the frame it has.
        let content = v_flex().w_full().gap_1().child(toolbar).child(
            div()
                .relative()
                .w_full()
                .child(sideways.show(stage_body, wide, None, &rush).w_full())
                .when_some(hovered_detail, |d, detail| {
                    d.child(
                        floating_surface(div(), &rush)
                            .absolute()
                            .bottom_2()
                            .left_0()
                            .max_w(px(360.0))
                            .px_2p5()
                            .py_1()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .truncate()
                            .child(detail),
                    )
                }),
        );

        content.into_any_element()
    }
}
