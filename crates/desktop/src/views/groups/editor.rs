//! A group draft belongs to the dialog. The underlying chat stays selected until save succeeds.
use super::{Group, GroupsView};
use crate::state::{AppState, NavSection};
use crate::theme::menu::{DropdownMenu as _, MenuItem};
use crate::theme::{
    self, ActiveRushTheme as _, DialogWidth, TYPE_SECONDARY, TypeScale as _, ghost_button,
    primary_button,
};
use crate::views::chat::avatar::render_bot_avatar;
use gpui::StatefulInteractiveElement as _;
use gpui::{
    AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, WindowExt as _, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use serde_json::json;
use std::collections::HashSet;

struct Editor {
    owner: WeakEntity<GroupsView>,
    app: Entity<AppState>,
    connection: u64,
    original: Option<Group>,
    title: Entity<InputState>,
    members: HashSet<String>,
    lead: Option<String>,
    space: Option<String>,
    error: Option<String>,
    saving: bool,
    _enter: gpui::Subscription,
}

impl GroupsView {
    pub(super) fn start_form(
        &self,
        group: Option<Group>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The Space picker lists the server's Spaces.
        self.app_state
            .update(cx, |state, cx| state.ensure_spaces(cx));
        let state = self.app_state.read(cx);
        let connection = state.connection_generation;
        let (members, lead) = if let Some(g) = &group {
            (
                g.members.iter().map(|m| m.id.clone()).collect(),
                Some(g.lead.clone()),
            )
        } else {
            let main = state
                .agents
                .iter()
                .find(|a| a.is_main())
                .map(|a| a.id.clone());
            (main.iter().cloned().collect(), main)
        };
        let editing = group.is_some();
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Group name")
                .default_value(group.as_ref().map(|g| g.title.clone()).unwrap_or_default())
        });
        let owner = cx.weak_entity();
        let editor = cx.new(|cx: &mut Context<Editor>| {
            let enter =
                cx.subscribe_in(&title, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save(window, cx);
                    } else if matches!(event, InputEvent::Change) {
                        cx.notify();
                    }
                });
            Editor {
                owner,
                app: self.app_state.clone(),
                connection,
                space: group.as_ref().and_then(|g| g.space_id.clone()),
                original: group,
                title: title.clone(),
                members,
                lead,
                error: None,
                saving: false,
                _enter: enter,
            }
        });
        window.open_dialog(cx, move |dialog, _, cx| {
            let saving = editor.read(cx).saving;
            let submit = editor.clone();
            let enter = editor.clone();
            theme::dialog_frame(
                theme::titled(
                    dialog,
                    theme::dialog_title(if editing { "Edit Group" } else { "New Group" }),
                ),
                DialogWidth::Medium,
                cx,
            )
            .child(editor.clone())
            .footer(
                theme::dialog_footer()
                    .child(
                        crate::theme::cancel_button("group-cancel")
                            .disabled(saving)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        primary_button("group-save")
                            .label(if editing {
                                "Save Changes"
                            } else {
                                "Create Group"
                            })
                            .loading(saving)
                            .disabled(saving)
                            .on_click(move |_, window, cx| {
                                submit.update(cx, |form, cx| form.save(window, cx))
                            }),
                    ),
            )
            .on_ok(move |_, window, cx| {
                enter.update(cx, |form, cx| form.save(window, cx));
                false
            })
            .close_button(false)
            .overlay_closable(!saving)
            .on_cancel(move |_, _, _| !saving)
        });
        title.update(cx, |input, cx| input.focus(window, cx));
    }
}

const NAME_REQUIRED: &str = "Enter a group name.";
const LEAD_REQUIRED: &str = "Choose a lead from the group members.";
const SERVER_CHANGED: &str = "The server changed. Reopen the group editor.";

impl Editor {
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let title = self.title.read(cx).value().trim().to_owned();
        cx.notify();
        if title.is_empty() {
            self.error = Some(NAME_REQUIRED.into());
            self.title.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        let Some(lead) = self.lead.as_ref().filter(|id| self.members.contains(*id)) else {
            self.error = Some(LEAD_REQUIRED.into());
            return;
        };
        let state = self.app.read(cx);
        if self.connection != state.connection_generation {
            self.error = Some(SERVER_CHANGED.into());
            return;
        }
        let Some(api) = state.api.clone() else {
            self.error = Some("Connect to the server to save this group.".into());
            return;
        };
        let (method, path, body) = if let Some(group) = &self.original {
            let old: HashSet<_> = group.members.iter().map(|m| m.id.clone()).collect();
            let add: Vec<_> = self.members.difference(&old).collect();
            let remove: Vec<_> = old.difference(&self.members).collect();
            (
                reqwest::Method::PATCH,
                format!("/api/groups/{}", group.id),
                json!({"title":title,"lead":lead,"add":add,"remove":remove,"spaceId":self.space.as_deref().unwrap_or_default()}),
            )
        } else {
            (
                reqwest::Method::POST,
                "/api/groups".to_owned(),
                json!({"title":title,"lead":lead,"members":self.members,"spaceId":self.space}),
            )
        };
        self.saving = true;
        self.error = None;
        let pending = state
            .runtime()
            .spawn(async move { api.send_json::<Group>(method, &path, Some(&body)).await });
        cx.spawn_in(window, async move |editor, cx| {
            let result = pending.await;
            let _ = editor.update_in(cx, |this, window, cx| {
                this.saving = false;
                cx.notify();
                if this.connection != this.app.read(cx).connection_generation {
                    this.error = Some(SERVER_CHANGED.into());
                    return;
                }
                let group = match result {
                    Ok(Ok(group)) => group,
                    Ok(Err(err)) => {
                        this.error = Some(err.message);
                        return;
                    }
                    Err(_) => {
                        this.error = Some("Could not save the group. Try again.".into());
                        return;
                    }
                };
                let creating = this.original.is_none();
                let _ = this.owner.update(cx, |view, cx| {
                    if creating {
                        view.inspector = false;
                    }
                    view.selected = Some(group.id.clone());
                    if let Some(Ok(groups)) = &mut view.groups {
                        if let Some(old) = groups.iter_mut().find(|g| g.id == group.id) {
                            *old = group;
                        } else {
                            groups.push(group);
                        }
                    } else {
                        view.groups = Some(Ok(vec![group]));
                    }
                    view.reload(cx);
                    cx.notify();
                });
                window.close_dialog(cx);
                if creating {
                    this.app
                        .update(cx, |state, cx| state.navigate(NavSection::Groups, cx));
                }
            });
        })
        .detach();
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let state = self.app.read(cx);
        let spaces = state.spaces.list.clone();
        let current = self.space.clone();
        let label = current
            .as_ref()
            .map(|id| {
                spaces
                    .iter()
                    .find(|s| &s.id == id)
                    .map(|s| s.name.clone())
                    .unwrap_or_else(|| "Unavailable Space".into())
            })
            .unwrap_or_else(|| "No Space".into());
        let owner = cx.entity();
        let space = theme::select_button("group-space", label, &rush)
            .disabled(self.saving)
            .dropdown_menu(move |mut menu, _, _| {
                for (id, name) in std::iter::once((None, "No Space".to_string()))
                    .chain(spaces.iter().map(|s| (Some(s.id.clone()), s.name.clone())))
                {
                    let owner = owner.clone();
                    menu = menu.item(MenuItem::new(name).checked(id == current).on_click(
                        move |_, _, cx| {
                            owner.update(cx, |this, cx| {
                                this.space = id.clone();
                                cx.notify();
                            })
                        },
                    ));
                }
                menu
            });
        let members = state.agents.iter().map(|agent| {
            let id = agent.id.clone();
            let lead_id = id.clone();
            let selected = self.members.contains(&id);
            let lead = self.lead.as_ref() == Some(&id);
            h_flex()
                .w_full()
                .h(px(36.))
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .child(
                    theme::checkbox(format!("member-{id}"))
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .accessibility_label(agent.name.clone())
                        .checked(selected)
                        .disabled(self.saving)
                        .child(
                            h_flex()
                                .gap_2()
                                .min_w_0()
                                .items_center()
                                .child(render_bot_avatar(Some(agent), &id, 22., cx))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .type_size(TYPE_SECONDARY)
                                        .child(agent.name.clone()),
                                ),
                        )
                        .on_change(cx.listener(move |this, checked, _, cx| {
                            if *checked {
                                this.members.insert(id.clone());
                                this.lead.get_or_insert_with(|| id.clone());
                            } else {
                                this.members.remove(&id);
                                if this.lead.as_ref() == Some(&id) {
                                    this.lead = None;
                                }
                            }
                            cx.notify();
                        })),
                )
                .when(lead, |row| {
                    row.child(theme::tag("Lead", theme::TagTone::Neutral, &rush))
                })
                .when(selected && !lead, |row| {
                    row.child(
                        ghost_button(format!("lead-{lead_id}"))
                            .label("Make Lead")
                            .disabled(self.saving)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.lead = Some(lead_id.clone());
                                cx.notify();
                            })),
                    )
                })
        });
        let name_error = self.error.as_deref() == Some(NAME_REQUIRED)
            && self.title.read(cx).value().trim().is_empty();
        let max_height = (window.viewport_size().height - px(318.)).clamp(px(72.), px(252.));
        v_flex()
            .w_full()
            .gap_3()
            .child(theme::form_field(
                "Name",
                theme::field_invalid(
                    theme::field_control(Input::new(&self.title).disabled(self.saving), &rush),
                    name_error,
                    &rush,
                ),
                &rush,
            ))
            .when(name_error, |v| {
                v.child(theme::error_line(NAME_REQUIRED, &rush))
            })
            .child(
                v_flex()
                    .gap_1()
                    .child(theme::form_label("Members", &rush))
                    .child(theme::note(
                        "You’re included. Select bots and choose a lead.",
                        &rush,
                    ))
                    .child(
                        v_flex()
                            .id("group-members")
                            .max_h(max_height)
                            .overflow_y_scroll()
                            .children(members),
                    )
                    .when(
                        self.error.as_deref() == Some(LEAD_REQUIRED) && self.lead.is_none(),
                        |v| v.child(theme::error_line(LEAD_REQUIRED, &rush)),
                    ),
            )
            .when(state.plugins.view_enabled("space"), |col| {
                col.child(theme::form_field("Space (optional)", space, &rush))
            })
            .when_some(
                self.error
                    .as_deref()
                    .filter(|e| !matches!(*e, NAME_REQUIRED | LEAD_REQUIRED)),
                |v, msg| v.child(theme::error_line(msg, &rush)),
            )
    }
}
