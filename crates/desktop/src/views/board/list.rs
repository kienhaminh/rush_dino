//! Board list and archive share a sortable table. Only the active list groups tasks.
use super::*;
use std::cmp::Ordering;

#[derive(Default)]
pub(super) struct ListState {
    sort: Column,
    ascending: bool,
    group: Group,
    horizontal: gpui::ScrollHandle,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Group {
    #[default]
    None,
    Status,
    Assignee,
    Priority,
}

impl Group {
    fn column(self) -> Option<Column> {
        match self {
            Self::None => None,
            Self::Status => Some(Column::Status),
            Self::Assignee => Some(Column::Assignee),
            Self::Priority => Some(Column::Priority),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Status => "Status",
            Self::Assignee => "Assignee",
            Self::Priority => "Priority",
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Column {
    #[default]
    Id,
    Title,
    Status,
    Assignee,
    Priority,
    Date,
    Comments,
}

impl Column {
    fn cell(self) -> gpui::Div {
        let width = match self {
            Self::Id => 100.,
            Self::Title => return h_flex().flex_1().min_w_0().px_1(),
            Self::Status => 112.,
            Self::Assignee => 148.,
            Self::Priority => 96.,
            Self::Date => 82.,
            Self::Comments => 94.,
        };
        h_flex().w(px(width)).flex_shrink_0().gap_1p5().px_1()
    }
}

struct Row<'a> {
    task: &'a BotTask,
    key: String,
    assignee: String,
    priority: BoardPriority,
    date: Option<chrono::DateTime<chrono::Local>>,
}

impl<'a> Row<'a> {
    fn new(task: &'a BotTask, agents: &[AgentSummary], archived: bool) -> Self {
        let raw = if archived {
            Some(task.completed_at.as_deref().unwrap_or(&task.updated_at))
        } else {
            task.active_wait().and_then(|wait| wait.due_at.as_deref())
        };
        Self {
            task,
            key: task_key(task),
            assignee: board_assignee(task)
                .map(|id| board_agent_name(id, agents))
                .unwrap_or_else(|| "Unassigned".into()),
            priority: BoardPriority::parse(&task.priority),
            date: raw
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s.trim()).ok())
                .map(|d| d.with_timezone(&chrono::Local)),
        }
    }

    fn status(&self) -> &'static str {
        task_status_detail_label(self.task.board_stage())
    }

    fn group_label(&self, group: Group) -> &str {
        match group {
            Group::None => "",
            Group::Status => self.status(),
            Group::Priority => self.priority.label(),
            Group::Assignee => &self.assignee,
        }
    }

    fn compare_group(&self, other: &Self, group: Group) -> Ordering {
        match group {
            Group::None => Ordering::Equal,
            Group::Status => {
                let rank = |row: &Self| {
                    BOARD_COLUMNS
                        .iter()
                        .position(|column| column.matches(row.task.board_stage()))
                };
                rank(self).cmp(&rank(other))
            }
            Group::Priority => (self.priority as u8).cmp(&(other.priority as u8)),
            Group::Assignee => self
                .assignee
                .cmp(&other.assignee)
                .then_with(|| board_assignee(self.task).cmp(&board_assignee(other.task))),
        }
    }

    fn compare(&self, other: &Self, sort: Column, ascending: bool) -> Ordering {
        let order = match sort {
            Column::Id => self.key.cmp(&other.key),
            Column::Title => self
                .task
                .title
                .to_lowercase()
                .cmp(&other.task.title.to_lowercase()),
            Column::Status => self.compare_group(other, Group::Status),
            Column::Assignee => self.compare_group(other, Group::Assignee),
            Column::Priority => self.compare_group(other, Group::Priority),
            Column::Date => match (&self.date, &other.date) {
                (Some(a), Some(b)) => a.cmp(b),
                // Undated work stays below dated work in both directions.
                _ => return self.date.is_none().cmp(&other.date.is_none()),
            },
            Column::Comments => self.task.comment_count.cmp(&other.task.comment_count),
        };
        if ascending { order } else { order.reverse() }
    }
}

impl ListState {
    pub(super) fn archive() -> Self {
        Self {
            sort: Column::Date,
            ..Self::default()
        }
    }

    fn compare_rows(&self, a: &Row<'_>, b: &Row<'_>, group: Group) -> Ordering {
        // Sorting the grouped column reverses whole groups, not individual rows.
        if group.column() == Some(self.sort) {
            return a.compare(b, self.sort, self.ascending);
        }
        a.compare_group(b, group)
            .then_with(|| a.compare(b, self.sort, self.ascending))
    }
}

impl BoardView {
    pub(super) fn list_group_picker(&self, rush: RushTheme, cx: &Context<Self>) -> AnyElement {
        let board = cx.entity();
        let selected = self.list.group;
        ghost_button("board-group")
            .child(
                h_flex()
                    .gap_1p5()
                    .child(div().text_color(rush.text_muted).child("Group by"))
                    .child(selected.label())
                    .child(Icon::new(IconName::ChevronDown).size(ICON_SM)),
            )
            .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                for group in [Group::None, Group::Status, Group::Assignee, Group::Priority] {
                    let board = board.clone();
                    menu = menu.item(
                        PopupMenuItem::new(group.label())
                            .checked(group == selected)
                            .on_click(move |_, _, cx| {
                                board.update(cx, |this, cx| {
                                    this.list.group = group;
                                    cx.notify();
                                })
                            }),
                    );
                }
                menu
            })
            .into_any_element()
    }

    pub(super) fn render_list(
        &self,
        tasks: Vec<&BotTask>,
        agents: &[AgentSummary],
        archived: bool,
        padding: gpui::Pixels,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if tasks.is_empty() {
            let (title, detail) = if self.filter.is_active() {
                (
                    "No matching tasks",
                    "Try a different search or clear the filters.",
                )
            } else if archived {
                (
                    "No archived tasks",
                    "Tasks appear here after their archive date.",
                )
            } else {
                (
                    "No tasks",
                    "Ask a bot in chat to track a task on the board.",
                )
            };
            return theme::notice(title, detail, None, &rush)
                .p(padding)
                .into_any_element();
        }
        let list = if archived { &self.archive } else { &self.list };
        let group = list.group;
        let mut rows: Vec<_> = tasks
            .into_iter()
            .map(|t| Row::new(t, agents, archived))
            .collect();
        rows.sort_by(|a, b| list.compare_rows(a, b, group));
        let mut body = v_flex().w_full().pb(padding);
        for chunk in rows.chunk_by(|a, b| a.compare_group(b, group).is_eq()) {
            if group != Group::None {
                body = body.child(
                    h_flex()
                        .gap_2()
                        .px_2()
                        .pt_3()
                        .pb_1()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .when(group == Group::Status, |s| {
                            s.child(theme::status_dot(
                                status_colors(chunk[0].task.board_stage(), rush).2,
                                &rush,
                            ))
                        })
                        .child(chunk[0].group_label(group).to_owned())
                        .child(
                            div()
                                .text_color(rush.text_muted)
                                .child(chunk.len().to_string()),
                        ),
                );
            }
            for row in chunk {
                body = body.child(self.list_row(row, agents, rush, cx));
            }
        }

        // Keep the header above the vertically scrolling rows, moving both together sideways.
        div()
            .id("board-table")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_x_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(&list.horizontal)
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::horizontal(&list.horizontal)
                        .id("board-table-horizontal")
                        .mode(ScrollbarMode::Always)
                        .viewport_from_layout(),
                ),
            )
            .child(
                v_flex()
                    .h_full()
                    .w_full()
                    .min_w(px(832.) + padding * 2.)
                    // Rows are inset, so the first column starts where the page's title does.
                    .px(padding - px(4.))
                    .pb_2()
                    .child(self.list_header(archived, rush, cx))
                    .child(
                        div()
                            .id(if archived {
                                "archived-rows"
                            } else {
                                "active-rows"
                            })
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .child(body),
                    ),
            )
            .into_any_element()
    }

    fn list_header(&self, archived: bool, rush: RushTheme, cx: &Context<Self>) -> AnyElement {
        let columns = [
            (Column::Id, "ID"),
            (Column::Title, "Task"),
            (Column::Status, "Status"),
            (Column::Assignee, "Assignee"),
            (Column::Priority, "Priority"),
            (Column::Date, if archived { "Closed" } else { "Due" }),
            (Column::Comments, "Comments"),
        ];
        h_flex()
            .w_full()
            .flex_shrink_0()
            .px_1()
            .py_1()
            .border_b_1()
            .border_color(rush.hair)
            .children(columns.into_iter().map(|(column, label)| {
                let list = if archived { &self.archive } else { &self.list };
                let selected = list.sort == column;
                column
                    .cell()
                    .id(("board-sort", column as usize))
                    .h(px(26.))
                    .type_size(TYPE_MICRO)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if selected { rush.text } else { rush.text_muted })
                    .rounded(RADIUS_SM)
                    .cursor_pointer()
                    .keyboard_stop_on(&self.focus_handle)
                    .focus_visible(move |s| s.bg(rush.accent_surface).text_color(rush.accent_text))
                    .smooth()
                    .hover_bg(rush.fill)
                    .active_bg(rush.selection)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let list = if archived {
                            &mut this.archive
                        } else {
                            &mut this.list
                        };
                        list.ascending = list.sort != column || !list.ascending;
                        list.sort = column;
                        cx.notify();
                    }))
                    .child(label)
                    .when(selected, |s| {
                        s.child(if list.ascending { " ↑" } else { " ↓" })
                    })
            }))
            .into_any_element()
    }

    fn list_row(
        &self,
        row: &Row<'_>,
        agents: &[AgentSummary],
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let task = row.task;
        let id = task.id.clone();
        let (_, ink, icon) = priority_style(row.priority, rush);
        let date = row
            .date
            .map(|d| d.format("%b %-d").to_string())
            .unwrap_or_else(|| "—".into());
        h_flex()
            .id(SharedString::from(format!("board-row-{id}")))
            .w_full()
            .h(px(38.))
            .flex_shrink_0()
            .px_1()
            .rounded(RADIUS_SM)
            .cursor_pointer()
            .keyboard_stop_on(&self.focus_handle)
            .focus_visible(move |s| s.bg(rush.accent_surface).text_color(rush.accent_text))
            .type_size(TYPE_SECONDARY)
            .text_color(rush.text_muted)
            .smooth()
            .hover_bg(rush.fill)
            .active_bg(rush.selection)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.app_state
                    .update(cx, |s, cx| s.open_board_task(Some(id.clone()), cx));
            }))
            .child(
                Column::Id
                    .cell()
                    .child(div().truncate().child(row.key.clone())),
            )
            .child(
                Column::Title.cell().child(
                    div()
                        .truncate()
                        .text_color(rush.text)
                        .font_weight(FontWeight::MEDIUM)
                        .child(task.title.clone()),
                ),
            )
            .child(
                Column::Status
                    .cell()
                    .child(theme::status_dot(
                        status_colors(task.board_stage(), rush).2,
                        &rush,
                    ))
                    .child(row.status()),
            )
            .child(
                Column::Assignee
                    .cell()
                    .when_some(board_assignee(task), |s, id| {
                        s.child(avatar(id, agents, 20., cx))
                    })
                    .child(div().truncate().child(row.assignee.clone())),
            )
            .child(
                Column::Priority
                    .cell()
                    .child(Icon::new(icon).size(ICON_SM).text_color(ink))
                    .child(row.priority.label()),
            )
            .child(Column::Date.cell().child(date))
            .child(
                Column::Comments
                    .cell()
                    .child(task.comment_count.to_string()),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_groups_sort_as_units_and_comments_sort_inside_them() {
        let task = |status: &str, comment_count| BotTask {
            status: status.into(),
            comment_count,
            ..Default::default()
        };
        let tasks = [
            task("needs_you", 7),
            task("in_progress", 2),
            task("in_progress", 12),
        ];
        let mut rows = tasks.each_ref().map(|t| Row::new(t, &[], false));
        let mut list = ListState {
            sort: Column::Comments,
            ..Default::default()
        };
        rows.sort_by(|a, b| list.compare_rows(a, b, Group::Status));
        assert_eq!(rows.each_ref().map(|r| r.task.comment_count), [12, 2, 7]);
        list.sort = Column::Status;
        rows.sort_by(|a, b| list.compare_rows(a, b, Group::Status));
        assert_eq!(
            rows.each_ref().map(|r| r.status()),
            ["Needs you", "In progress", "In progress"]
        );
    }

    #[test]
    fn archive_sorts_by_completion_instant_with_missing_dates_last() {
        let task = BotTask {
            completed_at: Some("2026-01-01T12:00:00+09:00".into()),
            updated_at: "2026-01-02T00:00:00Z".into(),
            ..Default::default()
        };
        let later = BotTask {
            updated_at: "2026-01-01T04:00:00Z".into(),
            ..Default::default()
        };
        let first = Row::new(&task, &[], true);
        let second = Row::new(&later, &[], true);
        let undated = Row::new(&task, &[], false);
        assert!(first.compare(&second, Column::Date, true).is_lt());
        assert!(first.compare(&second, Column::Date, false).is_gt());
        for ascending in [true, false] {
            assert!(undated.compare(&first, Column::Date, ascending).is_gt());
        }
    }
}
