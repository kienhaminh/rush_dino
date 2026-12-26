use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement, ParentElement, Styled, Subscription,
    Window,
};
use gpui_component::{
    Disableable as _, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::SettingsView;
use super::components::{line_row, settings_group, settings_row, settings_section};
use crate::models::TaskRetentionPolicy as Policy;
use crate::theme::{
    Confirm, GROUP_INSET, RushTheme, confirm_dialog, error_line, field_control, field_invalid,
    form_field, loading_line, plain_reason, primary_button, retry_button, secondary_button,
    section_error,
};

#[derive(Default)]
pub(super) struct RetentionState {
    current: Option<Policy>,
    editor: Option<Editor>,
    busy: bool,
    error: Option<String>,
}

impl RetentionState {
    pub(super) fn hydrate(&mut self, policy: Policy) {
        self.current = Some(policy);
    }

    pub(super) fn clear_busy(&mut self) {
        self.busy = false;
    }
}

struct Editor {
    fields: [Entity<InputState>; 3],
    _subscriptions: [Subscription; 3],
    invalid: Option<(usize, &'static str)>,
}

fn parse(values: [&str; 3]) -> Result<Policy, (usize, &'static str)> {
    let mut days = [0; 3];
    for (i, value) in values.into_iter().enumerate() {
        days[i] = value
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or((i, "Enter a positive whole number of days."))?;
        if i == 1 && days[1] <= days[0] {
            return Err((1, "Trim after the archive date."));
        }
        if i == 2 && days[2] <= days[1] {
            return Err((2, "Delete after the trim date."));
        }
    }
    Ok(Policy {
        archive_days: days[0],
        trim_days: days[1],
        delete_days: days[2],
    })
}

fn schedule(policy: Policy) -> String {
    let days = |value| {
        if value == 1 {
            "1 day".to_owned()
        } else {
            format!("{value} days")
        }
    };
    format!(
        "Archive after {}, trim comments after {}, delete after {}",
        days(policy.archive_days),
        days(policy.trim_days),
        days(policy.delete_days)
    )
}

fn shortens(current: Policy, next: Policy) -> bool {
    next.archive_days < current.archive_days
        || next.trim_days < current.trim_days
        || next.delete_days < current.delete_days
}

impl SettingsView {
    pub(super) fn load_retention(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.retention.busy || self.retention.editor.is_some() {
            return;
        }
        let generation = self.last_connection_generation;
        self.retention.busy = true;
        self.retention.error = None;
        cx.notify();
        self.spawn_api(
            cx,
            async move { api.task_retention().await },
            move |view, result, cx| {
                if generation != view.last_connection_generation {
                    return;
                }
                view.retention.busy = false;
                match result {
                    Ok(policy) => {
                        view.retention.current = Some(policy);
                        view.persist_settings_cache(cx, |entry| {
                            entry.task_retention = Some(policy);
                        });
                    }
                    Err(err) => {
                        if view.retention.current.is_none() {
                            view.retention.error = Some(plain_reason(&err.message));
                        }
                    }
                }
            },
        );
    }

    fn edit_retention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(policy) = self.retention.current else {
            return;
        };
        let fields = [policy.archive_days, policy.trim_days, policy.delete_days]
            .map(|days| cx.new(|cx| InputState::new(window, cx).default_value(days.to_string())));
        let subscriptions = fields.each_ref().map(|field| {
            cx.subscribe(field, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Some(editor) = &mut view.retention.editor
                {
                    editor.invalid = None;
                    view.retention.error = None;
                    cx.notify();
                }
            })
        });
        self.retention.editor = Some(Editor {
            fields,
            _subscriptions: subscriptions,
            invalid: None,
        });
        cx.notify();
    }

    fn review_retention(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.retention.current else {
            return;
        };
        let Some(editor) = &mut self.retention.editor else {
            return;
        };
        let values = editor.fields.each_ref().map(|field| field.read(cx).value());
        let next = match parse(values.each_ref().map(|text| text.as_ref())) {
            Ok(next) => next,
            Err(issue) => {
                editor.invalid = Some(issue);
                cx.notify();
                return;
            }
        };
        let generation = self.last_connection_generation;
        if !shortens(current, next) {
            self.save_retention(next, generation, cx);
            return;
        }
        let entity = cx.entity();
        confirm_dialog(Confirm {
            title: "Shorten task retention?".into(),
            body: format!("{}\n\nThis also applies to existing completed tasks on this server. Removed data can’t be recovered.", schedule(next)).into(),
            action: "Shorten Retention".into(),
            destructive: true,
        }, move |_, cx| entity.update(cx, |view, cx| view.save_retention(next, generation, cx)), window, cx);
    }

    fn save_retention(&mut self, next: Policy, generation: u64, cx: &mut Context<Self>) {
        let state = self.app_state.read(cx);
        if self.retention.busy
            || self.retention.editor.is_none()
            || generation != state.connection_generation
        {
            return;
        }
        let Some(api) = state.api.clone() else { return };
        self.retention.busy = true;
        self.retention.error = None;
        cx.notify();
        self.spawn_api(
            cx,
            async move { api.update_task_retention(next).await },
            move |view, result, cx| {
                if view.last_connection_generation != generation {
                    return;
                }
                view.retention.busy = false;
                match result {
                    Ok(saved) => {
                        view.retention.current = Some(saved);
                        view.retention.editor = None;
                        view.persist_settings_cache(cx, |entry| {
                            entry.task_retention = Some(saved);
                        });
                    }
                    Err(err) => view.retention.error = Some(plain_reason(&err.message)),
                }
            },
        );
    }

    pub(super) fn retention_section(&self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.retention;
        let ready = self.app_state.read(cx).server_status.is_ready();
        let title = Some("Task Retention");
        let note = Some(
            "Days are counted from completion on this server. Trimming keeps the latest comment \
             and its reply chain.",
        );
        if let Some(editor) = &state.editor {
            let mut form = v_flex().gap_3().w_full().px(GROUP_INSET);
            for (i, label) in [
                "Archive after (days)",
                "Trim comments after (days)",
                "Delete after (days)",
            ]
            .into_iter()
            .enumerate()
            {
                let issue = editor.invalid.filter(|(index, _)| *index == i);
                let input = field_invalid(
                    field_control(Input::new(&editor.fields[i]), rush),
                    issue.is_some(),
                    rush,
                )
                .disabled(state.busy);
                form = form.child(
                    form_field(label, input, rush)
                        .children(issue.map(|(_, msg)| error_line(msg, rush))),
                );
            }
            let form = form
                .children(state.error.as_ref().map(|msg| error_line(msg, rush)))
                .child(
                    h_flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(
                            crate::theme::cancel_button("retention-cancel")
                                .disabled(state.busy)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.retention.editor = None;
                                    view.retention.error = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            primary_button("retention-save")
                                .label(if state.busy { "Saving…" } else { "Save" })
                                .disabled(state.busy || !ready)
                                .on_click(cx.listener(|view, _, window, cx| {
                                    view.review_retention(window, cx)
                                })),
                        ),
                );
            return settings_section(title, None, note, form, rush).into_any_element();
        }
        let content = if let Some(policy) = state.current {
            settings_row(
                "Completed tasks",
                None,
                Some(schedule(policy)),
                [secondary_button("retention-edit")
                    .icon(KitIcon::Pencil)
                    .label("Edit")
                    .disabled(!ready)
                    .on_click(cx.listener(|view, _, window, cx| view.edit_retention(window, cx)))
                    .into_any_element()],
                rush,
            )
            .into_any_element()
        } else if let Some(message) = &state.error {
            line_row(section_error(
                message,
                retry_button("retention-retry")
                    .disabled(!ready)
                    .on_click(cx.listener(|view, _, _, cx| view.load_retention(cx))),
                rush,
            ))
        } else if state.busy {
            line_row(loading_line("Loading task retention…", rush))
        } else {
            settings_row("Connect to view task retention", None, None, [], rush).into_any_element()
        };
        settings_group(title, None, note, [content], rush).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_period_marks_the_field_that_needs_attention() {
        for (values, index) in [
            (["0", "2", "3"], 0),
            (["1", "1", "3"], 1),
            (["1", "3", "2"], 2),
            (["1", "2", "2"], 2),
            (["1", "1.5", "3"], 1),
            (["1", "2", "9223372036854775808"], 2),
        ] {
            assert_eq!(parse(values).unwrap_err().0, index);
        }
    }

    #[test]
    fn shortening_any_period_requires_confirmation() {
        let current = parse(["5", "10", "20"]).unwrap();
        for values in [["4", "12", "21"], ["5", "9", "20"], ["6", "11", "19"]] {
            assert!(shortens(current, parse(values).unwrap()));
        }
        assert!(!shortens(current, parse(["5", "12", "22"]).unwrap()));
    }

    #[test]
    fn hydrate_and_reload_flags_preserve_current_policy() {
        let mut state = RetentionState::default();
        let policy = parse(["7", "30", "90"]).unwrap();
        state.hydrate(policy);
        state.busy = true;
        state.error = None;
        assert_eq!(state.current, Some(policy));
        state.clear_busy();
        assert!(!state.busy);
        assert_eq!(state.current, Some(policy));
    }
}
