//! Links submitted with the work are distinct from requested deliverables.
use super::*;

fn evidence_label(url: &str) -> String {
    if let Some(number) = github_pr(url) {
        let repo = url
            .trim_start_matches("https://github.com/")
            .split('/')
            .take(2)
            .collect::<Vec<_>>()
            .join("/");
        return format!("{repo}  ·  PR #{number}");
    }
    url.strip_prefix("https://").unwrap_or(url).to_owned()
}

fn github_pr(url: &str) -> Option<u64> {
    let mut parts = url.strip_prefix("https://github.com/")?.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if owner.is_empty() || repo.is_empty() || parts.next()? != "pull" {
        return None;
    }
    let number = parts.next()?.parse::<u64>().ok()?;
    (number > 0 && parts.next().is_none()).then_some(number)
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
                    action:"Remove protection".into(), destructive:true,
                },move |_,cx|{
                    let _=board.update(cx,|this,cx|{
                        if generation==this.app_state.read(cx).connection_generation{
                            this.change_evidence(task_id.clone(),Change::Keep(false),cx);
                        }
                    });
                },window,cx);
            })).into_any_element()
    }
    fn merge_button(&self, task: &BotTask, url: &str, label: String) -> AnyElement {
        let id = task.id.clone();
        let url = url.to_owned();
        let app = self.app_state.clone();
        theme::secondary_button(SharedString::from(format!("merge-{id}-{url}")))
            .label(label)
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                merge::open(app.clone(), id.clone(), url.clone(), window, cx);
            })
            .into_any_element()
    }
    pub(super) fn card_pr(&self, task: &BotTask) -> Option<AnyElement> {
        task.evidence.iter().find_map(|url| {
            let number = github_pr(url)?;
            if task.merged_prs.contains(url) {
                return None;
            }
            Some(
                h_flex()
                    .child(self.merge_button(task, url, format!("Merge PR #{number}")))
                    .into_any_element(),
            )
        })
    }
    pub(super) fn evidence_section(
        &self,
        task: &BotTask,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = task.id.clone();
        v_flex()
            .w_full()
            .gap_2()
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .when(!task.evidence.is_empty(), |row| {
                        row.child(
                            div()
                                .type_size(theme::TYPE_HEADLINE)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rush.text)
                                .child("Evidence"),
                        )
                    })
                    .child(
                        ghost_button("task-link")
                            .label(if self.linking {
                                "Cancel"
                            } else if task.evidence.is_empty() {
                                "Add evidence"
                            } else {
                                "Add link"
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
                                .child(field_control_sm(Input::new(&self.evidence_input))),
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
                let pr = github_pr(url);
                h_flex()
                    .gap_2()
                    .w_full()
                    .child(Icon::new(KitIcon::Link).size(ICON_MD).text_color(rush.icon))
                    .child(
                        div()
                            .id(("evidence-link", i))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .cursor_pointer()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.accent_text)
                            .hover(|s| s.underline())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.app_state
                                    .update(cx, |s, _| s.open_external_url(&target))
                            }))
                            .child(evidence_label(url)),
                    )
                    .when(pr.is_some(), |row| {
                        if task.merged_prs.contains(url) {
                            row.child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.success)
                                    .child("Merged"),
                            )
                        } else {
                            row.child(self.merge_button(task, url, "Merge PR".to_owned()))
                        }
                    })
            }))
            .into_any_element()
    }
}
