//! Links submitted with the work are distinct from requested deliverables. A linked GitHub
//! pull request shows its status and opens its review dialog.
use gpui::ClickEvent;

use super::*;
use crate::models::{
    PullStage, PullStatus, pull_repo_and_number,
    spaces::{MessageLink, message_link},
};
use crate::theme::menu::ContextMenu as _;
use crate::views::links::open_message_link;

/// Under a task's pull requests when the server has no GitHub account; the button beside it
/// signs in.
const SIGNED_OUT_NOTE: &str = "Not signed in to GitHub on the server's machine.";

fn evidence_label(url: &str) -> String {
    if let Some((repo, number)) = pull_repo_and_number(url) {
        return format!("{repo} PR #{number}");
    }
    if let MessageLink::SpaceFile { path, .. } = message_link(url) {
        return path;
    }
    url.strip_prefix("https://").unwrap_or(url).to_owned()
}

/// A linked pull request as a card or row shows it: its number, its icon, and its status in a
/// dot and a few words once the server has read it from GitHub.
struct PullBadge {
    number: u64,
    icon: KitIcon,
    status: Option<(&'static str, DotTone)>,
    /// Merged or closed: nothing left to do on it.
    finished: bool,
}

fn pull_badge(url: &str, merged: bool, status: Option<&PullStatus>) -> Option<PullBadge> {
    let (_, number) = pull_repo_and_number(url)?;
    Some(match status {
        Some(status) => {
            let (label, look) = status.summary();
            PullBadge {
                number,
                icon: pull_request::stage_icon(status.stage),
                status: Some((label, pull_request::tone(look))),
                finished: matches!(status.stage, Some(PullStage::Merged | PullStage::Closed)),
            }
        }
        None if merged => PullBadge {
            number,
            icon: KitIcon::GitMerge,
            status: Some(("Merged", DotTone::Ok)),
            finished: true,
        },
        None => PullBadge {
            number,
            icon: KitIcon::GitPullRequest,
            status: None,
            finished: false,
        },
    })
}

enum Change {
    Keep(bool),
    Link(String),
}

impl BoardView {
    fn change_evidence(&mut self, id: String, change: Change, cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        self.app_state.update(cx, |s, cx| {
            if s.board_task_busy.is_some() {
                return;
            }
            let Some(api) = s.api.clone() else {
                s.board_task_action_error = Some((id, "Reconnect to save changes.".into()));
                cx.notify();
                return;
            };
            let generation = s.connection_generation;
            s.board_task_busy = Some(id.clone());
            s.board_task_action_error = None;
            let key = id.clone();
            let linking = matches!(change, Change::Link(_));
            s.spawn_tokio(
                cx,
                async move {
                    match change {
                        Change::Keep(value) => api.keep_task(&key, value).await,
                        Change::Link(url) => api.link_evidence(&key, &url).await,
                    }
                },
                move |s, result, cx| {
                    if generation != s.connection_generation {
                        return;
                    }
                    s.board_task_busy = None;
                    match result {
                        Ok(_) => {
                            if linking && s.board_task_id.as_ref() == Some(&id) {
                                let _ = view.update(cx, |this, cx| {
                                    this.linking = false;
                                    cx.notify();
                                });
                            }
                            s.refresh_work(cx);
                        }
                        Err(e) => s.board_task_action_error = Some((id, e.message)),
                    }
                },
            );
            cx.notify();
        });
    }

    pub(super) fn keep_button(&self, task: &BotTask, cx: &Context<Self>) -> AnyElement {
        let keep = task.keep;
        let id = task.id.clone();
        ghost_button("board-keep").label(if keep {"Kept"} else {"Keep"})
            .tooltip(if keep {"Remove protection from automatic cleanup"} else {"Keep this task and its history after archiving"})
            .on_click(cx.listener(move|this,_,window,cx|{
                if !keep {
                    this.change_evidence(id.clone(),Change::Keep(true),cx);
                    return;
                }
                let board=cx.weak_entity();
                let task_id=id.clone();
                let generation=this.app_state.read(cx).connection_generation;
                theme::confirm_dialog(theme::Confirm{
                    title:"Allow automatic cleanup?".into(),
                    body:"This task and its history may be removed at the next cleanup if the retention period has passed.".into(),
                    action:"Remove Protection".into(), destructive:true,
                },move |_,cx|{
                    let _=board.update(cx,|this,cx|{
                        if generation==this.app_state.read(cx).connection_generation{
                            this.change_evidence(task_id.clone(),Change::Keep(false),cx);
                        }
                    });
                },window,cx);
            })).into_any_element()
    }
    fn badge(&self, task: &BotTask, url: &str, cx: &App) -> Option<PullBadge> {
        let pulls = &self.app_state.read(cx).board_pulls;
        pull_badge(
            url,
            task.merged_prs.iter().any(|m| m == url),
            pulls.pulls.get(url),
        )
    }

    fn open_pull(
        &self,
        task: &BotTask,
        url: &str,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let id = task.id.clone();
        let url = url.to_owned();
        let app = self.app_state.clone();
        move |_, window, cx| {
            cx.stop_propagation();
            pull_request::open(app.clone(), id.clone(), url.clone(), window, cx);
        }
    }

    /// The card's pull request: the first one still open, else the first one linked. A click
    /// opens it without opening the task.
    pub(super) fn card_pr(&self, task: &BotTask, rush: RushTheme, cx: &App) -> Option<AnyElement> {
        let badges: Vec<_> = task
            .evidence
            .iter()
            .filter_map(|url| Some((url, self.badge(task, url, cx)?)))
            .collect();
        let (url, badge) = badges
            .iter()
            .find(|(_, badge)| !badge.finished)
            .or(badges.first())?;
        Some(
            h_flex()
                .w_full()
                .items_center()
                .child(
                    h_flex()
                        .id(SharedString::from(format!("card-pr-{}-{url}", task.id)))
                        .flex_shrink_0()
                        .h(theme::TAG_HEIGHT)
                        .px_1p5()
                        .gap_1p5()
                        .items_center()
                        .rounded(RADIUS_PILL)
                        .bg(rush.fill)
                        .cursor_pointer()
                        .hover(|s| s.bg(rush.tonal_hover))
                        .active(|s| s.bg(rush.tonal_press))
                        .type_size(TYPE_MICRO)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text_muted)
                        .child(Icon::new(badge.icon).size(ICON_SM).text_color(rush.icon))
                        .child(format!("#{}", badge.number))
                        .when_some(badge.status, |chip, (label, tone)| {
                            chip.child(theme::status_dot(tone, &rush)).child(label)
                        })
                        .on_click(self.open_pull(task, url)),
                )
                .into_any_element(),
        )
    }

    pub(super) fn evidence_section(
        &self,
        task: &BotTask,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = task.id.clone();
        // Why statuses are missing (signed out of GitHub), under the pull requests it affects.
        let has_pulls = task
            .evidence
            .iter()
            .any(|url| pull_repo_and_number(url).is_some());
        let pulls = &self.app_state.read(cx).board_pulls;
        let pulls_error = pulls.error.clone().filter(|_| has_pulls);
        let signed_out = pulls.signed_out && has_pulls;
        v_flex()
            .w_full()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .when(!task.evidence.is_empty(), |row| {
                        row.child(theme::detail_heading("Evidence", &rush))
                    })
                    .child(
                        ghost_button("task-link")
                            .label(if self.linking {
                                "Cancel"
                            } else if task.evidence.is_empty() {
                                "Add Evidence"
                            } else {
                                "Add Link"
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.linking = !this.linking;
                                if this.linking {
                                    this.evidence_input
                                        .update(cx, |input, cx| input.set_value("", window, cx));
                                    window.focus(&this.evidence_input.focus_handle(cx), cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when(self.linking, |section| {
                section.child(
                    h_flex()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(field_control(Input::new(&self.evidence_input), &rush)),
                        )
                        .child(
                            theme::secondary_button("save-evidence")
                                .label("Attach")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let url =
                                        this.evidence_input.read(cx).value().trim().to_owned();
                                    this.change_evidence(id.clone(), Change::Link(url), cx);
                                })),
                        ),
                )
            })
            .children(task.evidence.iter().enumerate().map(|(i, url)| {
                let target = url.clone();
                let badge = self.badge(task, url, cx);
                h_flex()
                    .gap_2()
                    .w_full()
                    .child(
                        Icon::new(badge.as_ref().map_or(KitIcon::Link, |b| b.icon))
                            .size(ICON_MD)
                            .text_color(rush.icon),
                    )
                    .child({
                        let link_el = div()
                            .id(("evidence-link", i))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .cursor_pointer()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.accent_text)
                            .hover(|s| s.underline())
                            .on_click(move |_, _, cx| open_message_link(&target, cx))
                            .child(evidence_label(url));
                        if crate::views::links::is_web_url(url) {
                            let menu_url = url.clone();
                            link_el
                                .context_menu(move |menu, _, _| {
                                    crate::views::links::web_link_context_menu(
                                        menu,
                                        menu_url.clone(),
                                    )
                                })
                                .into_any_element()
                        } else {
                            link_el.into_any_element()
                        }
                    })
                    .when_some(badge, |row, badge| {
                        row.when_some(badge.status, |row, (label, tone)| {
                            row.child(
                                h_flex()
                                    .flex_shrink_0()
                                    .gap_1p5()
                                    .items_center()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child(theme::status_dot(tone, &rush))
                                    .child(label),
                            )
                        })
                        .child(
                            theme::secondary_button(SharedString::from(format!(
                                "pr-{}-{url}",
                                task.id
                            )))
                            .label(if badge.finished { "Details" } else { "Review" })
                            .on_click(self.open_pull(task, url)),
                        )
                    })
            }))
            .when_some(pulls_error, |section, error| {
                let app = self.app_state.clone();
                section.child(
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(theme::note(
                            if signed_out {
                                SIGNED_OUT_NOTE.to_owned()
                            } else {
                                theme::plain_reason(&error)
                            },
                            &rush,
                        )))
                        .when(signed_out, |row| {
                            row.child(
                                theme::secondary_button(SharedString::from(format!(
                                    "github-sign-in-{}",
                                    task.id
                                )))
                                .label("Sign In to GitHub")
                                .on_click(
                                    move |_, window, cx| {
                                        let after = app.clone();
                                        crate::views::github_sign_in::open(
                                            app.clone(),
                                            move |cx| {
                                                after.update(cx, |app, cx| app.refresh_work(cx))
                                            },
                                            window,
                                            cx,
                                        );
                                    },
                                ),
                            )
                        }),
                )
            })
            .into_any_element()
    }
}
