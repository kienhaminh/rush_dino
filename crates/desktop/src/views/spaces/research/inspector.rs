//! The Experiment inspector: status and branches, hypothesis and command, metric tiles with
//! deltas against the parent, the latest run's primary metric over sessions, the Runs table
//! and Evidence, with New child and Run.

use gpui::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, PathBuilder, SharedString, StatefulInteractiveElement as _, Styled, canvas,
    div, point, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, Icon, h_flex, scroll::ScrollableElement as _, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::{INSPECTOR_WIDTH, ResearchSpaceView};
use crate::models::space_research::{
    ResearchPaper, backend_label, experiment_status_label, format_delta, format_metric,
    metric_label, metric_names, paper_link_ok, run_status_label,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::theme::{
    RADIUS_LG, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO,
    TYPE_SECONDARY, ghost_button, icon_button, secondary_button,
};

impl ResearchSpaceView {
    pub(crate) fn render_inspector(&mut self, rush: RushTheme, floating: bool, cx: &mut Context<Self>) -> AnyElement {
        let state = self.app_state.read(cx);
        let page = state.space_pages.research.clone();
        let header = window_drag(div().id("research-inspector-header"))
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .px_4()
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(rush.hair)
            .child(div().flex_1().text_size(TYPE_SECONDARY).text_color(rush.text_subtle).child("Experiment"));

        let experiment = page.experiment().cloned();
        let project = page.project().cloned();
        let header = match (&experiment, &project) {
            (Some(e), Some(_)) => {
                let parent = Some(e.id.clone());
                let can_run = !e.command.trim().is_empty() && !page.busy && !page.working();
                header
                    .child(ghost_button("research-new-child").label("New child").on_click(cx.listener(move |this, _, window, cx| {
                        this.open_experiment_form(parent.clone(), window, cx);
                        if super::floating(window) {
                            this.inspector_choice = Some(false);
                        }
                    })))
                    .child(
                        secondary_button("research-run")
                            .label("Run")
                            .tooltip(if e.command.trim().is_empty() { "Add a command first" } else { "Ask Dino to run the command" })
                            .disabled(!can_run)
                            .on_click(cx.listener(|this, _, _, cx| this.app_state.update(cx, |s, cx| s.research_run(cx)))),
                    )
            }
            _ => header,
        }
        .when(floating, |this| {
            this.child(
                icon_button("research-hide-inspector")
                    .tooltip("Hide experiment")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.inspector_choice = Some(false);
                        cx.notify();
                    }))
                    .child(Icon::new(KitIcon::PanelRightClose).size(px(15.0))),
            )
        });

        let body = match (experiment, project) {
            (Some(e), Some(project)) => {
                let detail = page.detail();
                let parent = detail.and_then(|d| d.parent.clone());
                let runs = detail.map(|d| d.runs.clone()).unwrap_or_default();
                let papers = detail.map(|d| d.papers.clone()).unwrap_or_default();
                let primary = project.primary_metric.clone();
                let names = metric_names(&e.metrics, &primary);
                let series = runs.first().map(|r| r.series.clone()).unwrap_or_default();
                let from = parent.as_ref().and_then(|p| p.branch_name.clone()).unwrap_or_else(|| e.base_branch.clone());
                let status_bg = match e.status.as_str() {
                    "running" => rush.accent,
                    "done" => rush.success,
                    "failed" => rush.danger,
                    _ => rush.fill,
                };
                let status_fg = if matches!(e.status.as_str(), "running" | "done" | "failed") { rush.on_accent } else { rush.text_muted };

                v_flex()
                    .gap_5()
                    .p_4()
                    .child(
                        v_flex()
                            .gap_1p5()
                            .child(div().text_size(TYPE_HEADLINE).font_weight(FontWeight::MEDIUM).text_color(rush.text).child(e.title.clone()))
                            .child(
                                h_flex()
                                    .flex_wrap()
                                    .gap_1p5()
                                    .text_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .h(px(20.0))
                                            .px_1p5()
                                            .rounded(RADIUS_MD)
                                            .bg(status_bg)
                                            .text_color(status_fg)
                                            .when(e.status == "frozen", |this| this.child(Icon::new(KitIcon::Lock).size(px(11.0))))
                                            .child(experiment_status_label(&e.status)),
                                    )
                                    .when_some(e.branch_name.clone(), |this, b| {
                                        this.child(
                                            h_flex()
                                                .gap_1()
                                                .font_family(crate::fonts::MONO_FONT_FAMILY)
                                                .child(Icon::new(KitIcon::GitBranch).size(px(11.0)))
                                                .child(b),
                                        )
                                    })
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .child("from")
                                            .child(div().font_family(crate::fonts::MONO_FONT_FAMILY).child(from)),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .px_3()
                            .py(px(10.0))
                            .rounded(RADIUS_LG)
                            .bg(rush.sunken)
                            .text_size(TYPE_SECONDARY)
                            .child(div().text_size(TYPE_MICRO).font_weight(FontWeight::MEDIUM).text_color(rush.text_subtle).child("HYPOTHESIS"))
                            .child(if e.hypothesis.trim().is_empty() {
                                div().text_color(rush.text_muted).child("No hypothesis yet. Ask Dino to write one.")
                            } else {
                                div().text_color(rush.text).child(e.hypothesis.clone())
                            })
                            .when(!e.command.trim().is_empty(), |this| {
                                this.child(
                                    div()
                                        .px_2()
                                        .py_1()
                                        .rounded(RADIUS_MD)
                                        .bg(rush.canvas)
                                        .font_family(crate::fonts::MONO_FONT_FAMILY)
                                        .text_size(TYPE_MICRO)
                                        .text_color(rush.text)
                                        .child(e.command.clone()),
                                )
                            }),
                    )
                    .when(!names.is_empty(), |this| {
                        let tiles = names.iter().take(6).map(|name| {
                            let value = e.metrics.get(name).copied();
                            let delta = format_delta(value, parent.as_ref().and_then(|p| p.metrics.get(name).copied()));
                            v_flex()
                                .min_w_0()
                                .gap_0p5()
                                .px(px(10.0))
                                .py_2()
                                .rounded(RADIUS_LG)
                                .bg(rush.sunken)
                                .child(div().truncate().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(metric_label(name)))
                                .child(
                                    div()
                                        .font_family(crate::fonts::MONO_FONT_FAMILY)
                                        .text_size(TYPE_BODY)
                                        .text_color(rush.text)
                                        .child(format_metric(value, *name == primary)),
                                )
                                .children(delta.map(|d| {
                                    div().font_family(crate::fonts::MONO_FONT_FAMILY).text_size(TYPE_MICRO).text_color(rush.text_muted).child(d)
                                }))
                                .into_any_element()
                        });
                        this.child(div().grid().grid_cols(3).gap_2().children(tiles))
                    })
                    .child(section(
                        format!("{} over sessions", metric_label(&primary)),
                        None,
                        series_chart(series, rush),
                        rush,
                    ))
                    .child(section(
                        "Runs".to_owned(),
                        Some(runs.len().to_string()),
                        if runs.is_empty() {
                            quiet("No runs recorded yet.", rush)
                        } else {
                            v_flex()
                                .child(run_row(["Run", "Backend", "Status", &metric_label(&primary)].map(str::to_owned), None, rush, true))
                                .children(runs.iter().map(|r| {
                                    let tone = run_color(&r.status, &rush);
                                    run_row(
                                        [
                                            r.label.clone(),
                                            backend_label(&r.backend),
                                            run_status_label(&r.status).to_owned(),
                                            format_metric(r.metrics.get(&primary).copied(), true),
                                        ],
                                        Some(tone),
                                        rush,
                                        false,
                                    )
                                }))
                                .into_any_element()
                        },
                        rush,
                    ))
                    .child(section(
                        "Evidence".to_owned(),
                        Some(if papers.len() == 1 { "1 paper".to_owned() } else { format!("{} papers", papers.len()) }),
                        if papers.is_empty() {
                            quiet("No papers recorded for this experiment.", rush)
                        } else {
                            v_flex().children(papers.iter().map(|p| paper_row(p, "ev", rush))).into_any_element()
                        },
                        rush,
                    ))
                    .into_any_element()
            }
            _ => v_flex()
                .gap_1()
                .p_4()
                .child(div().text_size(TYPE_HEADLINE).font_weight(FontWeight::MEDIUM).text_color(rush.text).child("Experiment"))
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child("Select or create an experiment to see its hypothesis, metrics and runs."),
                )
                .into_any_element(),
        };

        v_flex()
            .id("research-inspector")
            .w(px(INSPECTOR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .bg(rush.canvas)
            .when(floating, |this| this.absolute().top_0().right_0().bottom_0().shadow(rush.shadow_float()))
            .when(!floating, |this| this.border_l_1().border_color(rush.hair))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(div().id("research-inspector-body").flex_1().min_h_0().overflow_y_scrollbar().child(body))
            .into_any_element()
    }
}

fn section(label: String, aside: Option<String>, content: AnyElement, rush: RushTheme) -> AnyElement {
    v_flex()
        .gap_1()
        .child(
            h_flex()
                .text_size(TYPE_SECONDARY)
                .child(div().flex_1().font_weight(FontWeight::MEDIUM).text_color(rush.text).child(label))
                .children(aside.map(|a| div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(a))),
        )
        .child(v_flex().rounded(RADIUS_LG).bg(rush.sunken).py_1().child(content))
        .into_any_element()
}

fn quiet(text: &'static str, rush: RushTheme) -> AnyElement {
    div().px_3().py_2().text_size(TYPE_SECONDARY).text_color(rush.text_muted).child(text).into_any_element()
}

fn run_row(cells: [String; 4], tone: Option<gpui::Hsla>, rush: RushTheme, header: bool) -> AnyElement {
    let [run, backend, status, metric] = cells;
    h_flex()
        .h(px(28.0))
        .px_3()
        .gap_2()
        .text_size(TYPE_MICRO)
        .text_color(if header { rush.text_subtle } else { rush.text })
        .child(div().w(px(64.0)).truncate().when(!header, |d| d.font_family(crate::fonts::MONO_FONT_FAMILY)).child(run))
        .child(div().flex_1().min_w_0().truncate().child(backend))
        .child(
            h_flex()
                .w(px(84.0))
                .gap_1p5()
                .children(tone.map(|c| div().size(px(6.0)).flex_shrink_0().rounded(RADIUS_PILL).bg(c)))
                .child(div().truncate().child(status)),
        )
        .child(div().w(px(56.0)).text_right().when(!header, |d| d.font_family(crate::fonts::MONO_FONT_FAMILY)).child(metric))
        .into_any_element()
}

/// One paper: a `PDF` tag, its title (a link only for `http(s)` URLs), source and quote.
pub(crate) fn paper_row(paper: &ResearchPaper, scope: &str, rush: RushTheme) -> AnyElement {
    let link = paper.url.clone().filter(|u| paper_link_ok(u));
    let title = div().font_weight(FontWeight::MEDIUM).text_color(rush.text).child(paper.title.clone());
    let title = match link {
        Some(url) => div()
            .id(ElementId::Name(format!("research-paper-{scope}-{}", paper.id).into()))
            .cursor_pointer()
            .hover(|s| s.underline())
            .on_click(move |_, _, _| {
                let _ = open::that(&url);
            })
            .child(title)
            .into_any_element(),
        None => title.into_any_element(),
    };
    h_flex()
        .items_start()
        .gap_2p5()
        .px_3()
        .py_2()
        .text_size(TYPE_SECONDARY)
        .child(
            div()
                .mt(px(2.0))
                .px_1()
                .rounded(px(4.0))
                .bg(rush.canvas)
                .font_family(crate::fonts::MONO_FONT_FAMILY)
                .text_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child("PDF"),
        )
        .child(
            v_flex()
                .min_w_0()
                .gap_0p5()
                .child(title)
                .when(!paper.source.is_empty(), |this| {
                    this.child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(paper.source.clone()))
                })
                .when(!paper.quote.is_empty(), |this| {
                    this.child(div().text_size(TYPE_MICRO).text_color(rush.text_muted).child(format!("“{}”", paper.quote)))
                }),
        )
        .into_any_element()
}

/// The primary metric over sessions as a line with three y ticks; two points at least.
fn series_chart(series: Vec<f64>, rush: RushTheme) -> AnyElement {
    if series.len() < 2 {
        return quiet("The chart appears once a run reports two or more sessions.", rush);
    }
    let lo = series.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = series.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let pad = ((hi - lo) * 0.15).max(1.0);
    let (min, max) = (lo - pad, hi + pad);
    let ticks = [max, (max + min) / 2.0, min];
    let count = series.len();
    let line = rush.accent;
    let grid = rush.hair;
    v_flex()
        .gap_1()
        .px_3()
        .py_2()
        .child(
            h_flex()
                .gap_2()
                .h(px(112.0))
                .child(
                    v_flex()
                        .h_full()
                        .justify_between()
                        .font_family(crate::fonts::MONO_FONT_FAMILY)
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .children(ticks.map(|t| div().text_right().child(format_metric(Some(t), true)))),
                )
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, _| {
                            let w = f32::from(bounds.size.width);
                            let h = f32::from(bounds.size.height);
                            let y = |v: f64| bounds.origin.y + px(h - ((v - min) / (max - min)) as f32 * h);
                            for t in ticks {
                                let mut b = PathBuilder::stroke(px(1.0));
                                b.move_to(point(bounds.origin.x, y(t)));
                                b.line_to(point(bounds.origin.x + px(w), y(t)));
                                if let Ok(path) = b.build() {
                                    window.paint_path(path, grid);
                                }
                            }
                            let mut b = PathBuilder::stroke(px(1.75));
                            for (i, v) in series.iter().enumerate() {
                                let x = bounds.origin.x + px(i as f32 / (count - 1) as f32 * w);
                                if i == 0 {
                                    b.move_to(point(x, y(*v)));
                                } else {
                                    b.line_to(point(x, y(*v)));
                                }
                            }
                            if let Ok(path) = b.build() {
                                window.paint_path(path, line);
                            }
                        },
                    )
                    .flex_1()
                    .h_full(),
                ),
        )
        .child(
            h_flex()
                .pl(px(40.0))
                .justify_between()
                .font_family(crate::fonts::MONO_FONT_FAMILY)
                .text_size(TYPE_MICRO)
                .text_color(rush.text_subtle)
                .child("0")
                .child(SharedString::from(format!("{count} sessions"))),
        )
        .into_any_element()
}

/// The status dot colour of a run, shared by the Runs table and Compute.
pub(crate) fn run_color(status: &str, rush: &RushTheme) -> gpui::Hsla {
    match status {
        "running" => rush.accent,
        "queued" => rush.attention,
        "done" => rush.success,
        "failed" | "oom" => rush.danger,
        _ => rush.border_strong,
    }
}
