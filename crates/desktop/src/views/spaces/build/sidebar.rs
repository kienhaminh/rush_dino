//! The Build sidebar: Need You / Running, New session, Search, View, Pinned and the Projects tree
//! or the Latest list (docs/features/desktop-app.md, the Build paragraph).

use gpui::{
    Anchor, AnyElement, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, Sizable as _, h_flex,
    input::Input,
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::{BuildSpaceView, SIDEBAR_WIDTH, SidebarView};
use crate::models::space_build::{
    BuildRepo, BuildSession, PinnedItem, StatusTone, filter_tree, latest_sessions, pinned_items,
    project_tree, session_matches, sidebar_counts, status_tone,
};
use crate::shell::{PAGE_HEADER_HEIGHT, clear_lights, window_drag};
use crate::theme::{RADIUS_MD, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY, icon_button};

pub(crate) use crate::views::spaces::mission_feed::tone_color;

pub(crate) fn status_dot(tone: StatusTone, rush: &RushTheme) -> Option<AnyElement> {
    tone_color(tone, rush).map(|color| {
        div()
            .size(px(7.0))
            .flex_shrink_0()
            .rounded(RADIUS_PILL)
            .bg(color)
            .into_any_element()
    })
}

impl BuildSpaceView {
    pub(crate) fn render_sidebar(&mut self, rush: RushTheme, window: &gpui::Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.app_state.read(cx);
        let page = &state.space_pages.build;
        let (need_you, running) = sidebar_counts(&page.sessions);
        let query = self.search.read(cx).value().to_string();
        let open_session = page.open_session_id().map(str::to_owned);
        let open_project = page.open_project_id();
        let pinned = pinned_items(&page.repos, &page.sessions);
        let repos = page.repos.clone();
        let sessions = page.sessions.clone();
        let error = page.error.clone();
        let loaded = page.loaded;

        let count = |n: usize, label: &'static str| {
            h_flex()
                .min_w_0()
                .gap_1()
                .child(div().flex_shrink_0().text_color(rush.text).child(n.to_string()))
                .child(div().min_w_0().truncate().text_color(rush.text_muted).child(label))
        };
        let view_kind = self.sidebar_view;
        let this = cx.entity();
        let header = window_drag(div().id("build-side-header"))
            .h(PAGE_HEADER_HEIGHT)
            .flex_shrink_0()
            .pl(clear_lights(px(16.0), crate::shell::rail::RAIL_WIDTH, window))
            .pr(px(8.0))
            .flex()
            .items_center()
            .gap_1p5()
            .text_size(TYPE_SECONDARY)
            // The counts give way (ellipsis) so the three buttons always fit.
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap_2()
                    .when(loaded && error.is_none(), |this| {
                        this.child(count(need_you, "Need You")).child(count(running, "Running"))
                    }),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .child(
                        icon_button("build-new-thread")
                            .xsmall()
                            .tooltip("New session")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.app_state.update(cx, |s, cx| s.build_start_new(None, cx));
                                this.composer.update(cx, |c, cx| c.focus(window, cx));
                            }))
                            .child(Icon::new(IconName::Plus).size(px(15.0))),
                    )
                    .child(
                        icon_button("build-search")
                            .xsmall()
                            .tooltip("Search")
                            .on_click(cx.listener(|this, _, window, cx| {
                                if this.search_open {
                                    this.close_search(window, cx);
                                } else {
                                    this.search_open = true;
                                    this.search.update(cx, |s, cx| s.focus(window, cx));
                                }
                                cx.notify();
                            }))
                            .child(Icon::new(IconName::Search).size(px(15.0))),
                    )
                    .child(
                        icon_button("build-view")
                            .xsmall()
                            .tooltip("View")
                            .child(Icon::new(KitIcon::ListFilter).size(px(15.0)))
                            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                                let pick = |kind: SidebarView| {
                                    let this = this.clone();
                                    move |_: &gpui::ClickEvent, _: &mut gpui::Window, cx: &mut gpui::App| {
                                        this.update(cx, |view, cx| {
                                            view.sidebar_view = kind;
                                            cx.notify();
                                        });
                                    }
                                };
                                menu.min_w(px(160.0))
                                    .item(
                                        PopupMenuItem::new("Projects")
                                            .checked(view_kind == SidebarView::Projects)
                                            .on_click(pick(SidebarView::Projects)),
                                    )
                                    .item(
                                        PopupMenuItem::new("Latest")
                                            .checked(view_kind == SidebarView::Latest)
                                            .on_click(pick(SidebarView::Latest)),
                                    )
                            }),
                    ),
            );

        let pinned_rows: Vec<AnyElement> = pinned
            .into_iter()
            .filter(|item| match item {
                PinnedItem::Project(r) => r.name.to_lowercase().contains(&query.trim().to_lowercase()),
                PinnedItem::Session(s) => session_matches(s, &query),
            })
            .map(|item| match item {
                PinnedItem::Project(repo) => self.project_row(&repo, false, true, "pinned", rush, cx),
                PinnedItem::Session(session) => {
                    let selected = open_session.as_deref() == Some(session.id.as_str());
                    self.session_row(&session, selected, None, "pinned", rush, cx)
                }
            })
            .collect();

        let mut list: Vec<AnyElement> = Vec::new();
        match view_kind {
            SidebarView::Projects => {
                for group in filter_tree(project_tree(&repos, &sessions), &query) {
                    let key = group.repo.as_ref().map_or("none".to_owned(), |r| r.id.clone());
                    let default_open = open_project.as_deref() == Some(key.as_str());
                    let expanded = default_open != self.toggled_projects.contains(&key)
                        || !query.trim().is_empty();
                    let header = match &group.repo {
                        Some(repo) => self.project_row(repo, expanded, false, "tree", rush, cx),
                        None => self.no_project_row(expanded, rush, cx),
                    };
                    list.push(header);
                    if expanded {
                        let rows: Vec<AnyElement> = group
                            .sessions
                            .iter()
                            .map(|s| {
                                let selected = open_session.as_deref() == Some(s.id.as_str());
                                self.session_row(s, selected, None, "tree", rush, cx)
                            })
                            .collect();
                        list.push(
                            v_flex()
                                .relative()
                                .pl(px(18.0))
                                .gap_px()
                                .child(
                                    div()
                                        .absolute()
                                        .left(px(11.0))
                                        .top(px(4.0))
                                        .bottom(px(4.0))
                                        .w(px(1.0))
                                        .bg(rush.hair),
                                )
                                .children(rows)
                                .into_any_element(),
                        );
                    }
                }
                if repos.is_empty() && sessions.is_empty() && error.is_none() {
                    list.push(
                        div()
                            .px_2()
                            .py_1()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .child(if loaded { "Add a project folder with New session." } else { "Loading projects…" })
                            .into_any_element(),
                    );
                }
            }
            SidebarView::Latest => {
                for s in latest_sessions(&sessions).iter().filter(|s| session_matches(s, &query)) {
                    let selected = open_session.as_deref() == Some(s.id.as_str());
                    let project = s
                        .repo_id
                        .as_ref()
                        .and_then(|id| repos.iter().find(|r| &r.id == id))
                        .map(|r| r.name.clone())
                        .or_else(|| s.project_name.clone());
                    list.push(self.session_row(s, selected, project, "latest", rush, cx));
                }
            }
        }

        v_flex()
            .id("build-sidebar")
            .w(px(SIDEBAR_WIDTH))
            .h_full()
            .flex_shrink_0()
            .border_r_1()
            .border_color(rush.hair)
            .child(header)
            .when(self.search_open, |this| {
                this.child(
                    div().px(px(12.0)).pb_2().child(
                        Input::new(&self.search)
                            .small()
                            .cleanable(true)
                            .prefix(Icon::new(IconName::Search).small().text_color(rush.icon)),
                    ),
                )
            })
            .child(
                v_flex()
                    .id("build-sidebar-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .px(px(8.0))
                    .pb_3()
                    .gap_px()
                    .when_some(error, |this, err| {
                        this.child(
                            div()
                                .px_2()
                                .py_1()
                                .text_size(TYPE_SECONDARY)
                                .text_color(rush.danger)
                                .child(err),
                        )
                    })
                    .when(!pinned_rows.is_empty(), |this| {
                        this.child(group_label("Pinned", rush)).children(pinned_rows)
                    })
                    .when(view_kind == SidebarView::Projects, |this| {
                        this.child(group_label("Projects", rush))
                    })
                    .when(view_kind == SidebarView::Latest, |this| {
                        this.child(group_label("Latest", rush))
                    })
                    .children(list),
            )
            .into_any_element()
    }

    fn project_row(
        &self,
        repo: &BuildRepo,
        expanded: bool,
        pinned_list: bool,
        scope: &'static str,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = repo.id.clone();
        let pinned = repo.pinned_at.is_some();
        let group = SharedString::from(format!("build-project-{scope}-{id}"));
        let toggle_id = id.clone();
        let row = h_flex()
            .id(ElementId::Name(format!("build-project-{scope}-{id}").into()))
            .group(group.clone())
            .h(px(30.0))
            .pl_1()
            .pr_1()
            .gap_1p5()
            .rounded(RADIUS_MD)
            .text_size(TYPE_SECONDARY)
            .hover(|s| s.bg(rush.fill))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if pinned_list {
                    this.app_state.update(cx, |s, cx| s.build_start_new(Some(toggle_id.clone()), cx));
                } else if !this.toggled_projects.remove(&toggle_id) {
                    this.toggled_projects.insert(toggle_id.clone());
                }
                cx.notify();
            }))
            .when(!pinned_list, |this| {
                this.child(
                    Icon::new(if expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                        .size(px(13.0))
                        .text_color(rush.text_subtle),
                )
            })
            .child(
                Icon::new(if expanded { KitIcon::FolderOpen } else { KitIcon::Folder })
                    .size(px(15.0))
                    .text_color(rush.icon),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rush.text)
                    .font_weight(FontWeight::MEDIUM)
                    .child(repo.name.clone()),
            )
            .child(self.pin_button(true, &id, pinned, scope, group, rush, cx));
        row.into_any_element()
    }

    fn no_project_row(&self, expanded: bool, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .id("build-project-none")
            .h(px(30.0))
            .pl_1()
            .gap_1p5()
            .rounded(RADIUS_MD)
            .text_size(TYPE_SECONDARY)
            .hover(|s| s.bg(rush.fill))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                if !this.toggled_projects.remove("none") {
                    this.toggled_projects.insert("none".to_owned());
                }
                cx.notify();
            }))
            .child(
                Icon::new(if expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                    .size(px(13.0))
                    .text_color(rush.text_subtle),
            )
            .child(Icon::new(KitIcon::Folder).size(px(15.0)).text_color(rush.icon))
            .child(div().text_color(rush.text_muted).child("No project"))
            .into_any_element()
    }

    pub(crate) fn session_row(
        &self,
        session: &BuildSession,
        selected: bool,
        project: Option<String>,
        scope: &'static str,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = session.id.clone();
        let pinned = session.pinned_at.is_some();
        let group = SharedString::from(format!("build-session-{scope}-{id}"));
        let open_id = id.clone();
        h_flex()
            .id(ElementId::Name(format!("build-session-{scope}-{id}").into()))
            .group(group.clone())
            .min_h(px(30.0))
            .px_2()
            .py_1()
            .gap_2()
            .rounded(RADIUS_MD)
            .text_size(TYPE_SECONDARY)
            .cursor_pointer()
            .when(selected, |this| this.bg(rush.selection))
            .when(!selected, |this| this.hover(|s| s.bg(rush.fill)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.app_state.update(cx, |s, cx| s.build_select_session(&open_id, cx));
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().text_color(rush.text).child(session.title.clone()))
                    .when_some(project, |this, p| {
                        this.child(div().truncate().text_size(TYPE_MICRO).text_color(rush.text_subtle).child(p))
                    }),
            )
            .children(status_dot(status_tone(&session.status), &rush))
            .child(self.pin_button(false, &id, pinned, scope, group, rush, cx))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn pin_button(
        &self,
        project: bool,
        id: &str,
        pinned: bool,
        scope: &'static str,
        group: SharedString,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kind = if project { "project" } else { "session" };
        let target = id.to_owned();
        div()
            .invisible()
            .group_hover(group, |s| s.visible())
            .child(
                icon_button(SharedString::from(format!("build-pin-{kind}-{scope}-{id}")))
                    .xsmall()
                    .tooltip(if pinned { "Unpin" } else { "Pin" })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let target = target.clone();
                        this.app_state.update(cx, |s, cx| s.build_pin(project, target, !pinned, cx));
                    }))
                    .child(
                        Icon::new(if pinned { KitIcon::PinOff } else { KitIcon::Pin })
                            .size(px(13.0))
                            .text_color(rush.icon),
                    ),
            )
            .into_any_element()
    }
}

fn group_label(text: &'static str, rush: RushTheme) -> AnyElement {
    div()
        .h(px(28.0))
        .mt_2()
        .px_2()
        .flex()
        .items_center()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_subtle)
        .child(text)
        .into_any_element()
}
