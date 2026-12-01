//! The Research center: the header, then the experiment's team feed (with the live
//! comparison while a run is active), a project tab, the New experiment form or an empty
//! state, and the composer that sends to Main or steers its running turn.

use gpui::{
    AnyElement, AppContext as _, Context, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window,
    div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _, button::ButtonVariants as _, h_flex,
    input::{Input, InputState, Textarea, TextareaState},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::api::NewExperiment;
use super::{ExperimentForm, ResearchSpaceView};
use crate::models::AgentSummary;
use crate::models::space_build::timeline;
use crate::models::space_research::{
    ResearchExperiment, ResearchPageData, ResearchProjectDetail, ResearchRun, ResearchView,
    backend_label, comparison, comparison_max, experiment_status_label, format_metric, is_live_run,
    metric_label, run_status_label, short_name,
};
use crate::shell::{WINDOW_HEADER_HEIGHT, window_drag};
use crate::theme::{
    RADIUS_LG, RADIUS_PILL, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY,
    field_area, field_control, ghost_button, icon_button, secondary_button,
};
use crate::views::spaces::mission_feed::{FeedData, THREAD_MAX_WIDTH, render_feed};

impl ResearchSpaceView {
    pub(crate) fn build_experiment_form(&self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> ExperimentForm {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Ask only when uncertain"));
        let hypothesis = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 6));
        let command = cx.new(|cx| InputState::new(window, cx).placeholder("uv run eval.py --policy ask-first"));
        title.update(cx, |t, cx| t.focus(window, cx));
        ExperimentForm { title, hypothesis, command, parent }
    }

    pub(crate) fn open_experiment_form(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.experiment_form = Some(self.build_experiment_form(parent.clone(), window, cx));
        self.app_state.update(cx, |s, cx| {
            s.space_pages.research.start_new_experiment(parent);
            cx.notify();
        });
    }

    fn submit_experiment_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.experiment_form else {
            return;
        };
        let clean = |v: String| (!v.trim().is_empty()).then(|| v.trim().to_owned());
        let text = |input: &gpui::Entity<InputState>| clean(input.read(cx).value().to_string());
        let Some(title) = text(&form.title) else {
            return;
        };
        let (hypothesis, command, parent_id) = (clean(form.hypothesis.read(cx).value().to_string()), text(&form.command), form.parent.clone());
        let Some(project_id) = self.app_state.read(cx).space_pages.research.project_id() else {
            return;
        };
        self.app_state.update(cx, |s, cx| {
            s.research_create_experiment(
                NewExperiment { project_id, title, parent_id, hypothesis, command, initial_message: None },
                cx,
            )
        });
    }

    pub(crate) fn render_center(
        &mut self,
        rush: RushTheme,
        floating: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.app_state.read(cx);
        let page = state.space_pages.research.clone();
        let agents = state.agents.clone();
        if page.new_experiment.is_none() && self.experiment_form.is_some() {
            self.experiment_form = None;
        }
        let shown = self.inspector_shown(window);
        let title = match page.project() {
            Some(p) => format!("Research · {}", p.name),
            None => "Research".to_owned(),
        };
        let header = window_drag(div().id("research-header"))
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .px(px(20.0))
            .flex()
            .items_center()
            .gap_3()
            .border_b_1()
            .border_color(rush.hair)
            .child(div().flex_1().min_w_0().truncate().text_size(TYPE_BODY).font_weight(FontWeight::MEDIUM).text_color(rush.text).child(title))
            .when(floating || !shown, |this| {
                this.child(
                    icon_button("research-show-inspector")
                        .tooltip(if shown { "Hide experiment" } else { "Show experiment" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.inspector_choice = Some(!shown);
                            cx.notify();
                        }))
                        .child(Icon::new(KitIcon::PanelRight).size(px(15.0))),
                )
            });

        let body = if page.new_experiment.is_some() && page.project().is_some() {
            scroll_column("research-form", self.render_experiment_form(&page, rush, cx))
        } else if page.view != ResearchView::Feed && page.project().is_some() {
            let content = match page.project.ready() {
                Some(detail) => match page.view {
                    ResearchView::Compare => compare_view(detail, rush, cx),
                    ResearchView::Literature => literature_view(detail, rush),
                    _ => compute_view(detail, rush),
                },
                None => empty("Loading the project…", None::<&str>, rush),
            };
            scroll_column("research-tab", content)
        } else if let Some(err) = page.error.clone().filter(|_| page.projects.is_empty()) {
            centered(
                v_flex()
                    .items_center()
                    .gap_3()
                    .child(div().text_color(rush.danger).child(err))
                    .child(secondary_button("research-retry").label("Try again").on_click(cx.listener(|this, _, _, cx| {
                        this.app_state.update(cx, |s, cx| s.load_research(cx));
                    })))
                    .into_any_element(),
            )
        } else if !page.loaded {
            centered(empty("Loading Research…", None::<&str>, rush))
        } else if page.project().is_none() {
            centered(empty(
                "Add a research project",
                Some("A project is a folder on this machine. Each experiment in it gets its own git branch."),
                rush,
            ))
        } else if page.experiment().is_none() {
            let loading = !matches!(page.project, crate::models::space_pages::Load::Ready(_));
            centered(if loading {
                empty("Loading the project…", None::<&str>, rush)
            } else {
                empty("Start an experiment", Some("Describe what to test below, or create a baseline with the + beside the experiment tree."), rush)
            })
        } else {
            self.render_thread(&page, agents, rush, window, cx)
        };

        v_flex()
            .size_full()
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .when(page.project().is_some(), |this| this.child(self.render_composer(&page, rush, cx)))
            .into_any_element()
    }

    fn render_thread(
        &mut self,
        page: &ResearchPageData,
        agents: Vec<AgentSummary>,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let detail = page.detail();
        let posts = detail.map(|d| d.team_messages.clone()).unwrap_or_default();
        let chat = page.thread.chat();
        let entries = timeline(&chat, &posts);
        let requests = page.thread.state.as_ref().map(|s| s.pending_input_requests.clone()).unwrap_or_default();
        let working = page.working();
        let mut extra = Vec::new();
        if let (Some(detail), Some(project)) = (detail, page.project())
            && let Some(live) = detail.runs.iter().find(|r| is_live_run(r))
        {
            let rows = comparison(page.experiments(), &project.primary_metric);
            if !rows.is_empty() {
                extra.push(comparison_card(&rows, Some(live), Some(&detail.experiment.id), rush));
            }
        }
        let empty = entries.is_empty() && requests.is_empty() && !working && extra.is_empty();
        if empty && detail.is_some() {
            return centered(empty_state(
                "Experiment ready",
                Some("Message the team to refine the hypothesis, run the command or look for papers."),
                rush,
            ));
        }
        let data = FeedData {
            id: "research",
            entries,
            agents,
            tasks: Vec::new(),
            requests,
            working,
            result: None,
            loaded: detail.is_some(),
            empty: "No messages yet.",
        };
        render_feed(self, data, extra, rush, window, cx)
    }

    fn render_experiment_form(&self, page: &ResearchPageData, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let Some(form) = &self.experiment_form else {
            return empty("Opening the form…", None::<&str>, rush);
        };
        let parent = form.parent.as_ref().and_then(|id| page.experiments().iter().find(|e| &e.id == id));
        let from = match parent {
            Some(p) => format!("Branches from {}.", p.branch_name.clone().unwrap_or_else(|| p.title.clone())),
            None => "Starts from the project's current branch.".to_owned(),
        };
        let can_create = !page.busy && !form.title.read(cx).value().trim().is_empty();
        v_flex()
            .gap_3()
            .p_4()
            .rounded(RADIUS_LG)
            .bg(rush.sunken)
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().text_size(TYPE_HEADLINE).font_weight(FontWeight::MEDIUM).text_color(rush.text).child("New experiment"))
                    .child(div().text_size(TYPE_SECONDARY).text_color(rush.text_muted).child(from)),
            )
            .child(field(
                "Title",
                field_control(Input::new(&form.title)).into_any_element(),
                rush,
            ))
            .child(field(
                "Hypothesis (optional)",
                field_area(Textarea::new(&form.hypothesis))
                    .small()
                    .into_any_element(),
                rush,
            ))
            .child(field(
                "Command (optional)",
                field_control(Input::new(&form.command)).into_any_element(),
                rush,
            ))
            .when_some(page.action_error.clone(), |this, err| {
                this.child(div().text_size(TYPE_SECONDARY).text_color(rush.danger).child(err))
            })
            .child(
                h_flex()
                    .justify_end()
                    .gap_2()
                    .child(ghost_button("research-form-cancel").label("Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.experiment_form = None;
                        this.app_state.update(cx, |s, cx| {
                            s.space_pages.research.new_experiment = None;
                            cx.notify();
                        });
                    })))
                    .child(
                        secondary_button("research-form-create")
                            .label(if page.busy { "Creating…" } else { "Create experiment" })
                            .disabled(!can_create)
                            .on_click(cx.listener(|this, _, _, cx| this.submit_experiment_form(cx))),
                    ),
            )
            .into_any_element()
    }

    fn render_composer(&self, page: &ResearchPageData, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let working = page.working();
        let has_text = !self.composer.read(cx).value().trim().is_empty();
        let can_send = has_text && !page.busy && page.project().is_some();
        let error = page.action_error.clone().filter(|_| page.new_experiment.is_none());
        v_flex()
            .flex_shrink_0()
            .px(px(24.0))
            .pb(px(16.0))
            .pt_2()
            .child(
                v_flex()
                    .w_full()
                    .max_w(px(THREAD_MAX_WIDTH))
                    .mx_auto()
                    .gap_2()
                    .when_some(error, |this, err| this.child(div().px_1().text_size(TYPE_SECONDARY).text_color(rush.danger).child(err)))
                    .child(
                        h_flex()
                            .px_1()
                            .gap_1p5()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(Icon::new(KitIcon::Users).size(px(13.0)).text_color(rush.icon))
                            .child("Dino reads your message and brings in the research team."),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .px_3()
                            .pt_3()
                            .pb(px(10.0))
                            .rounded(px(20.0))
                            .border_1()
                            .border_color(rush.hair)
                            .bg(rush.surface)
                            .child(div().text_size(TYPE_BODY).text_color(rush.text).child(Textarea::new(&self.composer).appearance(false).bordered(false)))
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .when(working, |this| {
                                        this.child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child("Sending steers the running experiment"))
                                    })
                                    .child(
                                        div().ml_auto().child(
                                            gpui_component::button::Button::new("research-send")
                                                .primary()
                                                .w(px(28.0))
                                                .h(px(28.0))
                                                .p_0()
                                                .rounded(RADIUS_PILL)
                                                .tooltip(if working { "Steer" } else { "Send" })
                                                .disabled(!can_send)
                                                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx)))
                                                .child(Icon::new(IconName::ArrowUp).size(px(15.0))),
                                        ),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

fn field(label: &'static str, input: AnyElement, rush: RushTheme) -> AnyElement {
    v_flex()
        .gap_1()
        .child(div().text_size(TYPE_MICRO).text_color(rush.text_muted).child(label))
        .child(input)
        .into_any_element()
}

fn scroll_column(id: &'static str, content: AnyElement) -> AnyElement {
    div()
        .id(id)
        .size_full()
        .overflow_y_scrollbar()
        .child(v_flex().w_full().max_w(px(THREAD_MAX_WIDTH)).mx_auto().px(px(24.0)).py(px(20.0)).gap_3().child(content))
        .into_any_element()
}

fn centered(content: AnyElement) -> AnyElement {
    v_flex().size_full().items_center().justify_center().p_6().child(content).into_any_element()
}

fn empty_state(title: &'static str, body: Option<impl Into<SharedString>>, rush: RushTheme) -> AnyElement {
    v_flex()
        .max_w(px(420.0))
        .items_center()
        .gap_1()
        .text_center()
        .child(div().text_size(TYPE_BODY).font_weight(FontWeight::MEDIUM).text_color(rush.text).child(title))
        .children(body.map(|b| div().text_size(TYPE_SECONDARY).text_color(rush.text_muted).child(b.into())))
        .into_any_element()
}

fn empty(title: &'static str, body: Option<impl Into<SharedString>>, rush: RushTheme) -> AnyElement {
    if body.is_none() {
        return div().py_6().text_size(TYPE_SECONDARY).text_color(rush.text_muted).child(title).into_any_element();
    }
    div().py_6().flex().justify_center().child(empty_state(title, body, rush)).into_any_element()
}

fn heading(text: &'static str, rush: RushTheme) -> AnyElement {
    div().text_size(TYPE_HEADLINE).font_weight(FontWeight::MEDIUM).text_color(rush.text).child(text).into_any_element()
}

/// Every experiment with a primary metric as a bar, highest first; a live run heads it.
pub(crate) fn comparison_card(
    rows: &[(&ResearchExperiment, f64)],
    live: Option<&ResearchRun>,
    selected: Option<&str>,
    rush: RushTheme,
) -> AnyElement {
    let max = comparison_max(rows, true);
    let caption = match live {
        Some(run) => h_flex()
            .gap_2()
            .font_family(crate::fonts::MONO_FONT_FAMILY)
            .child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(rush.accent))
            .child(match run.sessions_total {
                Some(total) => format!("{} · {} of {total} sessions", run.label, run.sessions_done),
                None => run.label.clone(),
            })
            .into_any_element(),
        None => div().child("Comparison").into_any_element(),
    };
    v_flex()
        .gap_2()
        .px_3()
        .py(px(10.0))
        .rounded(RADIUS_LG)
        .bg(rush.sunken)
        .child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(caption))
        .children(rows.iter().map(|(e, value)| {
            let is_selected = selected == Some(e.id.as_str());
            let width = if max > 0.0 { (value / max * 100.0).max(2.0) } else { 0.0 };
            h_flex()
                .gap_2()
                .text_size(TYPE_MICRO)
                .child(
                    div()
                        .w(px(120.0))
                        .truncate()
                        .font_family(crate::fonts::MONO_FONT_FAMILY)
                        .text_color(if is_selected { rush.text } else { rush.text_muted })
                        .child(short_name(e)),
                )
                .child(
                    div().flex_1().h(px(6.0)).rounded(RADIUS_PILL).bg(rush.hair).overflow_hidden().child(
                        div()
                            .h_full()
                            .w(relative((width / 100.0) as f32))
                            .rounded(RADIUS_PILL)
                            .bg(if is_selected { rush.accent } else { rush.icon }),
                    ),
                )
                .child(
                    div()
                        .w(px(56.0))
                        .text_right()
                        .font_family(crate::fonts::MONO_FONT_FAMILY)
                        .text_color(rush.text)
                        .child(format_metric(Some(*value), true)),
                )
                .into_any_element()
        }))
        .into_any_element()
}

fn table_row(cells: Vec<(AnyElement, Option<f32>, bool)>, rush: RushTheme, header: bool) -> AnyElement {
    h_flex()
        .min_h(px(32.0))
        .px_3()
        .gap_2()
        .border_b_1()
        .border_color(rush.hair)
        .text_size(if header { TYPE_MICRO } else { TYPE_SECONDARY })
        .text_color(if header { rush.text_subtle } else { rush.text })
        .children(cells.into_iter().map(|(cell, width, right)| {
            let base = match width {
                Some(w) => div().w(px(w)).flex_shrink_0(),
                // The flexible column keeps clear of the fixed one after it.
                None => div().flex_1().min_w_0().pr_3(),
            };
            base.truncate().when(right, |d| d.text_right()).child(cell).into_any_element()
        }))
        .into_any_element()
}

fn text(t: impl Into<SharedString>) -> AnyElement {
    div().child(t.into()).into_any_element()
}

fn mono(t: impl Into<SharedString>) -> AnyElement {
    div().font_family(crate::fonts::MONO_FONT_FAMILY).child(t.into()).into_any_element()
}

fn compare_view(detail: &ResearchProjectDetail, rush: RushTheme, cx: &mut Context<ResearchSpaceView>) -> AnyElement {
    let primary = detail.project.primary_metric.clone();
    let rows = comparison(&detail.experiments, &primary);
    let mut col = v_flex().gap_4().child(heading("Compare runs", rush));
    if rows.is_empty() {
        let body = format!("Experiments appear here once a run reports {}.", metric_label(&primary).to_lowercase());
        return col.child(empty("Nothing to compare yet", Some(body), rush)).into_any_element();
    }
    col = col.child(comparison_card(&rows, None, None, rush));
    let mut table = v_flex().child(table_row(
        vec![
            (text("Experiment"), None, false),
            (text("Status"), Some(90.0), false),
            (text("Runs"), Some(48.0), true),
            (text(metric_label(&primary)), Some(80.0), true),
        ],
        rush,
        true,
    ));
    for (e, value) in rows {
        let id = e.id.clone();
        table = table.child(
            div()
                .id(ElementId::Name(format!("research-compare-{}", e.id).into()))
                .cursor_pointer()
                .hover(|s| s.bg(rush.fill))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.app_state.update(cx, |s, cx| s.research_select_experiment(&id, cx));
                }))
                .child(table_row(
                    vec![
                        (text(e.title.clone()), None, false),
                        (text(experiment_status_label(&e.status)), Some(90.0), false),
                        (mono(e.run_count.to_string()), Some(48.0), true),
                        (mono(format_metric(Some(value), true)), Some(80.0), true),
                    ],
                    rush,
                    false,
                )),
        );
    }
    col.child(table).into_any_element()
}

fn literature_view(detail: &ResearchProjectDetail, rush: RushTheme) -> AnyElement {
    let col = v_flex().gap_3().child(heading("Literature", rush));
    if detail.papers.is_empty() {
        return col
            .child(empty("No papers yet", Some("Ask the team to find papers that support or refute a hypothesis; they record them here."), rush))
            .into_any_element();
    }
    col.child(
        v_flex()
            .rounded(RADIUS_LG)
            .bg(rush.sunken)
            .py_1()
            .children(detail.papers.iter().map(|p| super::inspector::paper_row(p, "lit", rush))),
    )
    .into_any_element()
}

fn compute_view(detail: &ResearchProjectDetail, rush: RushTheme) -> AnyElement {
    let live: Vec<&ResearchRun> = detail.runs.iter().filter(|r| is_live_run(r)).collect();
    let col = v_flex().gap_3().child(heading("Compute", rush));
    if live.is_empty() {
        return col
            .child(empty("No live runs", Some("Runs the team starts show here while they are queued or running."), rush))
            .into_any_element();
    }
    let mut table = v_flex().child(table_row(
        vec![
            (text("Run"), Some(80.0), false),
            (text("Experiment"), None, false),
            (text("Backend"), Some(70.0), false),
            (text("Status"), Some(80.0), false),
            (text("Sessions"), Some(70.0), true),
        ],
        rush,
        true,
    ));
    for run in live {
        let title = detail.experiments.iter().find(|e| e.id == run.experiment_id).map(|e| e.title.clone()).unwrap_or_else(|| "—".to_owned());
        let sessions = match run.sessions_total {
            Some(total) if total > 0 => format!("{} / {total}", run.sessions_done),
            _ => run.sessions_done.to_string(),
        };
        table = table.child(table_row(
            vec![
                (mono(run.label.clone()), Some(80.0), false),
                (text(title), None, false),
                (text(backend_label(&run.backend)), Some(70.0), false),
                (
                    h_flex()
                        .gap_1p5()
                        .child(div().size(px(7.0)).flex_shrink_0().rounded(RADIUS_PILL).bg(super::inspector::run_color(&run.status, &rush)))
                        .child(run_status_label(&run.status))
                        .into_any_element(),
                    Some(80.0),
                    false,
                ),
                (mono(sessions), Some(70.0), true),
            ],
            rush,
            false,
        ));
    }
    col.child(table).into_any_element()
}
