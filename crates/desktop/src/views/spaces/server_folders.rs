//! Adding a Space on a server elsewhere: this computer's folder picker cannot see the server's
//! disk, so a dialog lists the server's folders, links the one shown, or clones a git repository
//! into it.
use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, WindowExt as _, h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::spaces::ServerFolders;
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme as _, RADIUS_SM, TYPE_MICRO, TYPE_SECONDARY, dialog_entrance, dialog_surface,
    field_control, ghost_button, primary_button, secondary_button, toolbar_title,
};

const DIALOG_WIDTH: f32 = 520.0;
const LIST_HEIGHT: f32 = 280.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Busy {
    Reading,
    Cloning,
}

pub(super) struct ServerFolderPicker {
    app_state: Entity<AppState>,
    folders: Option<ServerFolders>,
    busy: Option<Busy>,
    error: Option<String>,
    clone_input: Entity<InputState>,
    _clone_events: Subscription,
}

/// Opens the picker at the server user's home folder.
pub(super) fn open_server_folder_picker(
    app_state: Entity<AppState>,
    window: &mut Window,
    cx: &mut App,
) {
    let clone_input =
        cx.new(|cx| InputState::new(window, cx).placeholder("https://github.com/you/repo.git"));
    let picker = cx.new(|cx| {
        let events = cx.subscribe_in(
            &clone_input,
            window,
            |picker: &mut ServerFolderPicker, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => picker.clone_here(window, cx),
                InputEvent::Change if picker.error.take().is_some() => cx.notify(),
                _ => {}
            },
        );
        let mut picker = ServerFolderPicker {
            app_state,
            folders: None,
            busy: None,
            error: None,
            clone_input: clone_input.clone(),
            _clone_events: events,
        };
        picker.browse(None, cx);
        picker
    });
    window.open_dialog(cx, move |dialog, _, cx| {
        let rush = *cx.rush_theme();
        let view = picker.read(cx);
        let cloning = view.busy == Some(Busy::Cloning);
        let can_add = view.busy.is_none()
            && view
                .folders
                .as_ref()
                .is_some_and(|folders| folders.can_select_current);
        let add = picker.clone();
        let guard = picker.clone();
        dialog
            .title(toolbar_title(div()).child("Add a folder on the server"))
            .centered()
            .w(px(DIALOG_WIDTH))
            .child(picker.clone())
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button("server-folder-cancel")
                            .label("Cancel")
                            .disabled(cloning)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        primary_button("server-folder-add")
                            .label("Add this folder")
                            .disabled(!can_add)
                            .on_click(move |_, window, cx| {
                                add.update(cx, |picker, cx| picker.add_current(window, cx))
                            }),
                    ),
            )
            .close_button(!cloning)
            .on_cancel(move |_, _, cx| guard.read(cx).busy != Some(Busy::Cloning))
            .entrance(dialog_entrance())
            .map(|dialog| dialog_surface(dialog, &rush))
    });
}

impl ServerFolderPicker {
    fn browse(&mut self, path: Option<String>, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.error = Some("Connect to the server first.".into());
            return;
        };
        self.busy = Some(Busy::Reading);
        self.error = None;
        let picker = cx.weak_entity();
        self.app_state.update(cx, |state, cx| {
            state.spawn_tokio(
                cx,
                async move { api.browse_server_folders(path.as_deref()).await },
                move |_, result, cx| {
                    let _ = picker.update(cx, |picker, cx| {
                        picker.busy = None;
                        match result {
                            Ok(folders) => picker.folders = Some(folders),
                            Err(err) => picker.error = Some(err.message),
                        }
                        cx.notify();
                    });
                },
            );
        });
        cx.notify();
    }

    fn current(&self) -> Option<String> {
        self.folders.as_ref().map(|f| f.current_path.clone())
    }

    fn add_current(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self
            .folders
            .as_ref()
            .filter(|f| f.can_select_current && self.busy.is_none())
            .map(|f| f.current_path.clone())
        else {
            return;
        };
        self.app_state
            .update(cx, |state, cx| state.add_space(path, cx));
        window.close_dialog(cx);
    }

    fn clone_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let url = self.clone_input.read(cx).value().trim().to_owned();
        let Some(parent) = self.current() else {
            return;
        };
        if url.is_empty() {
            self.error = Some("Paste the address of a git repository.".into());
            cx.notify();
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.error = Some("Connect to the server first.".into());
            cx.notify();
            return;
        };
        self.busy = Some(Busy::Cloning);
        self.error = None;
        let picker = cx.weak_entity();
        let window = window.window_handle();
        self.app_state.update(cx, |state, cx| {
            state.spawn_tokio(
                cx,
                async move { api.clone_space(&url, &parent).await },
                move |state, result, cx| match result {
                    Ok(space) => {
                        state.space_added(space, cx);
                        let _ = window.update(cx, |_, window, cx| window.close_dialog(cx));
                    }
                    Err(err) => {
                        let _ = picker.update(cx, |picker, cx| {
                            picker.busy = None;
                            picker.error = Some(err.message);
                            cx.notify();
                        });
                    }
                },
            );
        });
        cx.notify();
    }
}

impl Render for ServerFolderPicker {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let busy = self.busy;
        let folders = self.folders.clone();
        let place = folders.as_ref().map(|f| f.current_path.clone());
        let parent = folders.as_ref().and_then(|f| f.parent_path.clone());
        let home = folders.as_ref().and_then(|f| f.home_path.clone());
        let rows = folders.map(|f| f.entries).unwrap_or_default();
        let list = v_flex()
            .id("server-folder-list")
            .h(px(LIST_HEIGHT))
            .overflow_y_scroll()
            .gap_0p5()
            .when(rows.is_empty() && busy.is_none(), |list| {
                list.child(
                    div()
                        .py_2()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text_subtle)
                        .child("No folders in here."),
                )
            })
            .children(rows.into_iter().enumerate().map(|(ix, folder)| {
                let path = folder.path.clone();
                h_flex()
                    .id(SharedString::from(format!("server-folder-{ix}")))
                    .h(px(30.0))
                    .px_2()
                    .gap_2()
                    .rounded(RADIUS_SM)
                    .cursor_pointer()
                    .hover(|s| s.bg(rush.item_raised))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.browse(Some(path.clone()), cx)),
                    )
                    .child(
                        Icon::new(KitIcon::Folder)
                            .size(px(14.0))
                            .text_color(rush.text_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(folder.name),
                    )
                    .when(folder.is_git_repo, |row| {
                        row.child(
                            div()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child("Git repository"),
                        )
                    })
            }));
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_1()
                    .items_center()
                    .child(
                        ghost_button("server-folder-up")
                            .icon(Icon::new(KitIcon::ArrowLeft).size(px(14.0)))
                            .tooltip("Enclosing folder")
                            .disabled(parent.is_none() || busy.is_some())
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.browse(parent.clone(), cx)),
                            ),
                    )
                    .child(
                        ghost_button("server-folder-home")
                            .icon(Icon::new(KitIcon::House).size(px(14.0)))
                            .tooltip("Home folder")
                            .disabled(home.is_none() || busy.is_some())
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.browse(home.clone(), cx)),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(TYPE_MICRO)
                            .font_family(MONO_FONT_FAMILY)
                            .text_color(rush.text_muted)
                            .child(place.unwrap_or_else(|| "Reading the server…".into())),
                    ),
            )
            .child(list)
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child("Or clone a git repository into this folder"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div().flex_1().child(
                                    field_control(Input::new(&self.clone_input))
                                        .aria_label("Git repository address")
                                        .disabled(busy.is_some()),
                                ),
                            )
                            .child(
                                secondary_button("server-folder-clone")
                                    .label(if busy == Some(Busy::Cloning) {
                                        "Cloning…"
                                    } else {
                                        "Clone repository"
                                    })
                                    .disabled(busy.is_some())
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.clone_here(window, cx)
                                    })),
                            ),
                    ),
            )
            .when_some(self.error.clone(), |view, err| {
                view.child(
                    div()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.danger)
                        .child(err),
                )
            })
    }
}
