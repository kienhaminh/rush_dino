use super::*;
use crate::client::{ApiClient, ApiError};
use crate::models::spaces::KnowledgePage;
use crate::theme::{
    DialogWidth, dialog_footer, dialog_frame, dialog_title, field_invalid, form_field,
    select_button,
};

/// The save stops here when the topic is empty or too long; the field shows it.
const TOPIC_INVALID: &str = "Enter a rule topic of up to 120 bytes.";
use gpui_component::{Disableable as _, WindowExt as _, checkbox::Checkbox};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{future::Future, sync::Arc};

const ROUTE: &str = "/api/context-hub/policies";

#[derive(Clone, PartialEq)]
struct Choice {
    kind: &'static str,
    id: String,
    label: String,
}

impl Choice {
    fn new(kind: &'static str, id: &str, label: impl Into<String>) -> Self {
        Self {
            kind,
            id: id.into(),
            label: label.into(),
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Binding {
    id: String,
    space_id: String,
    path: String,
    revision: String,
    topic: String,
    subject_kind: String,
    subject_id: String,
    scope_kind: String,
    scope_id: String,
    locked: bool,
}

#[derive(Deserialize)]
struct Bindings {
    items: Vec<Binding>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelAddress {
    id: String,
    title: String,
    platform: String,
    kind: String,
    external_chat_id: String,
    external_thread_id: String,
}

impl ChannelAddress {
    fn choices(&self) -> Vec<Choice> {
        let mut label = format!(
            "{} · {} {}",
            self.title, self.platform, self.external_chat_id
        );
        if !self.external_thread_id.is_empty() {
            label.push_str(&format!(" / {}", self.external_thread_id));
        }
        let mut scopes = vec![Choice::new("channel", &self.id, label.clone())];
        if self.kind == "group" && self.external_thread_id.is_empty() {
            scopes.push(Choice::new(
                "channel_group",
                &self.id,
                format!("{label} (including topics)"),
            ));
        }
        scopes
    }
}

struct PolicyEditor {
    app: Entity<AppState>,
    api: Arc<ApiClient>,
    page: KnowledgePage,
    topic: Entity<InputState>,
    subjects: Vec<Choice>,
    subject: Choice,
    scopes: Vec<Choice>,
    scope: Choice,
    locked: bool,
    bindings: Vec<Binding>,
    ready: bool,
    busy: bool,
    error: Option<String>,
}

pub(super) fn open(
    app: Entity<AppState>,
    page: KnowledgePage,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let Some(api) = app.read(cx).api.clone() else {
        return;
    };
    let topic = cx.new(|cx| InputState::new(window, cx).default_value(page.title.clone()));
    let subject = Choice::new("team", "", "All bots");
    let scope = Choice::new("space", &page.space_id, "This Space");
    let state = app.read(cx);
    let mut subjects = vec![subject.clone()];
    subjects.extend(
        state
            .agents
            .iter()
            .map(|a| Choice::new("bot", &a.id, &a.name)),
    );
    subjects.extend(
        state
            .team_rooms
            .iter()
            .map(|r| Choice::new("room", &r.id, format!("Room · {}", r.title))),
    );
    let mut scopes = vec![scope.clone(), Choice::new("all", "", "All environments")];
    for chat in &state.conversations {
        if chat.source.starts_with("channel") {
            continue;
        }
        let title = chat.display_title();
        let duplicate = state
            .conversations
            .iter()
            .any(|other| other.id != chat.id && other.display_title() == title);
        let label = match (duplicate, chat.created_at.as_deref()) {
            (true, Some(created)) => format!("Chat · {title} · {created}"),
            _ => format!("Chat · {title}"),
        };
        scopes.push(Choice::new("conversation", &chat.id, label));
    }
    let editor = cx.new(|cx: &mut Context<PolicyEditor>| {
        let mut editor = PolicyEditor {
            app,
            api,
            page,
            topic,
            subjects,
            scopes,
            subject,
            scope,
            locked: false,
            bindings: vec![],
            ready: false,
            busy: false,
            error: None,
        };
        editor.load(cx);
        editor
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        let title = editor.read(cx).page.title.clone();
        dialog_frame(
            dialog.title(dialog_title(format!("Manage rule · {title}"))),
            DialogWidth::Large,
            cx,
        )
        .child(editor.clone())
    });
}

impl PolicyEditor {
    fn selected_binding(&self, binding: &Binding) -> bool {
        binding.space_id == self.page.space_id
            && binding.path == self.page.path
            && binding.subject_kind == self.subject.kind
            && binding.subject_id == self.subject.id
            && binding.scope_kind == self.scope.kind
            && binding.scope_id == self.scope.id
    }

    fn run<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        fut: impl Future<Output = Result<T, ApiError>> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        self.busy = true;
        self.error = None;
        let view = cx.weak_entity();
        self.app.update(cx, |state, cx| {
            state.spawn_tokio(cx, fut, move |_, result, cx| {
                let _ = view.update(cx, |editor, cx| {
                    editor.busy = false;
                    match result {
                        Ok(value) => done(editor, value, cx),
                        Err(err) => editor.error = Some(err.message),
                    }
                    cx.notify();
                });
            })
        });
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let api = self.api.clone();
        self.run(
            cx,
            async move {
                tokio::try_join!(
                    api.get::<Bindings>(ROUTE),
                    api.get::<Vec<ChannelAddress>>("/api/channels")
                )
            },
            |editor, (bindings, channels), _| {
                editor
                    .scopes
                    .retain(|choice| !matches!(choice.kind, "channel" | "channel_group"));
                editor
                    .scopes
                    .extend(channels.iter().flat_map(ChannelAddress::choices));
                editor.bindings = bindings.items;
                editor.ready = true;
            },
        );
    }

    fn save(&mut self, revoke: Option<String>, cx: &mut Context<Self>) {
        if self.busy || !self.ready {
            return;
        }
        let topic = self.topic.read(cx).value().trim().to_owned();
        if revoke.is_none() && (topic.is_empty() || topic.len() > 120) {
            self.error = Some(TOPIC_INVALID.into());
            cx.notify();
            return;
        }
        let mut existing = self
            .bindings
            .iter()
            .filter(|b| self.selected_binding(b) && b.topic == topic && b.locked == self.locked);
        let replace = existing.next().map(|b| b.id.clone());
        if revoke.is_none() && existing.next().is_some() {
            self.error =
                Some("Several revisions apply here. Revoke the ones to retire first.".into());
            cx.notify();
            return;
        }
        let payload = json!({
            "spaceId":self.page.space_id, "path":self.page.path, "revision":self.page.revision,
            "topic":topic, "locked":self.locked, "subjectKind":self.subject.kind, "subjectId":self.subject.id,
            "scopeKind":self.scope.kind, "scopeId":self.scope.id, "publishToScope":self.scope.kind!="space",
            "replaceBinding":replace,
        });
        let api = self.api.clone();
        self.run(
            cx,
            async move {
                match revoke {
                    Some(id) => {
                        api.send_json::<Value>(
                            reqwest::Method::DELETE,
                            &format!("{ROUTE}/{}", ApiClient::path_segment(&id)),
                            None,
                        )
                        .await
                    }
                    None => api.post_json::<Value>(ROUTE, Some(&payload)).await,
                }?;
                api.get::<Bindings>(ROUTE).await
            },
            |editor, bindings, _| {
                editor.bindings = bindings.items;
            },
        );
    }

    fn picker(&self, recipient: bool, cx: &Context<Self>) -> AnyElement {
        let rush = *cx.rush_theme();
        let (id, selected, options) = if recipient {
            ("rule-recipient", &self.subject, &self.subjects)
        } else {
            ("rule-environment", &self.scope, &self.scopes)
        };
        let choices = options.clone();
        let current = selected.clone();
        let view = cx.entity();
        select_button(id, selected.label.clone(), &rush)
            .w_full()
            .disabled(self.busy)
            .dropdown_menu(move |menu, _, _| {
                choices.iter().fold(menu, |menu, item| {
                    let choice = item.clone();
                    let view = view.clone();
                    menu.item(
                        PopupMenuItem::new(choice.label.clone())
                            .checked(choice == current)
                            .on_click(move |_, _, cx| {
                                view.update(cx, |editor, cx| {
                                    if recipient {
                                        editor.subject = choice.clone();
                                    } else {
                                        editor.scope = choice.clone();
                                    }
                                    cx.notify();
                                });
                            }),
                    )
                })
            })
            .into_any_element()
    }
}

impl Render for PolicyEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let matching = self
            .bindings
            .iter()
            .filter(|rule| self.selected_binding(rule));
        let mut rows = v_flex()
            .id("scope-rule-list")
            .max_h(px(160.))
            .overflow_y_scroll()
            .gap_1();
        for rule in matching {
            let id = rule.id.clone();
            let version = if rule.revision == self.page.revision {
                "this revision"
            } else {
                "another revision"
            };
            let locked = if rule.locked { " · locked" } else { "" };
            rows = rows.child(
                h_flex()
                    .gap_2()
                    .justify_between()
                    .child(format!("{} · {version}{locked}", rule.topic))
                    .child(
                        secondary_button(SharedString::from(format!("revoke-rule-{id}")))
                            .label("Revoke rule")
                            .disabled(self.busy)
                            .on_click(cx.listener(move |editor, _, _, cx| {
                                editor.save(Some(id.clone()), cx)
                            })),
                    ),
            );
        }
        let action = if self.scope.kind == "space" {
            "Apply this revision"
        } else {
            "Publish to this environment"
        };
        v_flex()
            .gap_3()
            .child(form_field(
                "Rule topic",
                field_invalid(
                    field_control(Input::new(&self.topic)),
                    self.error.as_deref() == Some(TOPIC_INVALID),
                    &rush,
                ),
                &rush,
            ))
            .child(form_field("Applies to", self.picker(true, cx), &rush))
            .child(form_field("Environment", self.picker(false, cx), &rush))
            .child(
                Checkbox::new("lock-context-rule")
                    .label("Keep local rules from overriding this rule")
                    .checked(self.locked)
                    .on_click(cx.listener(|editor, value: &bool, _, cx| {
                        editor.locked = *value;
                        cx.notify();
                    })),
            )
            .child(rows)
            .when_some(self.error.clone(), |body, error| {
                body.child(crate::theme::error_line(&error, &rush))
            })
            .child(
                dialog_footer()
                    .when(
                        (!self.ready || self.error.is_some()) && !self.busy,
                        |footer| {
                            footer.child(
                                secondary_button("reload-rules")
                                    .label("Reload rules")
                                    .on_click(cx.listener(|editor, _, _, cx| editor.load(cx))),
                            )
                        },
                    )
                    .child(
                        primary_button("apply-context-rule")
                            .label(action)
                            .disabled(!self.ready || self.busy)
                            .on_click(cx.listener(|editor, _, _, cx| editor.save(None, cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_named_telegram_groups_and_topics_have_distinguishable_targets() {
        let address = |id: &str, group: &str, topic: &str| ChannelAddress {
            id: id.into(),
            title: "Review".into(),
            platform: "Telegram".into(),
            kind: if topic.is_empty() { "group" } else { "topic" }.into(),
            external_chat_id: group.into(),
            external_thread_id: topic.into(),
        };
        let first = address("first", "-12", "").choices();
        let second = address("second", "-34", "").choices();
        let topic = address("topic", "-12", "7").choices();
        assert_ne!(first[0].label, second[0].label);
        assert_ne!(first[0].label, topic[0].label);
        assert_eq!((first[0].kind, first[1].kind), ("channel", "channel_group"));
        assert_eq!(first[1].id, "first");
        assert_eq!(topic.len(), 1);
        assert_eq!((topic[0].kind, topic[0].id.as_str()), ("channel", "topic"));
    }
}
