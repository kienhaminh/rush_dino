use std::collections::BTreeMap;

use gpui::{
    AnyElement, App, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    PathBuilder, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    canvas, div, point, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    h_flex,
    plot::shape::{Arc, ArcData},
    v_flex,
};

use super::expr::{eval_number, format_value};
use super::spec::{ChartKind, ChartSeriesSpec, StateVal, UiTone};
use crate::theme::TypeScale as _;
use crate::theme::{RADIUS_MARK, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY};

fn chart_palette(rush: RushTheme, idx: usize, explicit: Option<UiTone>) -> Hsla {
    if let Some(tone) = explicit {
        return match tone {
            UiTone::Accent => rush.accent,
            UiTone::Success => rush.success_fill,
            UiTone::Attention => rush.attention_fill,
            UiTone::Danger => rush.danger,
            UiTone::Muted => rush.text_muted,
            UiTone::Neutral => rush.accent,
        };
    }
    let colors = [
        rush.accent,
        rush.success_fill,
        rush.attention_fill,
        rush.danger,
        rush.accent_text,
        rush.text_muted,
    ];
    colors[idx % colors.len()]
}

#[derive(Clone)]
struct ResolvedSeries {
    name: String,
    values: Vec<f64>,
    color: Hsla,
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
                    color: chart_palette(rush, s_idx, s.tone),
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
}

impl RenderOnce for NativeChart {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hover_state = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "chart-hover"),
            cx,
            |_, _| None::<(usize, usize)>,
        );
        let hovered = *hover_state.read(cx);
        let rush = self.rush;

        let hover_summary = hovered.and_then(|(s_idx, p_idx)| {
            let label = self.labels.get(p_idx)?;
            let series = self.series.get(s_idx)?;
            let val = series.values.get(p_idx).copied().unwrap_or(0.0);
            let formatted = format_value(
                val,
                Some("compact"),
                self.prefix.as_deref(),
                self.unit.as_deref(),
            );
            Some(if self.series.len() > 1 {
                format!("{label} — {}: {formatted}", series.name)
            } else {
                format!("{label}: {formatted}")
            })
        });

        let show_legend = self.series.len() > 1 || self.kind == ChartKind::Donut;

        let body: AnyElement = if self.labels.is_empty() || self.series.is_empty() {
            div()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child("No chart data.")
                .into_any_element()
        } else {
            match self.kind {
                ChartKind::Hbar => {
                    let s0 = &self.series[0];
                    let max_val = s0.values.iter().copied().fold(0.0_f64, f64::max).max(1.0);
                    v_flex()
                        .w_full()
                        .gap_1p5()
                        .children(self.labels.iter().enumerate().map(|(idx, lbl)| {
                            let v = s0.values.get(idx).copied().unwrap_or(0.0).max(0.0);
                            let share = (v / max_val).clamp(0.0, 1.0) as f32;
                            let color = chart_palette(rush, idx, None);
                            let formatted = format_value(
                                v,
                                Some("compact"),
                                self.prefix.as_deref(),
                                self.unit.as_deref(),
                            );
                            let hs = hover_state.clone();
                            let active = hovered == Some((0, idx));
                            h_flex()
                                .id(SharedString::from(format!("{}-hbar-{idx}", self.id)))
                                .w_full()
                                .items_center()
                                .gap_2()
                                .on_hover(move |entered, _, cx| {
                                    hs.update(cx, |cur, cx| {
                                        let next = if *entered { Some((0, idx)) } else { None };
                                        if *cur != next {
                                            *cur = next;
                                            cx.notify();
                                        }
                                    });
                                })
                                .child(
                                    div()
                                        .w(px(110.0))
                                        .truncate()
                                        .type_size(TYPE_MICRO)
                                        .text_color(if active {
                                            rush.text
                                        } else {
                                            rush.text_muted
                                        })
                                        .child(lbl.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(12.0))
                                        .rounded(RADIUS_MARK)
                                        .bg(rush.sunken)
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .h_full()
                                                .w(relative(share.max(0.02)))
                                                .rounded(RADIUS_MARK)
                                                .bg(color),
                                        ),
                                )
                                .child(
                                    div()
                                        .w(px(64.0))
                                        .text_right()
                                        .type_size(TYPE_MICRO)
                                        .font_weight(gpui::FontWeight::MEDIUM)
                                        .text_color(rush.text)
                                        .child(formatted),
                                )
                        }))
                        .into_any_element()
                }
                ChartKind::Donut => {
                    let s0 = &self.series[0];
                    let total = s0
                        .values
                        .iter()
                        .copied()
                        .map(|v| v.max(0.0))
                        .sum::<f64>()
                        .max(1e-9);
                    let size = 152.0_f32;
                    let vals = s0.values.clone();
                    let ring_colors: Vec<Hsla> = (0..self.labels.len())
                        .map(|idx| chart_palette(rush, idx, None))
                        .collect();
                    let total_label = format_value(
                        total,
                        Some("compact"),
                        self.prefix.as_deref(),
                        self.unit.as_deref(),
                    );
                    h_flex()
                        .w_full()
                        .flex_wrap()
                        .items_center()
                        .gap_4()
                        .child(
                            div()
                                .relative()
                                .size(px(size))
                                .items_center()
                                .justify_center()
                                .child(
                                    canvas(
                                        |bounds, _, _| bounds,
                                        move |_, bounds, window, _| {
                                            let outer = f32::from(
                                                bounds.size.width.min(bounds.size.height),
                                            ) / 2.0
                                                - 4.0;
                                            let inner = (outer * 0.56).max(8.0);
                                            let arc =
                                                Arc::new().inner_radius(inner).outer_radius(outer);
                                            let mut start = 0.0_f32;
                                            for (idx, val) in vals.iter().enumerate() {
                                                let share = ((*val).max(0.0) / total) as f32;
                                                let sweep =
                                                    (share * std::f32::consts::TAU).max(0.02);
                                                let end =
                                                    (start + sweep).min(std::f32::consts::TAU);
                                                arc.paint(
                                                    &ArcData::new(
                                                        &(),
                                                        idx,
                                                        *val as f32,
                                                        start,
                                                        end,
                                                    ),
                                                    ring_colors[idx],
                                                    &bounds,
                                                    window,
                                                );
                                                start += sweep;
                                            }
                                        },
                                    )
                                    .absolute()
                                    .size_full(),
                                )
                                .child(
                                    v_flex().size_full().items_center().justify_center().child(
                                        div()
                                            .type_size(TYPE_SECONDARY)
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(rush.text)
                                            .child(total_label),
                                    ),
                                ),
                        )
                        .child(v_flex().flex_1().min_w(px(140.0)).gap_1().children(
                            self.labels.iter().enumerate().map(|(idx, lbl)| {
                                let v = s0.values.get(idx).copied().unwrap_or(0.0).max(0.0);
                                let pct = (v / total) * 100.0;
                                let color = chart_palette(rush, idx, None);
                                let val_txt = format_value(
                                    v,
                                    Some("compact"),
                                    self.prefix.as_deref(),
                                    self.unit.as_deref(),
                                );
                                h_flex()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .gap_1p5()
                                            .min_w_0()
                                            .child(
                                                div().size(px(8.0)).rounded(RADIUS_PILL).bg(color),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .type_size(TYPE_MICRO)
                                                    .text_color(rush.text)
                                                    .child(lbl.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .type_size(TYPE_MICRO)
                                            .text_color(rush.text_muted)
                                            .child(format!("{val_txt} ({pct:.0}%)")),
                                    )
                            }),
                        ))
                        .into_any_element()
                }
                ChartKind::Line | ChartKind::Area => {
                    let is_area = self.kind == ChartKind::Area;
                    let max_val = axis_top(
                        self.series
                            .iter()
                            .flat_map(|s| s.values.iter().copied())
                            .fold(0.0_f64, f64::max),
                    );
                    let series_clone = self.series.clone();
                    let label_count = self.labels.len();
                    let border_col = rush.hair2;
                    let bg_col = rush.canvas;
                    let top_label = format_value(
                        max_val,
                        Some("compact"),
                        self.prefix.as_deref(),
                        self.unit.as_deref(),
                    );
                    let mid_label = format_value(
                        max_val * 0.5,
                        Some("compact"),
                        self.prefix.as_deref(),
                        self.unit.as_deref(),
                    );
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(
                            h_flex()
                                .w_full()
                                .h(px(self.height))
                                .gap_2()
                                .child(
                                    v_flex()
                                        .h_full()
                                        .justify_between()
                                        .items_end()
                                        .child(
                                            div()
                                                .type_size(TYPE_MICRO)
                                                .text_color(rush.text_muted)
                                                .child(top_label),
                                        )
                                        .child(
                                            div()
                                                .type_size(TYPE_MICRO)
                                                .text_color(rush.text_muted)
                                                .child(mid_label),
                                        )
                                        .child(
                                            div()
                                                .type_size(TYPE_MICRO)
                                                .text_color(rush.text_muted)
                                                .child("0"),
                                        ),
                                )
                                .child(
                                    div().flex_1().h_full().child(
                                        canvas(
                                            |bounds, _, _| bounds,
                                            move |_, bounds, window, _| {
                                                let pad_x = 10.0_f32;
                                                let pad_y = 8.0_f32;
                                                let w = (f32::from(bounds.size.width)
                                                    - pad_x * 2.0)
                                                    .max(20.0);
                                                let h = (f32::from(bounds.size.height)
                                                    - pad_y * 2.0)
                                                    .max(20.0);
                                                let ox = f32::from(bounds.origin.x) + pad_x;
                                                let oy = f32::from(bounds.origin.y) + pad_y;

                                                for step in 0..=2 {
                                                    let gy = oy + h * (step as f32 / 2.0);
                                                    let mut grid = PathBuilder::stroke(px(1.0));
                                                    grid.move_to(point(px(ox), px(gy)));
                                                    grid.line_to(point(px(ox + w), px(gy)));
                                                    if let Ok(built) = grid.build() {
                                                        window.paint_path(built, border_col);
                                                    }
                                                }

                                                let denom =
                                                    (label_count.saturating_sub(1)).max(1) as f32;
                                                for s in &series_clone {
                                                    let pts: Vec<(f32, f32)> = (0..label_count)
                                                        .map(|i| {
                                                            let x = if label_count == 1 {
                                                                ox + w / 2.0
                                                            } else {
                                                                ox + (i as f32 / denom) * w
                                                            };
                                                            let v = s
                                                                .values
                                                                .get(i)
                                                                .copied()
                                                                .unwrap_or(0.0)
                                                                .max(0.0);
                                                            let y =
                                                                oy + h - ((v / max_val) as f32 * h);
                                                            (x, y)
                                                        })
                                                        .collect();
                                                    if is_area && pts.len() >= 2 {
                                                        let mut area = PathBuilder::fill();
                                                        area.move_to(point(
                                                            px(pts[0].0),
                                                            px(oy + h),
                                                        ));
                                                        for (px_x, px_y) in &pts {
                                                            area.line_to(point(
                                                                px(*px_x),
                                                                px(*px_y),
                                                            ));
                                                        }
                                                        area.line_to(point(
                                                            px(pts[pts.len() - 1].0),
                                                            px(oy + h),
                                                        ));
                                                        area.close();
                                                        if let Ok(built) = area.build() {
                                                            window.paint_path(
                                                                built,
                                                                s.color.opacity(0.16),
                                                            );
                                                        }
                                                    }
                                                    if pts.len() >= 2 {
                                                        let mut line = PathBuilder::stroke(px(2.0));
                                                        line.move_to(point(
                                                            px(pts[0].0),
                                                            px(pts[0].1),
                                                        ));
                                                        for (px_x, px_y) in &pts[1..] {
                                                            line.line_to(point(
                                                                px(*px_x),
                                                                px(*px_y),
                                                            ));
                                                        }
                                                        if let Ok(built) = line.build() {
                                                            window.paint_path(built, s.color);
                                                        }
                                                    }
                                                    for (cx_p, cy_p) in pts {
                                                        let r = 3.5_f32;
                                                        let mut dot = PathBuilder::fill();
                                                        dot.move_to(point(px(cx_p - r), px(cy_p)));
                                                        dot.curve_to(
                                                            point(px(cx_p), px(cy_p - r)),
                                                            point(px(cx_p - r), px(cy_p - r)),
                                                        );
                                                        dot.curve_to(
                                                            point(px(cx_p + r), px(cy_p)),
                                                            point(px(cx_p + r), px(cy_p - r)),
                                                        );
                                                        dot.curve_to(
                                                            point(px(cx_p), px(cy_p + r)),
                                                            point(px(cx_p + r), px(cy_p + r)),
                                                        );
                                                        dot.curve_to(
                                                            point(px(cx_p - r), px(cy_p)),
                                                            point(px(cx_p - r), px(cy_p + r)),
                                                        );
                                                        dot.close();
                                                        if let Ok(built) = dot.build() {
                                                            window.paint_path(built, s.color);
                                                        }
                                                        let mut inner = PathBuilder::fill();
                                                        let ir = 1.5_f32;
                                                        inner.move_to(point(
                                                            px(cx_p - ir),
                                                            px(cy_p),
                                                        ));
                                                        inner.line_to(point(
                                                            px(cx_p),
                                                            px(cy_p - ir),
                                                        ));
                                                        inner.line_to(point(
                                                            px(cx_p + ir),
                                                            px(cy_p),
                                                        ));
                                                        inner.line_to(point(
                                                            px(cx_p),
                                                            px(cy_p + ir),
                                                        ));
                                                        inner.close();
                                                        if let Ok(built) = inner.build() {
                                                            window.paint_path(built, bg_col);
                                                        }
                                                    }
                                                }
                                            },
                                        )
                                        .size_full(),
                                    ),
                                ),
                        )
                        .child(h_flex().w_full().pl_8().justify_between().children(
                            self.labels.iter().enumerate().map(|(idx, lbl)| {
                                let hs = hover_state.clone();
                                div()
                                    .id(SharedString::from(format!("{}-xlbl-{idx}", self.id)))
                                    .truncate()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .on_hover(move |entered, _, cx| {
                                        hs.update(cx, |cur, cx| {
                                            let next = if *entered { Some((0, idx)) } else { None };
                                            if *cur != next {
                                                *cur = next;
                                                cx.notify();
                                            }
                                        });
                                    })
                                    .child(lbl.clone())
                            }),
                        ))
                        .into_any_element()
                }
                ChartKind::Bar => {
                    let max_val = (self
                        .series
                        .iter()
                        .flat_map(|s| s.values.iter().copied())
                        .fold(0.0_f64, f64::max)
                        * 1.1)
                        .max(1.0);
                    let bar_area_h = (self.height - 24.0).max(96.0);
                    h_flex()
                        .w_full()
                        .items_end()
                        .gap_2()
                        .children(self.labels.iter().enumerate().map(|(l_idx, lbl)| {
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap_1()
                                .child(
                                    h_flex()
                                        .w_full()
                                        .h(px(bar_area_h))
                                        .items_end()
                                        .justify_center()
                                        .gap_1()
                                        .border_b_1()
                                        .border_color(rush.hair2)
                                        .children(self.series.iter().enumerate().map(
                                            |(s_idx, s)| {
                                                let v = s
                                                    .values
                                                    .get(l_idx)
                                                    .copied()
                                                    .unwrap_or(0.0)
                                                    .max(0.0);
                                                let frac = (v / max_val).clamp(0.03, 1.0) as f32;
                                                let hs = hover_state.clone();
                                                let active = hovered == Some((s_idx, l_idx));
                                                let color = if active {
                                                    s.color.opacity(0.82)
                                                } else {
                                                    s.color
                                                };
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "{}-bar-{s_idx}-{l_idx}",
                                                        self.id
                                                    )))
                                                    .flex_1()
                                                    .max_w(px(34.0))
                                                    .h(relative(frac))
                                                    .rounded_t(RADIUS_MARK)
                                                    .bg(color)
                                                    .on_hover(move |entered, _, cx| {
                                                        hs.update(cx, |cur, cx| {
                                                            let next = if *entered {
                                                                Some((s_idx, l_idx))
                                                            } else {
                                                                None
                                                            };
                                                            if *cur != next {
                                                                *cur = next;
                                                                cx.notify();
                                                            }
                                                        });
                                                    })
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .truncate()
                                        .text_center()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_muted)
                                        .child(lbl.clone()),
                                )
                        }))
                        .into_any_element()
                }
            }
        };

        // Open on the page like a table: the plot's own gridlines are its frame.
        v_flex()
            .w_full()
            .gap_2()
            .when(self.title.is_some() || hover_summary.is_some(), |card| {
                card.child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(rush.text)
                                .child(self.title.unwrap_or_default()),
                        )
                        .when_some(hover_summary, |hdr, summary| {
                            hdr.child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(RADIUS_PILL)
                                    .bg(rush.sunken)
                                    .border_1()
                                    .border_color(rush.border)
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text)
                                    .child(summary),
                            )
                        }),
                )
            })
            .when(show_legend && self.kind != ChartKind::Donut, |card| {
                card.child(
                    h_flex()
                        .flex_wrap()
                        .gap_3()
                        .children(self.series.iter().map(|s| {
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(div().size(px(8.0)).rounded(RADIUS_PILL).bg(s.color))
                                .child(
                                    div()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_muted)
                                        .child(s.name.clone()),
                                )
                        })),
                )
            })
            .child(body)
    }
}

/// The top of a value axis: a round number a little above `max`, so the axis reads 0, half and
/// top in round steps (1,450 gets 2,000 with 1,000 halfway).
pub(crate) fn axis_top(max: f64) -> f64 {
    if !max.is_finite() || max <= 0.0 {
        return 1.0;
    }
    let target = max * 1.05;
    let magnitude = 10_f64.powf(target.log10().floor());
    [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0]
        .into_iter()
        .map(|step| step * magnitude)
        .find(|top| *top >= target)
        .unwrap_or(10.0 * magnitude)
}

#[cfg(test)]
mod tests {
    use super::axis_top;

    // Failure cases: the axis tops out at an odd number (1,624 and 812 halfway), sits on the
    // highest value with no room above it, or breaks on zero and negative data.
    #[test]
    fn a_value_axis_tops_out_at_a_round_number_above_the_highest_value() {
        for (max, top) in [
            (1450.0, 2000.0),
            (950.0, 1000.0),
            (1000.0, 2000.0),
            (42.0, 50.0),
            (7.5, 8.0),
            (0.31, 0.4),
            (0.0, 1.0),
            (-3.0, 1.0),
        ] {
            assert!(
                (axis_top(max) - top).abs() < 1e-9,
                "{max}: {}",
                axis_top(max)
            );
        }
    }
}
