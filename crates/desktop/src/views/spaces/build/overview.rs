//! The Overview's progress blocks (docs/features/spaces.md, Threads and progress): Running,
//! "X of Y tasks done" and the threads Dino named, with Other. Read only: every count comes
//! from the overview route.

use std::collections::HashMap;

use gpui::{
    AnyElement, App, Context, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _,
    px, relative,
};
use gpui_component::{Icon, IconName, h_flex, v_flex};

use super::BuildSpaceView;
use crate::models::AgentSummary;
use crate::models::board::task_status_label;
use crate::models::space_build::{
    BuildOverview, ThreadGroup, ThreadTask, bot_name, progress_line, thread_fraction,
    thread_state_label,
};
use crate::theme::{RADIUS_LG, RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY};
use crate::views::chat::avatar::render_bot_avatar;

/// The key `open_threads` uses for Other.
const OTHER: &str = "other";

impl BuildSpaceView {
    /// The blocks, or nothing while the session has no tasks or threads (or the route has not answered).
    pub(super) fn overview_blocks(&self, overview: &BuildOverview, agents: &[AgentSummary], rush: RushTheme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !overview.has_work() {
            return Vec::new();
        }
        let names: HashMap<String, String> = agents.iter().map(|a| (a.id.clone(), a.name.clone())).collect();
        let mut blocks = Vec::new();

        if !overview.running.is_empty() {
            let rows = overview.running.iter().map(|r| {
                task_row(&r.title, &r.status, r.assigned_agent.as_deref(), agents, &names, rush, cx)
            });
            blocks.push(
                card(rush)
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_size(TYPE_SECONDARY)
                            .child(dot(rush.accent))
                            .child(div().font_weight(FontWeight::MEDIUM).text_color(rush.text).child("Running"))
                            .child(div().text_color(rush.text_muted).child(overview.running.len().to_string())),
                    )
                    .children(rows)
                    .into_any_element(),
            );
        }

        let p = &overview.progress;
        let line = progress_line(p);
        blocks.push(
            v_flex()
                .gap_1()
                .child(
                    card(rush)
                        .items_center()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(format!("{} of {} tasks done", p.done, p.total)),
                )
                .when(!line.is_empty(), |this| {
                    this.child(div().text_size(TYPE_MICRO).text_color(rush.text_muted).text_right().child(line))
                })
                .into_any_element(),
        );

        if !overview.threads.is_empty() || overview.other.is_some() {
            let mut threads: Vec<AnyElement> = overview
                .threads
                .iter()
                .map(|t| self.thread_card(&t.id, &t.name, Some(&t.description), &t.group, agents, &names, rush, cx))
                .collect();
            if let Some(other) = &overview.other {
                threads.push(self.thread_card(OTHER, "Other", None, other, agents, &names, rush, cx));
            }
            blocks.push(
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_1()
                            .text_size(TYPE_SECONDARY)
                            .child(div().font_weight(FontWeight::MEDIUM).text_color(rush.text).child("Threads"))
                            .child(div().text_color(rush.text_subtle).child("· named by Dino")),
                    )
                    .children(threads)
                    .into_any_element(),
            );
        }
        blocks
    }

    #[allow(clippy::too_many_arguments)]
    fn thread_card(
        &self,
        key: &str,
        name: &str,
        description: Option<&str>,
        group: &ThreadGroup,
        agents: &[AgentSummary],
        names: &HashMap<String, String>,
        rush: RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = self.open_threads.contains(key);
        let toggle = key.to_owned();
        let has_tasks = !group.tasks.is_empty();
        let color = state_color(&group.state, rush);
        let fraction = thread_fraction(group.done, group.total);
        let tasks: Vec<&ThreadTask> = if open { group.tasks.iter().collect() } else { Vec::new() };
        card(rush)
            .gap_1()
            .child(
                h_flex()
                    .id(ElementId::Name(format!("build-thread-{key}").into()))
                    .gap_2()
                    .text_size(TYPE_SECONDARY)
                    .when(has_tasks, |this| {
                        this.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            if !this.open_threads.remove(&toggle) {
                                this.open_threads.insert(toggle.clone());
                            }
                            cx.notify();
                        }))
                    })
                    .child(dot(color))
                    .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(rush.text).child(name.to_owned()))
                    .child(div().flex_shrink_0().text_size(TYPE_MICRO).text_color(rush.text_muted).child(thread_state_label(&group.state)))
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(48.0))
                            .h(px(3.0))
                            .flex_shrink_0()
                            .rounded(RADIUS_PILL)
                            .bg(rush.fill)
                            .child(div().h_full().w(relative(fraction)).rounded(RADIUS_PILL).bg(color)),
                    )
                    .child(div().flex_shrink_0().text_size(TYPE_MICRO).text_color(rush.text_muted).child(format!("{}/{}", group.done, group.total)))
                    .when(has_tasks, |this| {
                        this.child(
                            Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight })
                                .size(px(13.0))
                                .text_color(rush.text_subtle),
                        )
                    }),
            )
            .when_some(description.filter(|d| !d.trim().is_empty()), |this, d| {
                this.child(div().text_size(TYPE_SECONDARY).text_color(rush.text_muted).child(d.to_owned()))
            })
            .children(tasks.into_iter().map(|t| task_row(&t.title, &t.status, t.assigned_agent.as_deref(), agents, names, rush, cx)))
            .into_any_element()
    }
}

/// The colour of a thread's state: moving is the accent, done success, blocked danger.
fn state_color(state: &str, rush: RushTheme) -> gpui::Hsla {
    match state {
        "moving" => rush.accent,
        "done" => rush.success,
        "blocked" => rush.danger,
        _ => rush.border_strong,
    }
}

fn task_row(
    title: &str,
    status: &str,
    agent: Option<&str>,
    agents: &[AgentSummary],
    names: &HashMap<String, String>,
    rush: RushTheme,
    cx: &App,
) -> AnyElement {
    let label = match status {
        "review" => "In review",
        other => task_status_label(other),
    };
    h_flex()
        .gap_2()
        .min_h(px(24.0))
        .text_size(TYPE_SECONDARY)
        .child(div().flex_1().min_w_0().truncate().text_color(rush.text).child(title.to_owned()))
        .child(div().flex_shrink_0().text_size(TYPE_MICRO).text_color(if status == "review" { rush.accent_text } else { rush.text_muted }).child(label))
        .when_some(agent, |this, id| {
            this.child(
                h_flex()
                    .flex_shrink_0()
                    .gap_1()
                    .child(render_bot_avatar(agents.iter().find(|a| a.id == id), id, 16.0, cx))
                    .child(div().text_size(TYPE_MICRO).text_color(rush.text_muted).child(bot_name(id, names))),
            )
        })
        .into_any_element()
}

fn card(rush: RushTheme) -> gpui::Div {
    v_flex().p_3().rounded(RADIUS_LG).bg(rush.sunken)
}

fn dot(color: gpui::Hsla) -> AnyElement {
    div().size(px(7.0)).flex_shrink_0().rounded(RADIUS_PILL).bg(color).into_any_element()
}
