//! The Research left column: Projects (with Add project), the open project's experiment tree
//! and its tabs Compare runs, Literature and Compute.

use gpui::{
    AnyElement, AppContext as _, Context, ElementId, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window,
    div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _, h_flex, input::Input, input::InputState,
    scroll::ScrollableElement as _, v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::{NAV_WIDTH, ProjectForm, ResearchSpaceView};
use crate::models::space_research::{ResearchView, experiment_tree};
use crate::shell::{PAGE_HEADER_HEIGHT, clear_lights, window_drag};
use crate::theme::{
    RADIUS_LG, RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY, icon_button,
    secondary_button,
};

/// The status dot colour of an experiment.
pub(crate) fn experiment_color(status: &str, rush: &RushTheme) -> gpui::Hsla {
    match status {
        "running" => rush.accent,
        "done" | "frozen" => rush.success,
        "failed" => rush.danger,
        _ => rush.border_strong,
    }
}

impl ResearchSpaceView {
    fn open_project_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.project_form.take().is_some() {
            cx.notify();
            return;
        }
        let path = cx.new(|cx| InputState::new(window, cx).placeholder("~/research/oversight"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name (optional)"));
        path.update(cx, |p, cx| p.focus(window, cx));
        self.project_form = Some(ProjectForm { path, name, error: None, saving: false });
        cx.notify();
    }

    fn save_project_form(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.project_form else {
            return;
        };
        let path = form.path.read(cx).value().trim().to_owned();
        let name = form.name.read(cx).value().trim().to_owned();
        if path.is_empty() || form.saving {
            return;
        }
        form.saving = true;
        form.error = None;
        cx.notify();
        let view = cx.entity().downgrade();
        self.app_state.update(cx, move |s, cx| {
            s.research_add_project(path, (!name.is_empty()).then_some(name), cx, move |error, cx| {
                let _ = view.update(cx, |view, cx| {
                    match error {
                        None => view.project_form = None,
                        Some(err) => {
                            if let Some(form) = &mut view.project_form {
                                form.saving = false;
                                form.error = Some(err);
                            }
                        }
                    }
                    cx.notify();
                });
            });
        });
    }

    pub(crate) fn render_nav(&mut self, rush: RushTheme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.app_state.read(cx).space_pages.research;
        let loaded = page.loaded;
        let error = page.error.clone();
        let projects = page.projects.clone();
        let project = page.project().cloned();
        let project_id = page.project_id();
        let experiments = page.experiments().to_vec();
        let open_experiment = (page.view == ResearchView::Feed && page.new_experiment.is_none())
            .then(|| page.experiment_id())
            .flatten();
        let view = page.new_experiment.is_none().then_some(page.view);

        let header = window_drag(div().id("research-nav-header"))
            .h(PAGE_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(clear_lights(px(16.0), crate::shell::rail::RAIL_WIDTH, window))
            .pr(px(8.0))
            .flex()
            .items_center()
            .text_size(TYPE_SECONDARY)
            .font_weight(FontWeight::MEDIUM)
            .text_color(rush.text)
            .child("Research");

        let mut list: Vec<AnyElement> = Vec::new();
        list.push(group_row(
            "Projects",
            loaded.then_some(projects.len()),
            Some(
                icon_button("research-add-project")
                    .xsmall()
                    .tooltip("Add project")
                    .on_click(cx.listener(|this, _, window, cx| this.open_project_form(window, cx)))
                    .child(Icon::new(IconName::Plus).size(px(14.0)))
                    .into_any_element(),
            ),
            rush,
        ));
        if let Some(form) = &self.project_form {
            list.push(self.project_form_card(form, rush, cx));
        }
        // With no projects the centre shows the error and Try again; here it would repeat.
        let failed = error.is_some();
        if let Some(err) = error.filter(|_| !projects.is_empty()) {
            list.push(note(err, rush.danger));
        } else if !loaded && projects.is_empty() {
            list.push(note("Loading projects…".to_owned(), rush.text_muted));
        } else if projects.is_empty() && self.project_form.is_none() && !failed {
            list.push(note("Add a project folder to start experimenting.".to_owned(), rush.text_muted));
        }
        for p in &projects {
            let id = p.id.clone();
            let selected = project_id.as_deref() == Some(p.id.as_str());
            list.push(
                row(SharedString::from(format!("research-project-{}", p.id)), selected, rush)
                    .h(px(30.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.experiment_form = None;
                        this.app_state.update(cx, |s, cx| s.research_select_project(&id, cx));
                    }))
                    .child(div().flex_1().min_w_0().truncate().text_color(rush.text).child(p.name.clone()))
                    .child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(format!("{} exp", p.experiment_count)))
                    .into_any_element(),
            );
        }

        if let Some(project) = project {
            list.push(group_row(
                format!("Experiment tree · {}", project.name),
                Some(experiments.len()),
                Some(
                    icon_button("research-new-experiment")
                        .xsmall()
                        .tooltip("New experiment")
                        .on_click(cx.listener(|this, _, window, cx| this.open_experiment_form(None, window, cx)))
                        .child(Icon::new(IconName::Plus).size(px(14.0)))
                        .into_any_element(),
                ),
                rush,
            ));
            let tree = experiment_tree(&experiments);
            if tree.is_empty() {
                list.push(note("No experiments yet. Start with a baseline.".to_owned(), rush.text_muted));
            }
            for row_data in tree {
                let e = row_data.experiment;
                let id = e.id.clone();
                let selected = open_experiment.as_deref() == Some(e.id.as_str());
                let live = e.active_run_id.is_some();
                list.push(
                    row(SharedString::from(format!("research-exp-{}", e.id)), selected, rush)
                        .items_start()
                        .py(px(6.0))
                        .pl(px(8.0 + 16.0 * row_data.depth.min(4) as f32))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.experiment_form = None;
                            this.app_state.update(cx, |s, cx| s.research_select_experiment(&id, cx));
                        }))
                        .child(
                            div()
                                .mt(px(6.0))
                                .size(px(7.0))
                                .flex_shrink_0()
                                .rounded(RADIUS_PILL)
                                .bg(experiment_color(&e.status, &rush))
                                .when(live, |this| this.border_1().border_color(rush.accent)),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().text_color(rush.text).child(e.title.clone()))
                                .when_some(e.branch_name.clone(), |this, b| {
                                    this.child(
                                        div()
                                            .truncate()
                                            .font_family(crate::fonts::MONO_FONT_FAMILY)
                                            .text_size(TYPE_MICRO)
                                            .text_color(rush.text_subtle)
                                            .child(b),
                                    )
                                }),
                        )
                        .when(e.status == "frozen", |this| {
                            this.child(Icon::new(KitIcon::Lock).size(px(12.0)).mt(px(3.0)).text_color(rush.text_subtle))
                        })
                        .into_any_element(),
                );
            }

            list.push(group_row("Project", None, None, rush));
            let live = (project.live_run_count > 0).then(|| format!("{} live", project.live_run_count));
            let papers = (project.paper_count > 0).then(|| project.paper_count.to_string());
            for (tab, label, icon, count) in [
                (ResearchView::Compare, "Compare runs", KitIcon::Rows3, None),
                (ResearchView::Literature, "Literature", KitIcon::BookOpen, papers),
                (ResearchView::Compute, "Compute", KitIcon::Cpu, live),
            ] {
                let selected = view == Some(tab);
                list.push(
                    row(SharedString::from(format!("research-tab-{label}")), selected, rush)
                        .h(px(30.0))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.experiment_form = None;
                            this.app_state.update(cx, |s, cx| {
                                s.space_pages.research.show_view(tab);
                                cx.notify();
                            });
                        }))
                        .child(Icon::new(icon).size(px(15.0)).text_color(rush.icon))
                        .child(div().flex_1().min_w_0().truncate().text_color(rush.text).child(label))
                        .children(count.map(|c| div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(c)))
                        .into_any_element(),
                );
            }
        }

        v_flex()
            .id("research-nav")
            .w(px(NAV_WIDTH))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(rush.hair)
            .child(header)
            .child(
                v_flex()
                    .id("research-nav-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .px(px(8.0))
                    .pb_3()
                    .gap_px()
                    .children(list),
            )
            .into_any_element()
    }

    fn project_form_card(&self, form: &ProjectForm, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let can_save = !form.saving && !form.path.read(cx).value().trim().is_empty();
        v_flex()
            .gap_2()
            .p(px(10.0))
            .mb_1()
            .rounded(RADIUS_LG)
            .bg(rush.sunken)
            .child(label("Folder", rush))
            .child(Input::new(&form.path).small())
            .child(label("Name (optional)", rush))
            .child(Input::new(&form.name).small())
            .when_some(form.error.clone(), |this, err| {
                this.child(div().text_size(TYPE_SECONDARY).text_color(rush.danger).child(err))
            })
            .child(
                secondary_button("research-project-save")
                    .label(if form.saving { "Adding…" } else { "Add project" })
                    .disabled(!can_save)
                    .on_click(cx.listener(|this, _, _, cx| this.save_project_form(cx))),
            )
            .into_any_element()
    }
}

fn row(id: SharedString, selected: bool, rush: RushTheme) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(ElementId::Name(id))
        .px_2()
        .gap_2()
        .rounded(RADIUS_MD)
        .text_size(TYPE_SECONDARY)
        .cursor_pointer()
        .when(selected, |this| this.bg(rush.selection))
        .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
}

fn group_row(text: impl Into<SharedString>, count: Option<usize>, action: Option<AnyElement>, rush: RushTheme) -> AnyElement {
    h_flex()
        .h(px(28.0))
        .mt_2()
        .px_2()
        .gap_2()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_subtle)
        .child(div().flex_1().min_w_0().truncate().child(text.into()))
        .children(count.map(|n| div().child(n.to_string())))
        .children(action)
        .into_any_element()
}

fn note(text: String, color: gpui::Hsla) -> AnyElement {
    div().px_2().py_1().text_size(TYPE_SECONDARY).text_color(color).child(text).into_any_element()
}

fn label(text: &'static str, rush: RushTheme) -> AnyElement {
    div().text_size(TYPE_MICRO).text_color(rush.text_muted).child(text).into_any_element()
}
