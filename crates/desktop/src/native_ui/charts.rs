//! A chart in a bot's reply, drawn the way macOS draws its own: the data is the loudest part of
//! it, the value axis stands on the trailing side so the plot starts on the prose's edge, and the
//! pointer anywhere over the plot reads the values at that point.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Corners, Div, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, PathBuilder, Pixels, RenderOnce, Role, ShapedLine,
    SharedString, StatefulInteractiveElement as _, Styled as _, TextAlign, TextRun, Window, canvas,
    div, fill, point, prelude::FluentBuilder as _, px, relative, size,
};
use gpui_component::{
    h_flex,
    plot::shape::{Arc, ArcData},
    v_flex,
};

use super::expr::{eval_number, format_value};
use super::spec::{ChartKind, ChartSeriesSpec, StateVal, UiTone};
use crate::theme::TypeScale as _;
use crate::theme::{
    BAR_CORNER, RADIUS_PILL, RushTheme, TYPE_EYEBROW, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY,
    floating_surface, line_height,
};

/// About how many steps a value axis has.
const AXIS_STEPS: f64 = 4.0;
/// Space between the plot and the labels of its axes.
const AXIS_GAP: Pixels = px(6.0);
/// The least room between two labels under the plot.
const LABEL_GAP: Pixels = px(10.0);
/// The part of its slot a group of bars takes, and the widest one bar gets.
const BAR_SHARE: f32 = 0.72;
const BAR_WIDEST: f32 = 28.0;
/// Space between two marks that touch.
const MARK_GAP: f32 = 2.0;
/// How far what the pointer is not on steps back.
const STEPPED_BACK: f32 = 0.35;
/// The radius of the dot that marks a line's value.
const DOT: f32 = 4.0;

/// The colour of a series: the bot's own choice, else its place in the order.
fn series_color(rush: &RushTheme, index: usize, tone: Option<UiTone>) -> Hsla {
    let marks = rush.marks();
    match tone {
        Some(UiTone::Accent) => rush.accent,
        Some(UiTone::Success) => marks.green,
        Some(UiTone::Attention) => marks.orange,
        Some(UiTone::Danger) => marks.red,
        Some(UiTone::Muted) => marks.gray,
        Some(UiTone::Neutral) | None => rush.series_mark(index),
    }
}

#[derive(Clone)]
struct ResolvedSeries {
    name: String,
    values: Vec<f64>,
    color: Hsla,
}

impl ResolvedSeries {
    fn at(&self, index: usize) -> f64 {
        self.values.get(index).copied().unwrap_or(0.0)
    }
}

#[derive(IntoElement)]
pub struct NativeChart {
    id: SharedString,
    kind: ChartKind,
    title: Option<String>,
    labels: Vec<String>,
    series: Vec<ResolvedSeries>,
    prefix: Option<String>,
    unit: Option<String>,
    height: f32,
    rush: RushTheme,
}

impl NativeChart {
    #[allow(clippy::too_many_arguments)]
    pub fn from_spec(
        id: SharedString,
        kind: ChartKind,
        title: Option<String>,
        labels: &[String],
        raw_series: &[ChartSeriesSpec],
        prefix: Option<String>,
        unit: Option<String>,
        height: Option<f32>,
        state: &BTreeMap<String, StateVal>,
        rush: RushTheme,
    ) -> Self {
        let resolved = raw_series
            .iter()
            .enumerate()
            .map(|(s_idx, s)| {
                let mut values = Vec::with_capacity(labels.len());
                for i in 0..labels.len() {
                    let val = if let Some(expr) = s.exprs.get(i) {
                        eval_number(expr, state).unwrap_or(0.0)
                    } else {
                        s.values.get(i).copied().unwrap_or(0.0)
                    };
                    values.push(if val.is_finite() { val } else { 0.0 });
                }
                ResolvedSeries {
                    name: if s.name.trim().is_empty() {
                        format!("Series {}", s_idx + 1)
                    } else {
                        s.name.clone()
                    },
                    values,
                    color: series_color(&rush, s_idx, s.tone),
                }
            })
            .collect();
        Self {
            id,
            kind,
            title,
            labels: labels.to_vec(),
            series: resolved,
            prefix,
            unit,
            height: height.unwrap_or(196.0).clamp(130.0, 340.0),
            rush,
        }
    }

    /// A value in full, for the reader.
    fn value(&self, value: f64) -> String {
        format_value(value, None, self.prefix.as_deref(), self.unit.as_deref())
    }

    /// A value in short, for an axis or the end of a bar.
    fn short_value(&self, value: f64) -> String {
        format_value(
            value,
            Some("compact"),
            self.prefix.as_deref(),
            self.unit.as_deref(),
        )
    }

    /// What assistive technology reads in place of the drawing: what it shows, then every value.
    fn spoken(&self) -> String {
        let kind = match self.kind {
            ChartKind::Bar | ChartKind::Hbar => "Bar chart",
            ChartKind::Line => "Line chart",
            ChartKind::Area => "Area chart",
            ChartKind::Donut => "Donut chart",
        };
        let title = self.title.as_deref().unwrap_or_default().trim();
        let mut spoken = if title.is_empty() {
            kind.to_owned()
        } else {
            format!("{title}, {kind}")
        };
        // Only the plots with an axis draw more than their first series.
        let drawn = match self.kind {
            ChartKind::Hbar | ChartKind::Donut => 1,
            _ => self.series.len(),
        };
        for series in self.series.iter().take(drawn) {
            let values = self
                .labels
                .iter()
                .enumerate()
                .map(|(ix, label)| format!("{label} {}", self.value(series.at(ix))))
                .collect::<Vec<_>>()
                .join(", ");
            spoken.push_str(&format!(". {}: {values}", series.name));
        }
        spoken
    }

    fn body(&self, window: &mut Window, cx: &mut App) -> AnyElement {
        if self.labels.is_empty() || self.series.is_empty() {
            return div()
                .type_size(TYPE_MICRO)
                .text_color(self.rush.text_muted)
                .child("No chart data.")
                .into_any_element();
        }
        match self.kind {
            ChartKind::Hbar => self.rows().into_any_element(),
            ChartKind::Donut => self.donut().into_any_element(),
            ChartKind::Line | ChartKind::Area | ChartKind::Bar => {
                self.plot(window, cx).into_any_element()
            }
        }
    }

    /// Bars that lie down: each name, its bar, and its value at the bar's end.
    fn rows(&self) -> Div {
        let rush = self.rush;
        let series = &self.series[0];
        let most = series.values.iter().copied().fold(0.0_f64, f64::max);
        let longest = self
            .labels
            .iter()
            .map(|label| label.chars().count())
            .max()
            .unwrap_or(0);
        // The names take what the longest needs, up to a point, then wrap.
        let names = px((longest as f32 * 6.6).clamp(28.0, 150.0));
        // The longest bar leaves room for the value at its end.
        let values = px((0..self.labels.len())
            .map(|ix| self.short_value(series.at(ix)).chars().count())
            .max()
            .unwrap_or(0) as f32
            * 7.4
            + 8.0);
        v_flex()
            .w_full()
            .gap_2()
            .children(self.labels.iter().enumerate().map(|(index, label)| {
                // No bar goes below nothing, but the number at its end stays true.
                let read = series.at(index);
                let value = read.max(0.0);
                let share = if most > 0.0 {
                    (value / most) as f32
                } else {
                    0.0
                };
                h_flex()
                    .w_full()
                    .items_center()
                    .gap_3()
                    .type_size(TYPE_MICRO)
                    .child(
                        div()
                            .w(names)
                            .flex_shrink_0()
                            .text_color(rush.text)
                            .child(label.clone()),
                    )
                    .child(
                        div().flex_1().min_w_0().pr(values).child(
                            div()
                                .relative()
                                .w_full()
                                .h(line_height(TYPE_MICRO))
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top(px(1.0))
                                        .bottom(px(1.0))
                                        .w(relative(share))
                                        .when(value > 0.0, |bar| bar.min_w(px(MARK_GAP)))
                                        .rounded_r(BAR_CORNER)
                                        .bg(series.color),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left(relative(share))
                                        .pl(px(if value > 0.0 { 8.0 } else { 0.0 }))
                                        .whitespace_nowrap()
                                        .tabular_nums()
                                        .text_color(rush.text_muted)
                                        .child(self.short_value(read)),
                                ),
                        ),
                    )
            }))
    }

    /// Shares of a whole: the ring with the sum in it, and its parts by name beside it.
    fn donut(&self) -> Div {
        let rush = self.rush;
        let values: Vec<f64> = self.series[0].values.iter().map(|v| v.max(0.0)).collect();
        let total = values.iter().sum::<f64>();
        let colors: Vec<Hsla> = (0..values.len()).map(|ix| rush.series_mark(ix)).collect();
        let part = |value: f64| {
            if total > 0.0 { value / total } else { 0.0 }
        };
        let shares: Vec<f32> = values.iter().map(|v| part(*v) as f32).collect();
        let (ring, empty) = (colors.clone(), rush.tonal);
        let drawing = canvas(
            |bounds, _, _| bounds,
            move |_, bounds: Bounds<Pixels>, window, _| {
                let outer = f32::from(bounds.size.width.min(bounds.size.height)) / 2.0;
                let arc = Arc::new().inner_radius(outer * 0.64).outer_radius(outer);
                let mut sector = |start: f32, end: f32, pad: f32, color: Hsla| {
                    let mut data = ArcData::new(&(), 0, 0.0, start, end);
                    data.pad_angle = pad;
                    arc.paint(&data, color, &bounds, window);
                };
                let turn = std::f32::consts::TAU;
                let parts = shares.iter().filter(|share| **share > 0.0).count();
                if parts == 0 {
                    sector(0.0, turn - 0.001, 0.0, empty);
                    return;
                }
                // Neighbours stand a little apart, so they part without their colours too.
                let pad = if parts > 1 { MARK_GAP / outer } else { 0.0 };
                let mut start = 0.0_f32;
                for (share, color) in shares.iter().zip(&ring) {
                    let end = start + share * turn;
                    // A share too small for its gap keeps a sliver of its own.
                    let pad = pad.min((end - start) * 0.5);
                    if *share > 0.0 {
                        sector(start, end.min(start + turn - 0.001), pad, *color);
                    }
                    start = end;
                }
            },
        );
        h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap_x_6()
            .gap_y_3()
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .size(px(148.0))
                    .child(drawing.absolute().size_full())
                    .child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .type_size(TYPE_HEADLINE)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rush.text)
                            .child(self.short_value(total)),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(160.0))
                    .max_w(px(280.0))
                    .gap_1p5()
                    .type_size(TYPE_MICRO)
                    .children(self.labels.iter().enumerate().map(|(ix, label)| {
                        let value = values.get(ix).copied().unwrap_or(0.0);
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_2()
                            .child(key_dot(colors.get(ix).copied().unwrap_or(rush.icon)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(rush.text)
                                    .child(label.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .tabular_nums()
                                    .text_color(rush.text)
                                    .child(self.short_value(self.series[0].at(ix))),
                            )
                            .child(
                                div()
                                    .w(px(34.0))
                                    .flex_shrink_0()
                                    .text_right()
                                    .tabular_nums()
                                    .text_color(rush.text_muted)
                                    .child(format!("{:.0}%", part(value) * 100.0)),
                            )
                    })),
            )
    }

    /// A plot with both axes: lines, areas or standing bars.
    fn plot(&self, window: &mut Window, cx: &mut App) -> Div {
        let rush = self.rush;
        let pointed = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "chart-pointed"),
            cx,
            |_, _| None::<usize>,
        );
        let at = pointed.read(cx).filter(|ix| *ix < self.labels.len());
        // Where the points stood when the plot was last drawn, for the pointer to find them.
        let placed = window
            .use_keyed_state(
                (ElementId::from(self.id.clone()), "chart-placed"),
                cx,
                |_, _| Rc::new(RefCell::new(Placed::default())),
            )
            .read(cx)
            .clone();

        let axis = value_axis(self.series.iter().flat_map(|s| s.values.iter().copied()));
        let picture = Picture {
            kind: self.kind,
            ticks: axis
                .ticks()
                .into_iter()
                .map(|tick| (axis.place(tick), self.short_value(tick)))
                .collect(),
            axis,
            labels: self.labels.clone(),
            series: self.series.clone(),
            at,
            rush,
        };
        let height = px(self.height) + AXIS_GAP + line_height(TYPE_EYEBROW);
        let drawn = placed.clone();
        let drawing = canvas(
            |_, _, _| (),
            move |bounds, _, window, cx| {
                *drawn.borrow_mut() = picture.paint(bounds, window, cx);
            },
        );

        let readout = at.and_then(|ix| {
            let placed = placed.borrow();
            let x = *placed.points.get(ix)?;
            Some(self.readout(ix, x, &placed))
        });
        let leaving = pointed.clone();
        div().w_full().child(
            div()
                .id(SharedString::from(format!("{}-plot", self.id)))
                .debug_selector(|| "chart-plot".into())
                .relative()
                .w_full()
                .h(height)
                .on_mouse_move(move |event, _, cx| {
                    let next = placed.borrow().nearest(event.position);
                    point_at(&pointed, next, cx);
                })
                .on_hover(move |entered, _, cx| {
                    if !entered {
                        point_at(&leaving, None, cx);
                    }
                })
                .child(drawing.size_full())
                .children(readout),
        )
    }

    /// The values at one point: what it is, then every series there, value first.
    fn readout(&self, index: usize, x: Pixels, placed: &Placed) -> Div {
        let rush = self.rush;
        let left = x - placed.plot.left();
        let beside = px(12.0);
        let values = self.series.iter().map(|series| {
            h_flex()
                .items_center()
                .gap_1p5()
                .when(self.series.len() > 1, |row| {
                    row.child(key_dot(series.color))
                })
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(rush.text)
                        .child(self.value(series.at(index))),
                )
                .when(self.series.len() > 1, |row| {
                    row.child(
                        div()
                            .type_size(TYPE_EYEBROW)
                            .text_color(rush.text_muted)
                            .child(series.name.clone()),
                    )
                })
        });
        floating_surface(v_flex(), &rush)
            .debug_selector(|| "chart-readout".into())
            .absolute()
            .top_0()
            // On the side of the point that has the room.
            .map(|card| {
                if left < placed.plot.size.width / 2.0 {
                    card.left(left + beside)
                } else {
                    card.right(placed.whole.right() - x + beside)
                }
            })
            .px(px(10.0))
            .py(px(7.0))
            .gap_0p5()
            .whitespace_nowrap()
            .child(
                div()
                    .type_size(TYPE_EYEBROW)
                    .text_color(rush.text_muted)
                    .child(self.labels.get(index).cloned().unwrap_or_default()),
            )
            .children(values)
    }
}

/// Moves the reading to `next`, and draws again only when that changes it.
fn point_at(pointed: &gpui::Entity<Option<usize>>, next: Option<usize>, cx: &mut App) {
    pointed.update(cx, |at, cx| {
        if *at != next {
            *at = next;
            cx.notify();
        }
    });
}

/// The dot that says which mark a name belongs to.
fn key_dot(color: Hsla) -> Div {
    div()
        .size(px(8.0))
        .flex_shrink_0()
        .rounded(RADIUS_PILL)
        .bg(color)
}

impl RenderOnce for NativeChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = self.rush;
        let body = self.body(window, cx);
        let spoken = self.spoken();
        // A donut names its parts beside it, and rows are of one series.
        let legend =
            self.series.len() > 1 && !matches!(self.kind, ChartKind::Donut | ChartKind::Hbar);

        // Open on the page like a table: the plot's own gridlines are its frame.
        v_flex()
            .id(self.id.clone())
            .role(Role::Image)
            .aria_label(spoken)
            .w_full()
            .gap_2p5()
            .when_some(
                self.title.filter(|title| !title.trim().is_empty()),
                |chart, title| {
                    chart.child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rush.text)
                            .child(title),
                    )
                },
            )
            .child(body)
            .when(legend, |chart| {
                chart.child(h_flex().flex_wrap().gap_x_4().gap_y_1().children(
                    self.series.iter().map(|series| {
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(key_dot(series.color))
                            .child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child(series.name.clone()),
                            )
                    }),
                ))
            })
    }
}

/// Where a plot last drew its points.
#[derive(Clone, Default)]
struct Placed {
    whole: Bounds<Pixels>,
    plot: Bounds<Pixels>,
    points: Vec<Pixels>,
}

impl Placed {
    /// The point closest to `pointer`, anywhere over the plot or the names under it.
    fn nearest(&self, pointer: gpui::Point<Pixels>) -> Option<usize> {
        let over = pointer.x >= self.plot.left()
            && pointer.x <= self.plot.right()
            && pointer.y >= self.whole.top()
            && pointer.y <= self.whole.bottom();
        if !over {
            return None;
        }
        let away = |x: &Pixels| f32::from(*x - pointer.x).abs();
        (0..self.points.len())
            .min_by(|a, b| away(&self.points[*a]).total_cmp(&away(&self.points[*b])))
    }
}

/// All a plot with axes draws.
struct Picture {
    kind: ChartKind,
    axis: ValueAxis,
    /// Each step of the value axis: how far up it stands, in shares, and its label.
    ticks: Vec<(f32, String)>,
    labels: Vec<String>,
    series: Vec<ResolvedSeries>,
    /// The point the pointer reads.
    at: Option<usize>,
    rush: RushTheme,
}

/// Shapes a label of an axis.
fn axis_text(text: &str, color: Hsla, window: &Window) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: gpui::Font {
            features: crate::fonts::ui_tabular_features(),
            ..window.text_style().font()
        },
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        TYPE_EYEBROW,
        &[run],
        None,
    )
}

/// `text` cut to `room` with an ellipsis, or whole when it fits.
fn axis_text_within(text: &str, room: Pixels, color: Hsla, window: &Window) -> ShapedLine {
    let whole = axis_text(text, color, window);
    if whole.width() <= room {
        return whole;
    }
    let letters: Vec<char> = text.chars().collect();
    (1..letters.len())
        .rev()
        .map(|count| {
            let cut: String = letters[..count].iter().collect();
            axis_text(&format!("{}…", cut.trim_end()), color, window)
        })
        .find(|line| line.width() <= room)
        .unwrap_or(whole)
}

/// How many points apart the labels under a plot stand, so that none runs into the next.
fn label_stride(widest: Pixels, apart: Pixels, count: usize) -> usize {
    if count < 2 || apart <= px(0.0) {
        return 1;
    }
    let stride = (f32::from(widest + LABEL_GAP) / f32::from(apart)).ceil();
    (stride as usize).clamp(1, count)
}

impl Picture {
    fn paint(&self, whole: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Placed {
        let rush = self.rush;
        let label_line = line_height(TYPE_EYEBROW);
        let ticks: Vec<(f32, ShapedLine)> = self
            .ticks
            .iter()
            .map(|(up, text)| (*up, axis_text(text, rush.text_subtle, window)))
            .collect();
        let widest = |lines: &mut dyn Iterator<Item = Pixels>| {
            lines.fold(px(0.0), |widest, width| widest.max(width))
        };
        let axis_room = widest(&mut ticks.iter().map(|(_, line)| line.width())) + AXIS_GAP;
        // The top step's label stands half above the plot.
        let plot = Bounds::from_corners(
            whole.origin + point(px(0.0), label_line / 2.0),
            point(
                whole.right() - axis_room,
                whole.bottom() - AXIS_GAP - label_line,
            ),
        );
        let up = |share: f32| plot.bottom() - plot.size.height * share;

        for (share, line) in &ticks {
            let y = up(*share);
            let zero = (share - self.axis.place(0.0)).abs() < 1e-4;
            window.paint_quad(fill(
                Bounds::new(
                    point(plot.left(), y - px(0.5)),
                    size(plot.size.width, px(1.0)),
                ),
                if zero { rush.hair2 } else { rush.hair },
            ));
            let _ = line.paint(
                point(plot.right() + AXIS_GAP, y - label_line / 2.0),
                label_line,
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }

        let count = self.labels.len();
        let slot = plot.size.width / count.max(1) as f32;
        let bars = self.kind == ChartKind::Bar;
        let muted = rush.text_muted;
        let names: Vec<ShapedLine> = self
            .labels
            .iter()
            .map(|label| {
                // Bars are often named, and a name cut short still says which it is.
                if bars && slot > px(40.0) {
                    axis_text_within(label, slot - px(4.0), muted, window)
                } else {
                    axis_text(label, muted, window)
                }
            })
            .collect();
        // Bars stand in the middle of their slots; a line runs from edge to edge, but for half
        // of the names at its ends.
        let points: Vec<Pixels> = if bars || count < 2 {
            (0..count)
                .map(|ix| plot.left() + slot * (ix as f32 + 0.5))
                .collect()
        } else {
            let end = |line: Option<&ShapedLine>| {
                line.map_or(px(0.0), |line| line.width() / 2.0)
                    .max(px(DOT + 2.0))
            };
            let (first, last) = (end(names.first()), end(names.last()));
            let run = plot.size.width - first - last;
            (0..count)
                .map(|ix| plot.left() + first + run * (ix as f32 / (count - 1) as f32))
                .collect()
        };
        let apart = match points.as_slice() {
            [a, b, ..] => *b - *a,
            _ => slot,
        };
        let stride = label_stride(
            widest(&mut names.iter().map(|line| line.width())),
            apart,
            count,
        );
        // With every name shown, or cut to its slot, they stand closer than the gap asks for.
        let stride = if bars && slot > px(40.0) { 1 } else { stride };
        for (ix, (line, x)) in names.iter().zip(&points).enumerate() {
            if ix % stride == 0 {
                let _ = line.paint(
                    point(*x - line.width() / 2.0, plot.bottom() + AXIS_GAP),
                    label_line,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        }

        if bars {
            self.paint_bars(plot, slot, &points, window);
        } else {
            self.paint_lines(plot, &points, window);
        }
        Placed {
            whole,
            plot,
            points,
        }
    }

    fn paint_bars(
        &self,
        plot: Bounds<Pixels>,
        slot: Pixels,
        points: &[Pixels],
        window: &mut Window,
    ) {
        let many = self.series.len().max(1) as f32;
        let gaps = MARK_GAP * (many - 1.0);
        let wide = ((f32::from(slot) * BAR_SHARE - gaps) / many).clamp(1.0, BAR_WIDEST);
        let group = wide * many + gaps;
        let y = |value: f64| plot.bottom() - plot.size.height * self.axis.place(value);
        for (index, center) in points.iter().enumerate() {
            let back = self.at.is_some_and(|at| at != index);
            for (order, series) in self.series.iter().enumerate() {
                let value = series.at(index);
                if value == 0.0 {
                    continue;
                }
                let left = *center + px((wide + MARK_GAP) * order as f32 - group / 2.0);
                let (top, bottom) = (y(value.max(0.0)), y(value.min(0.0)));
                // The end away from the axis is round, the one on it square.
                let round = BAR_CORNER.min(px(wide / 2.0)).min(bottom - top);
                let corners = if value > 0.0 {
                    Corners {
                        top_left: round,
                        top_right: round,
                        ..Default::default()
                    }
                } else {
                    Corners {
                        bottom_left: round,
                        bottom_right: round,
                        ..Default::default()
                    }
                };
                let color = if back {
                    series.color.opacity(STEPPED_BACK)
                } else {
                    series.color
                };
                window.paint_quad(
                    fill(
                        Bounds::new(
                            point(left, top),
                            size(px(wide), (bottom - top).max(px(1.0))),
                        ),
                        color,
                    )
                    .corner_radii(corners),
                );
            }
        }
    }

    fn paint_lines(&self, plot: Bounds<Pixels>, points: &[Pixels], window: &mut Window) {
        let rush = self.rush;
        let y = |value: f64| plot.bottom() - plot.size.height * self.axis.place(value);
        let zero = y(0.0);
        let run = |series: &ResolvedSeries| -> Vec<gpui::Point<Pixels>> {
            points
                .iter()
                .enumerate()
                .map(|(ix, x)| point(*x, y(series.at(ix))))
                .collect()
        };
        if self.kind == ChartKind::Area {
            // Areas that lie over each other stay light enough to see through.
            let strength = if self.series.len() > 1 { 0.16 } else { 0.30 };
            for series in &self.series {
                let line = run(series);
                let (Some(first), Some(last)) = (line.first(), line.last()) else {
                    continue;
                };
                let mut area = PathBuilder::fill();
                area.move_to(point(first.x, zero));
                line.iter().for_each(|at| area.line_to(*at));
                area.line_to(point(last.x, zero));
                area.close();
                if let Ok(area) = area.build() {
                    window.paint_path(area, crate::theme::under_line(series.color, strength));
                }
            }
        }
        if let Some(x) = self.at.and_then(|at| points.get(at)) {
            window.paint_quad(fill(
                Bounds::new(
                    point(*x - px(0.5), plot.top()),
                    size(px(1.0), plot.size.height),
                ),
                rush.border_strong,
            ));
        }
        // The first series is what the chart is about, so it lies on top.
        for series in self.series.iter().rev() {
            let line = run(series);
            if let [only] = line.as_slice() {
                dot(*only, series.color, rush.canvas, window);
                continue;
            }
            let mut path = PathBuilder::stroke(px(2.0));
            if let gpui::PathStyle::Stroke(stroke) = &mut path.style {
                stroke.line_join = gpui::LineJoin::Round;
                stroke.line_cap = gpui::LineCap::Round;
            }
            for (ix, at) in line.iter().enumerate() {
                if ix == 0 {
                    path.move_to(*at);
                } else {
                    path.line_to(*at);
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, series.color);
            }
        }
        if let Some(at) = self.at {
            // The message under the pointer is tinted, and so is the ring around a dot.
            let page = rush.canvas.blend(rush.message_hover());
            for series in self.series.iter().rev() {
                if let Some(place) = run(series).get(at) {
                    dot(*place, series.color, page, window);
                }
            }
        }
    }
}

/// A value on a line: a dot, parted from the line by a ring of the page.
fn dot(at: gpui::Point<Pixels>, color: Hsla, page: Hsla, window: &mut Window) {
    for (radius, color) in [(DOT + 2.0, page), (DOT, color)] {
        let corner = point(at.x - px(radius), at.y - px(radius));
        window.paint_quad(
            fill(
                Bounds::new(corner, size(px(radius * 2.0), px(radius * 2.0))),
                color,
            )
            .corner_radii(px(radius)),
        );
    }
}

/// The value axis of a plot: round steps that hold 0 and every value.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ValueAxis {
    low: f64,
    high: f64,
    step: f64,
}

impl ValueAxis {
    /// How far up the plot a value stands, 0 at its foot and 1 at its top.
    fn place(&self, value: f64) -> f32 {
        ((value - self.low) / (self.high - self.low)) as f32
    }

    fn ticks(&self) -> Vec<f64> {
        let count = ((self.high - self.low) / self.step).round() as usize;
        (0..=count)
            .map(|ix| self.low + self.step * ix as f64)
            // A step off 0 by rounding would read "-0".
            .map(|tick| {
                if tick.abs() < self.step * 1e-6 {
                    0.0
                } else {
                    tick
                }
            })
            .collect()
    }
}

/// The axis for `values`: about four steps, each a round number, from 0 (or a round number under
/// the lowest value below it) to a round number at or above the highest.
fn value_axis(values: impl Iterator<Item = f64>) -> ValueAxis {
    let (low, high) = values
        .filter(|value| value.is_finite())
        .fold((0.0_f64, 0.0_f64), |(low, high), value| {
            (low.min(value), high.max(value))
        });
    let span = high - low;
    if span <= 0.0 {
        return ValueAxis {
            low: 0.0,
            high: 1.0,
            step: 1.0,
        };
    }
    let rough = span / AXIS_STEPS;
    let magnitude = 10_f64.powf(rough.log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .map(|round| round * magnitude)
        .find(|step| *step >= rough * (1.0 - 1e-9))
        .unwrap_or(10.0 * magnitude);
    let steps = |value: f64| (value / step - 1e-9).ceil().max(0.0) * step;
    ValueAxis {
        low: -steps(-low),
        high: steps(high),
        step,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure cases: the axis steps by odd numbers (1,624 and 812 halfway), leaves a value above
    // its top, spends half its height on nothing, or breaks on zero and negative data.
    #[test]
    fn a_value_axis_steps_in_round_numbers_around_every_value() {
        for (values, low, high, step) in [
            (vec![1450.0], 0.0, 1500.0, 500.0),
            (vec![950.0, 12.0], 0.0, 1000.0, 250.0),
            (vec![42.0], 0.0, 60.0, 20.0),
            (vec![25.0], 0.0, 30.0, 10.0),
            (vec![1000.0], 0.0, 1000.0, 250.0),
            (vec![0.31], 0.0, 0.4, 0.1),
            (vec![0.0], 0.0, 1.0, 1.0),
            (vec![-3.0, 5.0], -4.0, 6.0, 2.0),
            (vec![-30.0], -30.0, 0.0, 10.0),
        ] {
            let axis = value_axis(values.iter().copied());
            for (got, want) in [(axis.low, low), (axis.high, high), (axis.step, step)] {
                assert!((got - want).abs() < 1e-9, "{values:?}: {axis:?}");
            }
            for value in &values {
                assert!((0.0..=1.0).contains(&axis.place(*value)), "{values:?}");
            }
            assert!(
                axis.ticks().contains(&0.0),
                "{values:?}: {:?}",
                axis.ticks()
            );
        }
    }

    // Failure cases: names under a plot run into each other, or all but the first go missing.
    #[test]
    fn names_under_a_plot_stand_apart() {
        assert_eq!(label_stride(px(20.0), px(60.0), 12), 1);
        assert_eq!(label_stride(px(40.0), px(20.0), 30), 3);
        assert_eq!(label_stride(px(40.0), px(20.0), 1), 1);
        assert_eq!(label_stride(px(400.0), px(10.0), 5), 5);
    }

    // Failure cases: the pointer reads nothing between two points, or goes on reading over the
    // axis or off the plot.
    #[test]
    fn the_pointer_reads_the_nearest_point_anywhere_over_the_plot() {
        let placed = Placed {
            whole: Bounds::new(point(px(100.0), px(50.0)), size(px(240.0), px(120.0))),
            plot: Bounds::new(point(px(100.0), px(57.0)), size(px(200.0), px(93.0))),
            points: vec![px(110.0), px(200.0), px(290.0)],
        };
        let at = |x: f32, y: f32| placed.nearest(point(px(x), px(y)));
        assert_eq!(at(101.0, 60.0), Some(0));
        assert_eq!(at(150.0, 140.0), Some(0));
        assert_eq!(at(160.0, 140.0), Some(1));
        assert_eq!(at(299.0, 165.0), Some(2), "the names under the plot count");
        assert_eq!(at(320.0, 100.0), None, "the value axis does not");
        assert_eq!(at(200.0, 20.0), None);
    }

    /// The kind of a chart and the values each of its two series has.
    struct Shown(ChartKind, Vec<f64>);

    #[cfg(feature = "visual-snapshot")]
    struct Probe(Shown);

    fn chart(Shown(kind, values): &Shown) -> NativeChart {
        let labels = ["Mon", "Tue", "Wed"].map(String::from);
        let series = ["This week", "Last week"].map(|name| ChartSeriesSpec {
            name: name.into(),
            values: values.clone(),
            exprs: Vec::new(),
            column: None,
            tone: None,
        });
        NativeChart::from_spec(
            "probe".into(),
            *kind,
            Some("Visits".into()),
            &labels,
            &series,
            None,
            None,
            None,
            &BTreeMap::new(),
            RushTheme::light(),
        )
    }

    #[cfg(feature = "visual-snapshot")]
    impl gpui::Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().w(px(400.0)).child(chart(&self.0))
        }
    }

    // Failure cases: only a small dot or a label answers the pointer, the values stay after it
    // has left, or they open outside the chart.
    #[cfg(feature = "visual-snapshot")]
    #[gpui::test]
    fn the_whole_plot_reads_its_values_under_the_pointer(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
        });
        for kind in [ChartKind::Line, ChartKind::Area, ChartKind::Bar] {
            let spec = Shown(kind, vec![3.0, 8.0, 5.0]);
            let (_, cx) = cx.add_window_view(|_, _| Probe(spec));
            let mut readout = |x: f32, y: f32| {
                cx.simulate_mouse_move(point(px(x), px(y)), None, Default::default());
                for _ in 0..2 {
                    cx.run_until_parked();
                    cx.update(|window, _| window.refresh());
                }
                cx.run_until_parked();
                cx.debug_bounds("chart-readout")
            };
            assert!(readout(390.0, 390.0).is_none(), "{kind:?}");
            let left = readout(30.0, 60.0).expect("empty air above a point reads it");
            assert!(left.right() < px(200.0), "{kind:?}: beside the point");
            let right = readout(350.0, 150.0).expect("and so does the far side");
            assert!(
                right.left() > px(200.0) && right.right() < px(375.0),
                "{kind:?}: on the side with room"
            );
            assert!(readout(390.0, 390.0).is_none(), "{kind:?}: it left");
        }
    }

    // Failure cases: a screen reader meets a picture it cannot name, or hears of a series that
    // is not drawn.
    #[test]
    fn a_chart_says_what_it_shows() {
        let spoken = |kind| chart(&Shown(kind, vec![3.0, 8.0, 5.0])).spoken();
        assert_eq!(
            spoken(ChartKind::Line),
            "Visits, Line chart. This week: Mon 3, Tue 8, Wed 5. Last week: Mon 3, Tue 8, Wed 5"
        );
        assert_eq!(
            spoken(ChartKind::Hbar),
            "Visits, Bar chart. This week: Mon 3, Tue 8, Wed 5"
        );
    }
}
