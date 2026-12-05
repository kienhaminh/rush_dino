//! The session panel: Overview, Changes, Files and Processes (docs/features/spaces.md,
//! Workspace tabs). Every tab reads; only Stop and the Overview's project rename and delete act.

use gpui::{
    AnyElement, AppContext as _, Context, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, Window,
    div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _,
    Icon, IconName, Sizable as _, h_flex,
    input::{Editor, EditorState, Input},
    scroll::ScrollableElement as _,
    text::TextView,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::super::office::tab::OfficePageTabView;
use super::{BuildSpaceView, FilesMode, PANEL_WIDTH};
use super::sidebar::tone_color;
use crate::fonts::MONO_FONT_FAMILY;
use crate::models::space_build::{
    ActivePanelTab, AnsiColor, BuildChangesStatus, BuildFileContent, BuildPullRequestStatus,
    DiffLineKind, FileKind, PanelTab, StatusTone, disk_size, doc_files, file_kind,
    git_unavailable_text, language_for, parse_ansi, parse_patch, process_state_label,
    pull_request_facts, session_bot_count, size_text, tree_rows,
};
use crate::models::space_pages::Load;
use crate::shell::WINDOW_HEADER_HEIGHT;
use crate::theme::{
    RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    destructive_button, field_control, ghost_button, icon_button, secondary_button,
};

impl BuildSpaceView {
    pub(crate) fn render_panel(
        &mut self,
        rush: RushTheme,
        floating: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let page = &self.app_state.read(cx).space_pages.build;
        let changed = match page.git.ready().map(|g| &g.changes) {
            Some(BuildChangesStatus::Ready { total_files, .. }) => Some(*total_files),
            _ => None,
        };
        let running = page
            .processes
            .ready()
            .map(|list| list.iter().filter(|p| p.state == "running").count())
            .filter(|n| *n > 0);

        let tabs = PanelTab::ALL.into_iter().map(|tab| {
            let selected = self.tab == ActivePanelTab::Fixed(tab);
            let count = match tab {
                PanelTab::Changes => changed.filter(|n| *n > 0).map(|n| n.to_string()),
                PanelTab::Processes => running.map(|n| n.to_string()),
                _ => None,
            };
            crate::shell::stops_window_drag(h_flex().id(ElementId::Name(format!("build-tab-{}", tab.label()).into())))
                .h(px(28.0))
                .px_2p5()
                .gap_1p5()
                .flex_shrink_0()
                .rounded(RADIUS_SM)
                .text_size(TYPE_SECONDARY)
                .cursor_pointer()
                .when(selected, |this| this.bg(rush.selection).text_color(rush.text))
                .when(!selected, |this| this.text_color(rush.text_muted).hover(|s| s.bg(rush.fill)))
                .on_click(cx.listener(move |this, _, _, cx| this.set_tab(tab, cx)))
                .child(tab.label())
                .when_some(count, |this, n| {
                    this.child(
                        div()
                            .min_w(px(16.0))
                            .h(px(16.0))
                            .px_1()
                            .rounded(RADIUS_PILL)
                            .bg(rush.fill)
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(n),
                    )
                })
                .into_any_element()
        });

        let office_tabs = self.office_tabs.clone().into_iter().map(|office| {
            let selected = self.tab == ActivePanelTab::OfficePage(office.page_id.clone());
            let open_id = office.page_id.clone();
            let mid_id = office.page_id.clone();
            let close_id = office.page_id.clone();
            crate::shell::stops_window_drag(h_flex().id(ElementId::Name(format!("build-tab-office-{}", office.page_id).into())))
                .h(px(28.0))
                .max_w(px(140.0))
                .pl_2p5()
                .pr_1p5()
                .gap_1()
                .flex_shrink_0()
                .rounded(RADIUS_SM)
                .text_size(TYPE_SECONDARY)
                .cursor_pointer()
                .when(selected, |this| this.bg(rush.selection).text_color(rush.text))
                .when(!selected, |this| this.text_color(rush.text_muted).hover(|s| s.bg(rush.fill)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set_active_tab(ActivePanelTab::OfficePage(open_id.clone()), cx);
                }))
                .on_mouse_down(
                    gpui::MouseButton::Middle,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_office_tab(&mid_id, cx);
                    }),
                )
                .child(div().flex_1().min_w_0().truncate().child(office.title))
                .child(
                    div()
                        .id(ElementId::Name(
                            format!("build-tab-office-close-{}", office.page_id).into(),
                        ))
                        .size(px(18.0))
                        .rounded(RADIUS_SM)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_color(rush.text_subtle)
                        .hover(|s| s.bg(rush.fill).text_color(rush.text))
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_office_tab(&close_id, cx);
                        }))
                        .child(Icon::new(IconName::Close).size(px(11.0))),
                )
                .into_any_element()
        });

        // The tab row is a page header row: its blank part drags the window.
        let strip = crate::shell::window_drag(h_flex().id("build-panel-strip"))
            .h(WINDOW_HEADER_HEIGHT)
            .flex_shrink_0()
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(rush.hair)
            .child(
                h_flex()
                    .id("build-panel-tabs")
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .overflow_x_scrollbar()
                    .children(tabs)
                    .children(office_tabs),
            )
            .child(
                div().flex_shrink_0().child(
                    icon_button("build-hide-panel")
                        .tooltip("Hide session panel (⌃⇧.)")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.panel_open = false;
                            cx.notify();
                        }))
                        .child(if floating { Icon::new(IconName::Close) } else { Icon::new(KitIcon::PanelRightClose) }.size(px(16.0))),
                ),
            );

        let body = match self.tab.clone() {
            ActivePanelTab::Fixed(PanelTab::Overview) => self.render_overview(rush, window, cx),
            ActivePanelTab::Fixed(PanelTab::Changes) => self.render_changes(rush, cx),
            ActivePanelTab::Fixed(PanelTab::Files) => self.render_files(rush, window, cx),
            ActivePanelTab::Fixed(PanelTab::Processes) => self.render_processes(rush, cx),
            ActivePanelTab::OfficePage(page_id) => self.render_office_tab(&page_id, rush, window, cx),
        };

        let panel = v_flex()
            .id("build-panel")
            .w(px(PANEL_WIDTH))
            .h_full()
            .flex_shrink_0()
            .bg(rush.canvas)
            .child(strip)
            .child(div().flex_1().min_h_0().child(body));
        if floating {
            panel
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .max_w(gpui::relative(0.9))
                .shadow(rush.shadow_float())
                .into_any_element()
        } else {
            panel.border_l_1().border_color(rush.hair).into_any_element()
        }
    }

    fn render_office_tab(
        &mut self,
        page_id: &str,
        _rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let session_id = self.panel_session.clone().unwrap_or_default();
        let view = if let Some(existing) = self.office_views.get(page_id).cloned() {
            existing
        } else {
            let app_state = self.app_state.clone();
            let id_for_view = page_id.to_owned();
            let id_for_title = page_id.to_owned();
            let id_for_missing = page_id.to_owned();
            let sid_for_title = session_id.clone();
            let sid_for_missing = session_id;
            let build_for_title = cx.weak_entity();
            let build_for_missing = cx.weak_entity();
            let created = cx.new(|cx| {
                OfficePageTabView::new(
                    app_state,
                    id_for_view,
                    move |title, cx| {
                        let _ = build_for_title.update(cx, |view, cx| {
                            view.update_office_tab_title(&sid_for_title, &id_for_title, title, cx);
                        });
                    },
                    move |missing_id, cx| {
                        let _ = build_for_missing.update(cx, |view, cx| {
                            view.drop_missing_office_tab(&sid_for_missing, &id_for_missing, cx);
                            let _ = missing_id;
                        });
                    },
                    window,
                    cx,
                )
            });
            self.office_views.insert(page_id.to_owned(), created.clone());
            created
        };
        div().size_full().child(view).into_any_element()
    }

    fn render_overview(&mut self, rush: RushTheme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.app_state.read(cx);
        let page = &state.space_pages.build;
        let Some(session) = page.open_session().cloned() else {
            return div().into_any_element();
        };
        let detail = page.detail.clone();
        let tasks = detail.as_ref().map(|d| d.tasks.clone()).unwrap_or_default();
        let posts = detail.as_ref().map(|d| d.team_messages.clone()).unwrap_or_default();
        let project = detail.as_ref().and_then(|d| d.project.clone());
        let overview = page.overview.clone();
        let agents = state.agents.clone();
        let git = page.git.clone();
        let disk = page.disk;
        let force_delete = page.force_delete.clone();
        let busy = page.busy;
        let started = crate::models::space_build::clock_time(&session.created_at, chrono::Local::now());
        let bots = session_bot_count(&tasks, &posts);

        if let Some(p) = &project
            && self.project_name_for.as_deref() != Some(p.id.as_str())
        {
            self.project_name_for = Some(p.id.clone());
            let name = p.name.clone();
            self.project_name.update(cx, |s, cx| s.set_value(name, window, cx));
        }

        let mut sections: Vec<AnyElement> = Vec::new();
        sections.push(
            v_flex()
                .p_3()
                .gap_1()
                .rounded(RADIUS_LG)
                .bg(rush.item)
                .child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child("Goal"))
                .child(div().text_size(TYPE_SECONDARY).font_weight(FontWeight::MEDIUM).text_color(rush.text).child(session.title.clone()))
                .when(!session.summary.trim().is_empty(), |this| {
                    this.child(div().text_size(TYPE_SECONDARY).text_color(rush.text_muted).child(session.summary.clone()))
                })
                .child(
                    div()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(format!(
                            "{} · {bots} bot{} · started {started}",
                            project.as_ref().map_or_else(|| session.project_name.clone().unwrap_or_default(), |p| p.name.clone()),
                            if bots == 1 { "" } else { "s" }
                        )),
                )
                .into_any_element(),
        );

        if let Some(overview) = &overview {
            sections.extend(self.overview_blocks(overview, &agents, rush, cx));
        }

        // Pull request, Checks, Reviews.
        match git.ready().map(|g| &g.pull_request) {
            Some(BuildPullRequestStatus::Found { pr }) => {
                let url = pr.url.clone();
                let facts = pull_request_facts(pr);
                sections.push(section(
                    "Pull request",
                    url.map(|u| {
                        ghost_button("build-pr-open")
                            .xsmall()
                            .label("Open on GitHub")
                            .on_click(move |_, _, _| {
                                let _ = open::that(&u);
                            })
                            .into_any_element()
                    }),
                    v_flex()
                        .gap_1()
                        .child(div().text_size(TYPE_SECONDARY).text_color(rush.text).child(pr.title.clone()))
                        .child(
                            div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(format!(
                                "{}{} · {}",
                                pr.state,
                                if pr.is_draft { " draft" } else { "" },
                                match pr.mergeable.as_str() {
                                    "mergeable" => "can merge",
                                    "conflicting" => "has conflicts",
                                    _ => "mergeability unknown",
                                }
                            )),
                        )
                        .child(fact_row(&facts, rush))
                        .into_any_element(),
                    rush,
                ));
                if !pr.checks.is_empty() {
                    let rows = pr.checks.iter().enumerate().map(|(ix, c)| {
                        let tone = match c.result.as_str() {
                            "passed" => StatusTone::Done,
                            "failed" | "cancelled" => StatusTone::Failed,
                            "pending" => StatusTone::Running,
                            _ => StatusTone::Idle,
                        };
                        let url = c.url.clone();
                        let duration = duration_text(c.started_at.as_deref(), c.completed_at.as_deref());
                        h_flex()
                            .id(("build-check", ix))
                            .h(px(28.0))
                            .gap_2()
                            .text_size(TYPE_SECONDARY)
                            .child(dot(tone_color(tone, &rush).unwrap_or(rush.border_strong)))
                            .child(div().flex_1().min_w_0().truncate().text_color(rush.text).child(c.name.clone()))
                            .child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(format!("{}{}", c.result, duration.map(|d| format!(" · {d}")).unwrap_or_default())))
                            .when_some(url, |this, u| {
                                this.cursor_pointer().on_click(move |_, _, _| {
                                    let _ = open::that(&u);
                                })
                            })
                            .into_any_element()
                    });
                    sections.push(section("Checks", None, v_flex().children(rows).into_any_element(), rush));
                }
                if !pr.reviews.is_empty() {
                    let rows = pr.reviews.iter().map(|r| {
                        h_flex()
                            .h(px(28.0))
                            .gap_2()
                            .text_size(TYPE_SECONDARY)
                            .child(div().flex_1().text_color(rush.text).child(r.author.clone()))
                            .child(div().text_size(TYPE_MICRO).text_color(rush.text_muted).child(match r.state.as_str() {
                                "approved" => "Approved".to_owned(),
                                "changes_requested" => "Changes requested".to_owned(),
                                "commented" => "Commented".to_owned(),
                                other => other.to_owned(),
                            }))
                            .into_any_element()
                    });
                    sections.push(section("Reviews", None, v_flex().children(rows).into_any_element(), rush));
                }
            }
            Some(BuildPullRequestStatus::None) => {
                sections.push(section("Pull request", None, muted("No pull request for this branch yet.", rush), rush));
            }
            Some(BuildPullRequestStatus::Unavailable { reason }) => {
                sections.push(section("Pull request", None, muted(git_unavailable_text(reason), rush), rush));
            }
            None => sections.push(section("Pull request", None, load_note(&git, rush), rush)),
        }

        // Changes.
        let changes = match git.ready().map(|g| &g.changes) {
            Some(BuildChangesStatus::Ready { files, .. }) if files.is_empty() => muted("No changes on the session branch yet.", rush),
            Some(BuildChangesStatus::Ready { files, .. }) => {
                let rows = files.iter().map(|f| {
                    let path = f.path.clone();
                    change_row(&f.path, f.added, f.deleted, false, rush)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_change = Some(path.clone());
                            let p = path.clone();
                            this.app_state.update(cx, |s, cx| s.build_open_diff(p, cx));
                            this.set_tab(PanelTab::Changes, cx);
                        }))
                        .into_any_element()
                });
                v_flex().children(rows).into_any_element()
            }
            Some(BuildChangesStatus::Unavailable { reason }) => muted(git_unavailable_text(reason), rush),
            None => load_note(&git, rush),
        };
        sections.push(section("Changes", None, changes, rush));

        if let Some(worktree) = session.worktree_path.clone() {
            sections.push(section(
                "Worktree",
                None,
                v_flex()
                    .gap_1()
                    .child(mono(worktree, rush))
                    .child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(match disk {
                        Some(bytes) => format!("{} on disk", disk_size(bytes)),
                        None => "Measuring…".to_owned(),
                    }))
                    .into_any_element(),
                rush,
            ));
        }

        // Session tasks.
        let task_rows: Vec<AnyElement> = tasks
            .iter()
            .map(|t| {
                let id = t.id.clone();
                h_flex()
                    .id(ElementId::Name(format!("build-task-{}", t.id).into()))
                    .h(px(28.0))
                    .gap_2()
                    .text_size(TYPE_SECONDARY)
                    .cursor_pointer()
                    .hover(|s| s.bg(rush.fill))
                    .rounded(RADIUS_SM)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.app_state.update(cx, |s, cx| s.open_board_task(Some(id), cx));
                    }))
                    .child(div().flex_1().min_w_0().truncate().text_color(rush.text).child(t.title.clone()))
                    .child(div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(crate::models::task_status_label(&t.status)))
                    .into_any_element()
            })
            .collect();
        sections.push(section(
            "Session tasks",
            Some(
                ghost_button("build-open-board")
                    .xsmall()
                    .label("Open Board")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.app_state.update(cx, |s, cx| s.open_board_task(None, cx));
                    }))
                    .into_any_element(),
            ),
            if task_rows.is_empty() {
                muted("The team has not split this session into tasks yet.", rush)
            } else {
                v_flex().children(task_rows).into_any_element()
            },
            rush,
        ));

        // Project.
        if let Some(p) = project.clone() {
            let id = p.id.clone();
            let input = self.project_name.clone();
            sections.push(section(
                "Project",
                None,
                v_flex()
                    .gap_2()
                    .child(mono(p.path.clone(), rush))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().child(field_control(Input::new(&self.project_name))))
                            .child(
                                secondary_button("build-project-save")
                                    .small()
                                    .label("Rename project")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let name = input.read(cx).value().trim().to_owned();
                                        if !name.is_empty() {
                                            let id = id.clone();
                                            this.app_state.update(cx, |s, cx| s.build_rename_repo(id, name, cx));
                                        }
                                    })),
                            ),
                    )
                    .into_any_element(),
                rush,
            ));
        }

        // Delete.
        let delete = if let Some(reason) = force_delete {
            v_flex()
                .gap_2()
                .child(div().text_size(TYPE_SECONDARY).text_color(rush.text).child(reason))
                .child(
                    h_flex()
                        .gap_2()
                        .child(destructive_button("build-delete-force").small().label("Delete with unsaved work").disabled(busy).on_click(
                            cx.listener(|this, _, _, cx| this.app_state.update(cx, |s, cx| s.build_delete_session(true, cx))),
                        ))
                        .child(ghost_button("build-delete-keep").small().label("Keep session").on_click(
                            cx.listener(|this, _, _, cx| this.app_state.update(cx, |s, cx| s.build_cancel_force_delete(cx))),
                        )),
                )
                .into_any_element()
        } else if self.confirm_delete {
            v_flex()
                .gap_2()
                .child(div().text_size(TYPE_SECONDARY).text_color(rush.text_muted).child(
                    "Deleting brings the session branch into the project, then removes its worktree folder.",
                ))
                .child(
                    h_flex()
                        .gap_2()
                        .child(destructive_button("build-delete-confirm").small().label("Delete session").disabled(busy).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.confirm_delete = false;
                                this.app_state.update(cx, |s, cx| s.build_delete_session(false, cx));
                            }),
                        ))
                        .child(ghost_button("build-delete-cancel").small().label("Cancel").on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_delete = false;
                            cx.notify();
                        }))),
                )
                .into_any_element()
        } else {
            ghost_button("build-delete")
                .small()
                .label("Delete session…")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.confirm_delete = true;
                    cx.notify();
                }))
                .into_any_element()
        };
        sections.push(div().pt_2().child(delete).into_any_element());

        div()
            .id("build-overview")
            .size_full()
            .overflow_y_scrollbar()
            .child(v_flex().p_4().gap_5().children(sections))
            .into_any_element()
    }

    fn render_changes(&mut self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.app_state.read(cx).space_pages.build;
        let git = page.git.clone();
        let diff = page.diff.clone();
        let list = match git.ready().map(|g| &g.changes) {
            Some(BuildChangesStatus::Ready { files, .. }) if !files.is_empty() => {
                let rows = files.iter().map(|f| {
                    let path = f.path.clone();
                    let selected = self.open_change.as_deref() == Some(f.path.as_str());
                    change_row(&f.path, f.added, f.deleted, selected, rush)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_change = Some(path.clone());
                            let p = path.clone();
                            this.app_state.update(cx, |s, cx| s.build_open_diff(p, cx));
                            cx.notify();
                        }))
                        .into_any_element()
                });
                v_flex().p_2().children(rows).into_any_element()
            }
            Some(BuildChangesStatus::Ready { .. }) => pad(muted("No changes on the session branch yet.", rush)),
            Some(BuildChangesStatus::Unavailable { reason }) => pad(muted(git_unavailable_text(reason), rush)),
            None => pad(load_note(&git, rush)),
        };
        let viewer = self.open_change.as_ref().map(|_| match &diff {
            Load::Ready(d) if d.patch.trim().is_empty() => pad(muted("This file changed, but git shows no text diff (a binary file).", rush)),
            Load::Ready(d) => diff_view(&d.patch, d.truncated, rush),
            Load::Failed(err) => pad(error_text(err, rush)),
            _ => pad(muted("Loading the diff…", rush)),
        });
        v_flex()
            .size_full()
            .child(
                div()
                    .id("build-changes-list")
                    .flex_shrink_0()
                    .max_h(gpui::relative(if viewer.is_some() { 0.35 } else { 1.0 }))
                    .overflow_y_scrollbar()
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(list),
            )
            .when_some(viewer, |this, v| this.child(div().flex_1().min_h_0().child(v)))
            .into_any_element()
    }

    fn render_files(&mut self, rush: RushTheme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.app_state.read(cx).space_pages.build;
        let tree = page.tree.clone();
        let file = page.file.clone();
        let mode = self.files_mode;

        let switcher = h_flex()
            .h(px(36.0))
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(rush.hair)
            .child(mode_button("build-files-tree", "Files", mode == FilesMode::Tree, rush).on_click(cx.listener(|this, _, _, cx| {
                this.files_mode = FilesMode::Tree;
                cx.notify();
            })))
            .child(mode_button("build-files-docs", "Docs", mode == FilesMode::Docs, rush).on_click(cx.listener(|this, _, _, cx| {
                this.files_mode = FilesMode::Docs;
                cx.notify();
            })))
            .child(
                div().ml_auto().child(
                    icon_button("build-files-reload")
                        .xsmall()
                        .tooltip("Reload files")
                        .on_click(cx.listener(|this, _, _, cx| this.app_state.update(cx, |s, cx| s.build_load_tree(cx))))
                        .child(Icon::new(KitIcon::RotateCw).size(px(13.0))),
                ),
            );

        let list = match &tree {
            Load::Ready(t) => {
                let rows: Vec<AnyElement> = match mode {
                    FilesMode::Tree => tree_rows(&t.files, &self.open_folders)
                        .into_iter()
                        .map(|row| {
                            let path = row.path.clone();
                            let folder = row.folder;
                            let open = self.open_folders.contains(&row.path);
                            let selected = self.open_file.as_deref() == Some(row.path.as_str());
                            file_row(&row.path, &row.name, row.depth, Some((folder, open)), selected, rush)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if folder {
                                        if !this.open_folders.remove(&path) {
                                            this.open_folders.insert(path.clone());
                                        }
                                        cx.notify();
                                    } else {
                                        this.open_path(path.clone(), cx);
                                    }
                                }))
                                .into_any_element()
                        })
                        .collect(),
                    FilesMode::Docs => doc_files(&t.files)
                        .into_iter()
                        .map(|path| {
                            let selected = self.open_file.as_deref() == Some(path.as_str());
                            let p = path.clone();
                            file_row(&path, &path, 0, None, selected, rush)
                                .on_click(cx.listener(move |this, _, _, cx| this.open_path(p.clone(), cx)))
                                .into_any_element()
                        })
                        .collect(),
                };
                let truncated = t.truncated;
                v_flex()
                    .p_1()
                    .children(rows)
                    .when(truncated, |this| this.child(pad(muted("The project has more files than the list shows.", rush))))
                    .into_any_element()
            }
            Load::Failed(err) => pad(error_text(err, rush)),
            _ => pad(muted("Loading files…", rush)),
        };

        let viewer = self.open_file.clone().map(|path| match &file {
            Load::Ready(content) if content.path == path => self.file_view(content, rush, window, cx),
            Load::Failed(err) => pad(error_text(err, rush)),
            _ => pad(muted("Loading the file…", rush)),
        });

        v_flex()
            .size_full()
            .child(switcher)
            .child(
                div()
                    .id("build-files-list")
                    .flex_shrink_0()
                    .when(viewer.is_some(), |this| this.max_h(gpui::relative(0.35)))
                    .when(viewer.is_none(), |this| this.flex_1())
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(list),
            )
            .when_some(viewer, |this, v| this.child(div().flex_1().min_h_0().child(v)))
            .into_any_element()
    }

    fn open_path(&mut self, path: String, cx: &mut Context<Self>) {
        self.open_file = Some(path.clone());
        self.markdown_source = false;
        self.code_view = None;
        self.app_state.update(cx, |s, cx| s.build_open_file(path, cx));
        cx.notify();
    }

    fn file_view(&mut self, content: &BuildFileContent, rush: RushTheme, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let kind = file_kind(&content.path);
        let header = h_flex()
            .h(px(32.0))
            .px_3()
            .gap_2()
            .text_size(TYPE_MICRO)
            .text_color(rush.text_subtle)
            .child(div().flex_1().min_w_0().truncate().font_family(MONO_FONT_FAMILY).child(content.path.clone()))
            .child(size_text(content.size))
            .when(kind == FileKind::Markdown && !content.binary, |this| {
                let source = self.markdown_source;
                this.child(
                    ghost_button("build-md-source")
                        .xsmall()
                        .label(if source { "Rendered" } else { "Source" })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.markdown_source = !this.markdown_source;
                            this.code_view = None;
                            cx.notify();
                        })),
                )
            });
        let truncated = content
            .truncated
            .then(|| pad(muted("Showing the start of the file; the server reads at most 1 MB.", rush)));
        let body = if content.binary || content.content.is_none() {
            pad(muted(
                if kind == FileKind::Image {
                    "Images are not previewed on the desktop yet."
                } else {
                    "Binary file, not shown."
                },
                rush,
            ))
        } else if kind == FileKind::Markdown && !self.markdown_source {
            div()
                .id("build-md-view")
                .size_full()
                .overflow_y_scrollbar()
                .child(
                    div()
                        .p_4()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(TextView::markdown(SharedString::from(format!("build-file-md-{}", content.path)), content.content.clone().unwrap_or_default()).on_link_click(|href, _, _, cx| crate::views::links::open_message_link(href, cx))),
                )
                .into_any_element()
        } else {
            let text = content.content.clone().unwrap_or_default();
            let key = format!("{}:{}", content.path, text.len());
            let state = match &self.code_view {
                Some((k, state)) if *k == key => state.clone(),
                _ => {
                    let language = if content.size > 256 * 1024 { None } else { language_for(&content.path) };
                    let state = cx.new(|cx| {
                        let mut editor = EditorState::new(window, cx).line_number(true).searchable(true);
                        if let Some(lang) = language {
                            editor = editor.language(lang);
                        }
                        editor.default_value(text)
                    });
                    self.code_view = Some((key, state.clone()));
                    state
                }
            };
            div()
                .size_full()
                .bg(rush.sunken)
                .font_family(MONO_FONT_FAMILY)
                .text_size(TYPE_MICRO)
                .child(Editor::new(&state).readonly(true).bordered(false).appearance(false).h_full())
                .into_any_element()
        };
        v_flex()
            .size_full()
            .child(header)
            .children(truncated)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    fn render_processes(&mut self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let page = &self.app_state.read(cx).space_pages.build;
        let processes = page.processes.clone();
        let lines = page.log_lines.clone();
        let list = match &processes {
            Load::Ready(list) if list.is_empty() => pad(muted("The session's turns have started no background processes.", rush)),
            Load::Ready(list) => {
                let rows = list.iter().map(|p| {
                    let id = p.id.clone();
                    let stop_id = p.id.clone();
                    let selected = self.open_process.as_deref() == Some(p.id.as_str());
                    let running = p.state == "running";
                    h_flex()
                        .id(ElementId::Name(format!("build-proc-{}", p.id).into()))
                        .min_h(px(36.0))
                        .px_2()
                        .gap_2()
                        .rounded(RADIUS_MD)
                        .cursor_pointer()
                        .when(selected, |this| this.bg(rush.selection))
                        .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_process = Some(id.clone());
                            let id = id.clone();
                            this.app_state.update(cx, |s, cx| s.build_load_logs(id, true, cx));
                            cx.notify();
                        }))
                        .child(dot(if running { rush.accent } else { rush.border_strong }))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().text_size(TYPE_SECONDARY).text_color(rush.text).child(p.name.clone().unwrap_or_else(|| p.command.clone())))
                                .child(div().truncate().font_family(MONO_FONT_FAMILY).text_size(TYPE_MICRO).text_color(rush.text_subtle).child(p.command.clone())),
                        )
                        .child(div().text_size(TYPE_MICRO).text_color(rush.text_muted).child(process_state_label(p)))
                        .when(running, |this| {
                            this.child(
                                ghost_button(SharedString::from(format!("build-proc-stop-{}", p.id)))
                                    .xsmall()
                                    .label("Stop")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let id = stop_id.clone();
                                        this.app_state.update(cx, |s, cx| s.build_stop_process(id, cx));
                                    })),
                            )
                        })
                        .into_any_element()
                });
                v_flex().p_2().children(rows).into_any_element()
            }
            Load::Failed(err) => pad(error_text(err, rush)),
            _ => pad(muted("Loading processes…", rush)),
        };
        let output = self.open_process.as_ref().map(|_| {
            let rows = lines.iter().map(|line| {
                let segments = parse_ansi(&line.text);
                h_flex()
                    .items_start()
                    .gap_3()
                    .child(div().w(px(36.0)).flex_shrink_0().text_color(rush.text_subtle).child(line.seq.to_string()))
                    .child(
                        div().flex_1().min_w_0().flex().flex_wrap().children(segments.into_iter().map(|seg| {
                            let color = match seg.fg {
                                Some(c) => ansi_color(c, &rush),
                                None if line.stream == "stderr" => rush.danger,
                                None => rush.text,
                            };
                            div()
                                .text_color(color)
                                .when(seg.bold, |d| d.font_weight(FontWeight::MEDIUM))
                                .when(seg.dim, |d| d.text_color(rush.text_subtle))
                                .when(seg.italic, |d| d.italic())
                                .when(seg.underline, |d| d.underline())
                                .child(seg.text)
                        })),
                    )
                    .into_any_element()
            });
            div()
                .id("build-proc-output")
                .size_full()
                .bg(rush.sunken)
                .overflow_y_scrollbar()
                .child(
                    v_flex()
                        .p_3()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(TYPE_MICRO)
                        .children(rows)
                        .when(lines.is_empty(), |this| this.child(div().text_color(rush.text_subtle).child("No output yet."))),
                )
                .into_any_element()
        });
        v_flex()
            .size_full()
            .child(
                div()
                    .id("build-proc-list")
                    .flex_shrink_0()
                    .when(output.is_some(), |this| this.max_h(gpui::relative(0.35)))
                    .overflow_y_scrollbar()
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(list),
            )
            .when_some(output, |this, o| this.child(div().flex_1().min_h_0().child(o)))
            .into_any_element()
    }
}

#[allow(clippy::disallowed_methods)] // Terminal ANSI 24-bit RGB output color.
fn ansi_color(color: AnsiColor, rush: &RushTheme) -> Hsla {
    match color {
        AnsiColor::Basic(0) => rush.text_subtle,
        AnsiColor::Basic(1) => rush.danger,
        AnsiColor::Basic(2) => rush.success,
        AnsiColor::Basic(3) => rush.attention,
        AnsiColor::Basic(4) => rush.accent_text,
        AnsiColor::Basic(5) => rush.syntax_keyword,
        AnsiColor::Basic(6) => rush.series.teal,
        AnsiColor::Basic(_) => rush.text,
        AnsiColor::Rgb(r, g, b) => gpui::rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)).into(),
    }
}

fn duration_text(start: Option<&str>, end: Option<&str>) -> Option<String> {
    let start = chrono::DateTime::parse_from_rfc3339(start?).ok()?;
    let end = chrono::DateTime::parse_from_rfc3339(end?).ok()?;
    let secs = (end - start).num_seconds();
    if secs < 0 {
        return None;
    }
    Some(if secs >= 60 { format!("{}m {:02}s", secs / 60, secs % 60) } else { format!("{secs}s") })
}

fn section(title: &'static str, action: Option<AnyElement>, body: AnyElement, rush: RushTheme) -> AnyElement {
    v_flex()
        .gap_2()
        .child(
            h_flex()
                .h(px(20.0))
                .child(div().flex_1().text_size(TYPE_SECONDARY).font_weight(FontWeight::MEDIUM).text_color(rush.text).child(title))
                .children(action),
        )
        .child(body)
        .into_any_element()
}

fn muted(text: &str, rush: RushTheme) -> AnyElement {
    div().text_size(TYPE_SECONDARY).text_color(rush.text_muted).child(text.to_owned()).into_any_element()
}

fn error_text(text: &str, rush: RushTheme) -> AnyElement {
    div().text_size(TYPE_SECONDARY).text_color(rush.danger).child(text.to_owned()).into_any_element()
}

fn pad(child: AnyElement) -> AnyElement {
    div().p_3().child(child).into_any_element()
}

fn mono(text: String, rush: RushTheme) -> AnyElement {
    div().truncate().font_family(MONO_FONT_FAMILY).text_size(TYPE_MICRO).text_color(rush.text_muted).child(text).into_any_element()
}

fn dot(color: Hsla) -> AnyElement {
    div().size(px(7.0)).flex_shrink_0().rounded(RADIUS_PILL).bg(color).into_any_element()
}

fn load_note<T>(load: &Load<T>, rush: RushTheme) -> AnyElement {
    match load {
        Load::Failed(err) => error_text(err, rush),
        _ => muted("Reading git…", rush),
    }
}

fn fact_row(facts: &[(String, StatusTone)], rush: RushTheme) -> AnyElement {
    h_flex()
        .flex_wrap()
        .gap_1p5()
        .children(facts.iter().map(|(label, tone)| {
            h_flex()
                .h(px(22.0))
                .px_2()
                .gap_1p5()
                .rounded(RADIUS_MD)
                .bg(rush.fill)
                .text_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .children(tone_color(*tone, &rush).map(dot))
                .child(label.clone())
                .into_any_element()
        }))
        .into_any_element()
}

fn change_row(path: &str, added: Option<u32>, deleted: Option<u32>, selected: bool, rush: RushTheme) -> gpui::Stateful<gpui::Div> {
    let (dir, name) = path.rsplit_once('/').map_or(("", path), |(d, n)| (d, n));
    h_flex()
        .id(ElementId::Name(format!("build-change-{path}").into()))
        .h(px(28.0))
        .px_2()
        .gap_2()
        .rounded(RADIUS_SM)
        .text_size(TYPE_SECONDARY)
        .cursor_pointer()
        .when(selected, |this| this.bg(rush.selection))
        .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
        .child(Icon::new(KitIcon::FileText).size(px(14.0)).text_color(rush.icon))
        .child(div().flex_shrink_0().text_color(rush.text).child(name.to_owned()))
        .child(div().flex_1().min_w_0().truncate().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(dir.to_owned()))
        .child(match (added, deleted) {
            (Some(a), Some(d)) => h_flex()
                .gap_1p5()
                .font_family(MONO_FONT_FAMILY)
                .text_size(TYPE_MICRO)
                .child(div().text_color(rush.success).child(format!("+{a}")))
                .child(div().text_color(rush.danger).child(format!("−{d}")))
                .into_any_element(),
            _ => div().text_size(TYPE_MICRO).text_color(rush.text_subtle).child("binary").into_any_element(),
        })
}

fn file_row(path: &str, name: &str, depth: usize, folder: Option<(bool, bool)>, selected: bool, rush: RushTheme) -> gpui::Stateful<gpui::Div> {
    let icon: Icon = match folder {
        Some((true, true)) => Icon::new(KitIcon::FolderOpen),
        Some((true, false)) => Icon::new(KitIcon::Folder),
        _ => Icon::new(KitIcon::FileText),
    };
    h_flex()
        .id(ElementId::Name(format!("build-file-{path}").into()))
        .h(px(26.0))
        .pl(px(8.0 + depth as f32 * 14.0))
        .pr_2()
        .gap_1p5()
        .rounded(RADIUS_SM)
        .text_size(TYPE_SECONDARY)
        .cursor_pointer()
        .when(selected, |this| this.bg(rush.selection))
        .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
        .child(icon.size(px(14.0)).text_color(rush.icon))
        .child(div().flex_1().min_w_0().truncate().text_color(rush.text).child(name.to_owned()))
}

fn mode_button(id: &'static str, label: &'static str, selected: bool, rush: RushTheme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(26.0))
        .px_2p5()
        .flex()
        .items_center()
        .rounded(RADIUS_SM)
        .text_size(TYPE_SECONDARY)
        .cursor_pointer()
        .when(selected, |this| this.bg(rush.selection).text_color(rush.text))
        .when(!selected, |this| this.text_color(rush.text_muted).hover(|s| s.bg(rush.fill)))
        .child(label)
}

fn diff_view(patch: &str, truncated: bool, rush: RushTheme) -> AnyElement {
    let lines = parse_patch(patch);
    let rows = lines.into_iter().map(|line| {
        let (bg, fg) = match line.kind {
            DiffLineKind::Add => (Some(rush.success_surface), rush.text),
            DiffLineKind::Del => (Some(rush.danger_surface), rush.text),
            DiffLineKind::Hunk => (None, rush.text_subtle),
            DiffLineKind::Context => (None, rush.text_muted),
        };
        let num = |n: Option<u32>| div().w(px(32.0)).flex_shrink_0().text_color(rush.text_subtle).child(n.map(|n| n.to_string()).unwrap_or_default());
        h_flex()
            .px_2()
            .gap_2()
            .when_some(bg, |this, c| this.bg(c))
            .when(line.kind != DiffLineKind::Hunk, |this| this.child(num(line.old_line)).child(num(line.new_line)))
            .child(div().flex_1().min_w_0().text_color(fg).whitespace_nowrap().child(if line.text.is_empty() { " ".to_owned() } else { line.text }))
            .into_any_element()
    });
    div()
        .id("build-diff")
        .size_full()
        .bg(rush.sunken)
        .overflow_scrollbar()
        .child(
            v_flex()
                .py_2()
                .font_family(MONO_FONT_FAMILY)
                .text_size(TYPE_MICRO)
                .children(rows)
                .when(truncated, |this| this.child(div().p_2().text_color(rush.text_subtle).child("The diff is cut at 512 KB."))),
        )
        .into_any_element()
}
