//! Navigation and filters shared by the three Board views.
use super::*;
use crate::models::PurgedStats;
use chrono::{NaiveDate, Utc};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Board,
    List,
    Archived,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Range {
    Today,
    Last7,
    Last30,
    #[default]
    All,
}

impl Range {
    fn label(self) -> &'static str {
        match self {
            Self::Today => "Today",
            Self::Last7 => "Last 7 days",
            Self::Last30 => "Last 30 days",
            Self::All => "All time",
        }
    }

    pub(super) fn includes(self, task: &BotTask) -> bool {
        self == Self::All || self.includes_on(task, Utc::now().date_naive())
    }

    fn includes_on(self, task: &BotTask, today: NaiveDate) -> bool {
        let days = match self {
            Self::All => return true,
            Self::Today => 1,
            Self::Last7 => 7,
            Self::Last30 => 30,
        };
        chrono::DateTime::parse_from_rfc3339(&task.created_at)
            .map(|date| date.naive_utc().date())
            .or_else(|_| task.created_at.parse::<NaiveDate>())
            .is_ok_and(|date| (0..days).contains(&(today - date).num_days()))
    }

    fn purged(self, counts: PurgedStats) -> usize {
        match self {
            Self::Today => counts.today,
            Self::Last7 => counts.last7,
            Self::Last30 => counts.last30,
            Self::All => counts.all,
        }
    }
}

#[derive(Default)]
pub(super) struct Progress {
    counts: [usize; BOARD_COLUMNS.len()],
    archived: usize,
    pub total: usize,
}

impl Progress {
    pub fn new(tasks: &[BotTask], purged: PurgedStats, range: Range) -> Self {
        let mut result = Self::default();
        let today = Utc::now().date_naive();
        for task in tasks.iter().filter(|task| range.includes_on(task, today)) {
            if let Some(i) = BOARD_COLUMNS
                .iter()
                .position(|column| column.matches(task.board_stage()))
            {
                result.counts[i] += 1;
                result.archived += usize::from(task.archived_at.is_some());
            }
        }
        result.counts[3] += range.purged(purged);
        result.total = result.counts.iter().sum();
        result
    }

    pub fn active(&self) -> usize {
        self.total - self.counts[3]
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Choice {
    Status(&'static str),
    Priority(BoardPriority),
    Group(String),
    Space(String),
    Unassigned,
}
impl Choice {
    fn selected(&self, f: &BoardFilter) -> bool {
        match self {
            Self::Status(s) => f.status == Some(s),
            Self::Priority(p) => f.priority == Some(*p),
            Self::Group(id) => f.group.as_ref() == Some(id),
            Self::Space(id) => f.space.as_ref() == Some(id),
            Self::Unassigned => f.unassigned,
        }
    }
    fn toggle(&self, f: &mut BoardFilter) {
        let on = !self.selected(f);
        match self {
            Self::Status(s) => f.status = on.then_some(*s),
            Self::Priority(p) => f.priority = on.then_some(*p),
            Self::Group(id) => f.group = on.then(|| id.clone()),
            Self::Space(id) => f.space = on.then(|| id.clone()),
            Self::Unassigned => {
                f.scope = BoardScope::All;
                f.unassigned = on;
            }
        }
    }
}

impl BoardView {
    fn switch_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if page == Page::Archived {
            self.filter.status = None;
        }
        self.page = page;
        cx.notify();
    }
    pub(super) fn tabs(
        &self,
        progress: &Progress,
        ready: bool,
        padding: gpui::Pixels,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        h_flex()
            .flex_shrink_0()
            .px(padding)
            .gap_4()
            .border_b_1()
            .border_color(rush.hair)
            .children(
                [
                    (Page::Board, "Board", KitIcon::Columns3),
                    (Page::List, "List", KitIcon::List),
                    (Page::Archived, "Archived", KitIcon::Archive),
                ]
                .into_iter()
                .map(|(page, label, icon)| {
                    let active = self.page == page;
                    div()
                        .pb_1()
                        .border_b_2()
                        .border_color(if active {
                            rush.accent
                        } else {
                            gpui::transparent_black()
                        })
                        .child(
                            ghost_button(("board-tab", page as usize))
                                .icon(icon)
                                .label(if page == Page::Archived && ready {
                                    format!("Archived  {}", progress.archived)
                                } else {
                                    label.to_string()
                                })
                                .on_click(
                                    cx.listener(move |this, _, _, cx| this.switch_page(page, cx)),
                                ),
                        )
                }),
            )
            .child(div().flex_1())
            .child(self.range_picker(rush, cx))
            .into_any_element()
    }

    fn range_picker(&self, rush: RushTheme, cx: &Context<Self>) -> AnyElement {
        let board = cx.entity();
        let selected = self.range;
        ghost_button("board-created-range")
            .child(
                h_flex()
                    .gap_1p5()
                    .child(div().text_color(rush.text_muted).child("Created"))
                    .child(selected.label())
                    .child(Icon::new(IconName::ChevronDown).size(ICON_SM)),
            )
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                for range in [Range::Today, Range::Last7, Range::Last30, Range::All] {
                    let board = board.clone();
                    menu = menu.item(
                        PopupMenuItem::new(range.label())
                            .checked(range == selected)
                            .on_click(move |_, _, cx| {
                                board.update(cx, |this, cx| {
                                    this.range = range;
                                    cx.notify();
                                })
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    pub(super) fn progress_row(
        &self,
        progress: &Progress,
        padding: gpui::Pixels,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let colors = [
            rush.icon,
            rush.accent,
            rush.attention_fill,
            rush.success_fill,
        ];
        let mut bar = h_flex().w_full().gap(px(3.)).h(px(6.));
        let mut legend = h_flex().w_full().gap_1().flex_wrap().items_center();
        for (i, column) in BOARD_COLUMNS.iter().enumerate() {
            let status = column.statuses[0];
            let label = column.label;
            let n = progress.counts[i];
            let color = colors[i];
            if n > 0 {
                bar = bar.child(
                    div()
                        .h_full()
                        .rounded(theme::RADIUS_MARK)
                        .bg(color)
                        .flex_basis(px(0.))
                        .flex_grow(n as f32),
                );
            }
            let chosen = self.filter.status == Some(status);
            legend = legend.child(
                ghost_button(("board-stage", i))
                    .tooltip(if status == "completed" {
                        "Includes archived and deleted completions. Filter shows current cards."
                    } else {
                        "Filter by status"
                    })
                    .px_1p5()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .type_size(TYPE_MICRO)
                            .text_color(if chosen {
                                rush.accent_text
                            } else {
                                rush.text_muted
                            })
                            .child(div().size(px(8.)).rounded(RADIUS_PILL).bg(color))
                            .child(label)
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rush.text)
                                    .child(n.to_string()),
                            )
                            .when(chosen, |row| {
                                row.child(Icon::new(IconName::Close).size(ICON_SM))
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        Choice::Status(status).toggle(&mut this.filter);
                        cx.notify();
                    })),
            );
        }
        let pct = (progress.counts[3] * 100 + progress.total / 2) / progress.total.max(1);
        v_flex()
            .flex_shrink_0()
            .px(padding)
            .pt_3()
            .gap_1p5()
            .child(bar)
            .child(
                legend.child(div().flex_1()).child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(format!("{pct}% complete")),
                ),
            )
            .into_any_element()
    }
    fn filters_menu(&self, tasks: &[BotTask], cx: &Context<Self>) -> AnyElement {
        let mut groups = std::collections::BTreeMap::new();
        let mut spaces = std::collections::BTreeMap::new();
        for t in tasks {
            if let (Some(id), Some(name)) = (&t.origin_group_id, &t.group_name) {
                groups.insert((name, id), Choice::Group(id.clone()));
            }
            if let (Some(id), Some(name)) = (&t.space_id, &t.space_name) {
                spaces.insert((name, id), Choice::Space(id.clone()));
            }
        }
        let mut sections: Vec<(&str, Vec<(String, Choice)>)> = vec![];
        if self.page != Page::Archived {
            sections.push((
                "Status",
                BOARD_COLUMNS
                    .iter()
                    .map(|column| (column.label.to_string(), Choice::Status(column.statuses[0])))
                    .collect(),
            ));
        }
        sections.push((
            "Priority",
            [
                BoardPriority::Urgent,
                BoardPriority::High,
                BoardPriority::Medium,
                BoardPriority::Low,
            ]
            .into_iter()
            .map(|p| (p.label().to_owned(), Choice::Priority(p)))
            .collect(),
        ));
        for (label, options) in [("Group", groups), ("Space", spaces)] {
            if !options.is_empty() {
                sections.push((
                    label,
                    options
                        .into_iter()
                        .map(|((name, _), v)| (name.clone(), v))
                        .collect(),
                ));
            }
        }
        let filter = self.filter.clone();
        let n = [
            filter.status.is_some(),
            filter.group.is_some(),
            filter.space.is_some(),
            filter.priority.is_some(),
            filter.unassigned,
        ]
        .into_iter()
        .filter(|v| *v)
        .count();
        let board = cx.entity();
        theme::secondary_button("board-filters")
            .icon(KitIcon::ListFilter)
            .label(if n == 0 {
                "Filters".into()
            } else {
                format!("Filters ({n})")
            })
            .dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, window, cx| {
                for (label, options) in &sections {
                    let options = options.clone();
                    let board = board.clone();
                    let filter = filter.clone();
                    menu = menu.submenu(*label, window, cx, move |mut sub, _, _| {
                        for (name, choice) in &options {
                            let selected = choice.selected(&filter);
                            let board = board.clone();
                            let choice = choice.clone();
                            sub = sub.item(
                                PopupMenuItem::new(name.clone()).checked(selected).on_click(
                                    move |_, _, cx| {
                                        board.update(cx, |this, cx| {
                                            choice.toggle(&mut this.filter);
                                            cx.notify()
                                        });
                                    },
                                ),
                            );
                        }
                        sub
                    });
                }
                let board = board.clone();
                menu.item(
                    PopupMenuItem::new("Unassigned")
                        .checked(filter.unassigned)
                        .on_click(move |_, _, cx| {
                            board.update(cx, |this, cx| {
                                Choice::Unassigned.toggle(&mut this.filter);
                                cx.notify();
                            })
                        }),
                )
            })
            .into_any_element()
    }
    pub(super) fn toolbar(
        &self,
        tasks: &[BotTask],
        picker: AnyElement,
        padding: gpui::Pixels,
        available: gpui::Pixels,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rush = *cx.rush_theme();
        let mut row =
            h_flex()
                .px(padding)
                .pt_2()
                .pb_2()
                .items_center()
                .gap_2()
                .flex_wrap()
                .flex_shrink_0()
                .child(
                    div()
                        .w(px(SEARCH_WIDTH).min(available * 0.30))
                        .child(field_control_sm(Input::new(&self.search)).cleanable(true)),
                )
                .child(self.filters_menu(tasks, cx))
                .child(picker)
                .when(self.filter.is_active(), |row| {
                    row.child(ghost_button("board-reset").label("Clear").on_click(
                        cx.listener(|this, _, window, cx| this.clear_filters(window, cx)),
                    ))
                })
                .child(div().flex_1());
        if self.page == Page::List {
            row = row.child(self.list_group_picker(rush, cx));
        } else if available >= px(690.) {
            let agents = &self.app_state.read(cx).agents;
            for agent in agents.iter().take(6) {
                let id = agent.id.clone();
                let selected = self.filter.scope.has_bot(&id);
                let label = board_agent_name(&id, agents);
                row = row.child(
                    div()
                        .id(SharedString::from(format!("board-assignee-{id}")))
                        .size(px(28.))
                        .rounded(RADIUS_PILL)
                        .border_1()
                        .border_color(if selected {
                            rush.accent
                        } else {
                            gpui::transparent_black()
                        })
                        .cursor_pointer()
                        .tab_index(0)
                        .focus_visible(|s| s.border_color(rush.accent))
                        .hover(|s| s.bg(rush.fill))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(avatar(&id, agents, 23., cx))
                        .tooltip(move |window, cx| {
                            gpui_component::tooltip::Tooltip::new(label.clone()).build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.filter.unassigned = false;
                            this.filter.scope = this.filter.scope.toggle_bot(&id);
                            cx.notify()
                        })),
                );
            }
        }
        row.into_any_element()
    }
    pub(super) fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter = BoardFilter::default();
        self.search
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.columns_scroll.set_offset(Default::default());
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_counts_include_archived_and_deleted_without_inflating_archive() {
        let mut tasks =
            ["todo", "in_progress", "needs_you", "completed", "completed"].map(|status| BotTask {
                status: status.into(),
                ..Default::default()
            });
        tasks[4].archived_at = Some("2026-03-01".into());
        let purged = PurgedStats {
            all: 7,
            today: 1,
            ..Default::default()
        };
        let progress = Progress::new(&tasks, purged, Range::All);
        assert_eq!(progress.counts, [1, 1, 1, 9]);
        assert_eq!(progress.archived, 1);
        assert_eq!(progress.active(), 3);
        assert_eq!(progress.total, 12);
        assert_eq!(Progress::new(&tasks, purged, Range::Today).total, 1);
    }

    #[test]
    fn range_uses_inclusive_utc_creation_dates() {
        let today = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let includes = |range: Range, created: &str| {
            range.includes_on(
                &BotTask {
                    created_at: created.into(),
                    completed_at: Some("2026-03-01T00:00:00Z".into()),
                    ..Default::default()
                },
                today,
            )
        };
        assert!(includes(Range::Today, "2026-03-02T05:00:00+09:00"));
        assert!(!includes(Range::Today, "2026-03-01T05:00:00+09:00"));
        assert!(includes(Range::Last7, "2026-02-23"));
        assert!(!includes(Range::Last7, "2026-02-22"));
        assert!(includes(Range::Last30, "2026-01-31"));
        assert!(!includes(Range::Last30, "2026-01-30"));
        assert!(!includes(Range::Last30, "2026-03-02"));
    }

    #[test]
    fn filters_combine_with_short_id_search_and_clear_independently() {
        let task = BotTask {
            id: "12345678-aabb-ccdd".into(),
            status: "in_progress".into(),
            priority: "high".into(),
            origin_group_id: Some("g".into()),
            space_id: Some("s".into()),
            ..Default::default()
        };
        let mut filter = BoardFilter {
            search: "rd-12345678".into(),
            scope: BoardScope::bot("main"),
            ..Default::default()
        };
        assert!(!filter.matches(&task));
        for option in [
            Choice::Unassigned,
            Choice::Status("in_progress"),
            Choice::Group("g".into()),
            Choice::Space("s".into()),
            Choice::Priority(BoardPriority::High),
        ] {
            option.toggle(&mut filter);
            assert!(filter.matches(&task));
        }
        Choice::Group("other".into()).toggle(&mut filter);
        assert!(!filter.matches(&task));
        Choice::Group("other".into()).toggle(&mut filter);
        assert!(filter.matches(&task));
        assert!(filter.unassigned);
        assert_eq!(filter.status, Some("in_progress"));
        assert_eq!(filter.space.as_deref(), Some("s"));
    }
}
