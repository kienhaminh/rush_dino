//! Native GPUI chart rendering (`bar`, `hbar`, `line`, `area`, `donut`) using `RushTheme` tokens.

use gpui::{
    AnyElement, Bounds, FontWeight, Hsla, InteractiveElement as _, IntoElement as _,
    ParentElement as _, PathBuilder, Pixels, SharedString, Styled as _, canvas, div, fill, point,
    prelude::FluentBuilder as _, px, relative, size,
};
use gpui_component::{h_flex, v_flex};
use rushdino_jsx::{ChartKind, ChartSeries, UiTone};

use crate::theme::{
    BAR_CORNER, RADIUS_MARK, RushTheme, TYPE_MICRO, TYPE_SECONDARY, TypeScale as _, share_bar,
};

const CHART_HEIGHT: Pixels = px(160.0);
const PLOT_INSET: f32 = 12.0;

pub(super) struct ChartProps<'a> {
    pub kind: ChartKind,
    pub title: Option<&'a str>,
    pub labels: &'a [String],
    pub series: &'a [ChartSeries],
    pub prefix: Option<&'a str>,
    pub unit: Option<&'a str>,
}

pub(super) fn render_chart(
    element_id: SharedString,
    props: ChartProps<'_>,
    rush: &RushTheme,
) -> AnyElement {
    let ChartProps {
        kind,
        title,
        labels,
        series,
        prefix,
        unit,
    } = props;
    let prefix = prefix.unwrap_or_default();
    let unit = unit.unwrap_or_default();

    let body: AnyElement = match kind {
        ChartKind::Bar => render_vertical_bars(labels, series, prefix, unit, rush),
        ChartKind::Hbar => render_horizontal_bars(labels, series, prefix, unit, rush),
        ChartKind::Line | ChartKind::Area => {
            render_line_plot(labels, series, kind == ChartKind::Area, prefix, unit, rush)
        }
        ChartKind::Donut => render_donut(labels, series, prefix, unit, rush),
    };

    let legend = (series.len() > 1).then(|| render_legend(series, rush));

    v_flex()
        .id(element_id)
        .w_full()
        .min_w_0()
        .gap_2()
        .when_some(
            title.map(str::trim).filter(|t| !t.is_empty()),
            |col, text| {
                col.child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rush.text)
                        .child(text.to_owned()),
                )
            },
        )
        .when_some(legend, |col, row| col.child(row))
        .child(body)
        .into_any_element()
}

fn series_color(series: &ChartSeries, index: usize, rush: &RushTheme) -> Hsla {
    match series.tone {
        Some(UiTone::Accent) => rush.accent,
        Some(UiTone::Success) => rush.success,
        Some(UiTone::Attention) => rush.attention,
        Some(UiTone::Danger) => rush.danger,
        Some(UiTone::Muted) => rush.text_muted,
        _ => rush.series_mark(index),
    }
}

fn render_legend(series: &[ChartSeries], rush: &RushTheme) -> AnyElement {
    h_flex()
        .w_full()
        .flex_wrap()
        .gap_3()
        .children(series.iter().enumerate().map(|(ix, s)| {
            let color = series_color(s, ix, rush);
            let name = if s.name.trim().is_empty() {
                format!("Series {}", ix + 1)
            } else {
                s.name.clone()
            };
            h_flex()
                .items_center()
                .gap_1p5()
                .child(div().size_2().rounded(RADIUS_MARK).bg(color))
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(name),
                )
        }))
        .into_any_element()
}

fn format_datum(val: f64, prefix: &str, unit: &str) -> String {
    let num = if (val - val.round()).abs() < 1e-6 && val.abs() < 1e12 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    format!("{prefix}{num}{unit}")
}

fn render_vertical_bars(
    labels: &[String],
    series: &[ChartSeries],
    prefix: &str,
    unit: &str,
    rush: &RushTheme,
) -> AnyElement {
    let count = labels
        .len()
        .max(series.iter().map(|s| s.values.len()).max().unwrap_or(0));
    if count == 0 {
        return div().into_any_element();
    }
    let max_val = series
        .iter()
        .flat_map(|s| s.values.iter().copied())
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(0.0_f64, f64::max)
        .max(1e-6);

    h_flex()
        .w_full()
        .items_end()
        .gap_2()
        .children((0..count).map(|ix| {
            let label = labels.get(ix).cloned().unwrap_or_default();
            let top_val = series
                .first()
                .and_then(|s| s.values.get(ix).copied())
                .unwrap_or(0.0);
            let bars = h_flex()
                .w_full()
                .h(CHART_HEIGHT)
                .items_end()
                .justify_center()
                .gap_1()
                .children(series.iter().enumerate().map(|(s_ix, s)| {
                    let val = s.values.get(ix).copied().unwrap_or(0.0).max(0.0);
                    let share = (val / max_val).clamp(0.0, 1.0) as f32;
                    let color = series_color(s, s_ix, rush);
                    div()
                        .flex_1()
                        .max_w(px(36.0))
                        .h(relative(share.max(0.03)))
                        .rounded_t(BAR_CORNER)
                        .bg(color)
                }));
            v_flex()
                .flex_1()
                .min_w_0()
                .items_center()
                .gap_1()
                .when(series.len() == 1, |col| {
                    col.child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .truncate()
                            .child(format_datum(top_val, prefix, unit)),
                    )
                })
                .child(bars)
                .child(
                    div()
                        .max_w_full()
                        .truncate()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(label),
                )
        }))
        .into_any_element()
}

fn render_horizontal_bars(
    labels: &[String],
    series: &[ChartSeries],
    prefix: &str,
    unit: &str,
    rush: &RushTheme,
) -> AnyElement {
    let Some(first) = series.first() else {
        return div().into_any_element();
    };
    let count = labels.len().max(first.values.len());
    let max_val = first
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .fold(0.0_f64, f64::max)
        .max(1e-6);
    let color = series_color(first, 0, rush);

    v_flex()
        .w_full()
        .gap_2()
        .children((0..count).map(|ix| {
            let label = labels.get(ix).cloned().unwrap_or_default();
            let val = first.values.get(ix).copied().unwrap_or(0.0).max(0.0);
            let share = (val / max_val) as f32;
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(label),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child(format_datum(val, prefix, unit)),
                        ),
                )
                .child(share_bar(share, color, rush))
        }))
        .into_any_element()
}

fn render_line_plot(
    labels: &[String],
    series: &[ChartSeries],
    filled_area: bool,
    prefix: &str,
    unit: &str,
    rush: &RushTheme,
) -> AnyElement {
    let count = labels
        .len()
        .max(series.iter().map(|s| s.values.len()).max().unwrap_or(0));
    if count == 0 {
        return div().into_any_element();
    }

    let mut min_val = f64::INFINITY;
    let mut max_val = f64::NEG_INFINITY;
    for s in series {
        for &v in &s.values {
            if v.is_finite() {
                min_val = min_val.min(v);
                max_val = max_val.max(v);
            }
        }
    }
    if !min_val.is_finite() || !max_val.is_finite() {
        return div().into_any_element();
    }
    let low = min_val.min(0.0);
    let span = (max_val - low).max(1e-6);
    let plotted: Vec<(Vec<f64>, Hsla)> = series
        .iter()
        .enumerate()
        .map(|(ix, s)| (s.values.clone(), series_color(s, ix, rush)))
        .collect();
    let grid_color = rush.hair;

    let plot = canvas(
        move |_, _, _| (),
        move |bounds: Bounds<Pixels>, (), window, _| {
            let x0 = f32::from(bounds.origin.x) + PLOT_INSET;
            let y0 = f32::from(bounds.origin.y) + PLOT_INSET;
            let w = (f32::from(bounds.size.width) - PLOT_INSET * 2.0).max(1.0);
            let h = (f32::from(bounds.size.height) - PLOT_INSET * 2.0).max(1.0);

            // Subtle horizontal guide lines.
            for step in 0..=2 {
                let y = y0 + h * (step as f32 / 2.0);
                window.paint_quad(fill(
                    Bounds::new(point(px(x0), px(y)), size(px(w), px(1.0))),
                    grid_color,
                ));
            }

            for (vals, color) in &plotted {
                if vals.is_empty() {
                    continue;
                }
                let n = vals.len();
                let pts: Vec<gpui::Point<Pixels>> = vals
                    .iter()
                    .enumerate()
                    .map(|(i, &v)| {
                        let frac_x = if n <= 1 {
                            0.5
                        } else {
                            i as f32 / (n - 1) as f32
                        };
                        let frac_y = ((v - low) / span).clamp(0.0, 1.0) as f32;
                        point(px(x0 + frac_x * w), px(y0 + (1.0 - frac_y) * h))
                    })
                    .collect();

                if filled_area && pts.len() >= 2 {
                    let mut area = PathBuilder::fill();
                    area.move_to(point(pts[0].x, px(y0 + h)));
                    for &pt in &pts {
                        area.line_to(pt);
                    }
                    area.line_to(point(pts[pts.len() - 1].x, px(y0 + h)));
                    area.close();
                    if let Ok(path) = area.build() {
                        window.paint_path(path, color.opacity(0.16));
                    }
                }

                if pts.len() >= 2 {
                    let mut stroke = PathBuilder::stroke(px(2.0));
                    stroke.move_to(pts[0]);
                    for &pt in &pts[1..] {
                        stroke.line_to(pt);
                    }
                    if let Ok(path) = stroke.build() {
                        window.paint_path(path, *color);
                    }
                }

                for &pt in &pts {
                    let r = px(3.0);
                    window.paint_quad(
                        fill(
                            Bounds::new(point(pt.x - r, pt.y - r), size(r * 2.0, r * 2.0)),
                            *color,
                        )
                        .corner_radii(r),
                    );
                }
            }
        },
    )
    .w_full()
    .h(CHART_HEIGHT);

    let axis = h_flex()
        .w_full()
        .justify_between()
        .gap_2()
        .children(labels.iter().map(|label| {
            div()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .truncate()
                .child(label.clone())
        }));

    let range_row = h_flex()
        .w_full()
        .justify_between()
        .child(
            div()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child(format_datum(low, prefix, unit)),
        )
        .child(
            div()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child(format_datum(max_val, prefix, unit)),
        );

    v_flex()
        .w_full()
        .gap_1()
        .child(range_row)
        .child(plot)
        .when(!labels.is_empty(), |col| col.child(axis))
        .into_any_element()
}

fn render_donut(
    labels: &[String],
    series: &[ChartSeries],
    prefix: &str,
    unit: &str,
    rush: &RushTheme,
) -> AnyElement {
    let Some(first) = series.first() else {
        return div().into_any_element();
    };
    let total: f64 = first
        .values
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .sum();
    if total <= 0.0 {
        return div().into_any_element();
    }

    // Proportional segmented bar + per-slice breakdown (crisp at all DPIs and widths).
    let bar = h_flex().w_full().h(px(12.0)).gap_0p5().children(
        first.values.iter().enumerate().filter_map(|(ix, &v)| {
            if !v.is_finite() || v <= 0.0 {
                return None;
            }
            let color = rush.series_mark(ix);
            let share = (v / total).clamp(0.02, 1.0) as f32;
            Some(
                div()
                    .h_full()
                    .w(relative(share))
                    .rounded(RADIUS_MARK)
                    .bg(color),
            )
        }),
    );

    let rows = v_flex()
        .w_full()
        .gap_1()
        .children(first.values.iter().enumerate().map(|(ix, &v)| {
            let label = labels
                .get(ix)
                .cloned()
                .unwrap_or_else(|| format!("Item {}", ix + 1));
            let pct = ((v.max(0.0) / total) * 100.0).round() as i64;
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
                        .child(div().size_2().rounded(RADIUS_MARK).bg(rush.series_mark(ix)))
                        .child(
                            div()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(label),
                        ),
                )
                .child(
                    h_flex()
                        .gap_2()
                        .flex_shrink_0()
                        .child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(format_datum(v, prefix, unit)),
                        )
                        .child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child(format!("{pct}%")),
                        ),
                )
        }));

    v_flex()
        .w_full()
        .gap_2()
        .child(bar)
        .child(rows)
        .into_any_element()
}
