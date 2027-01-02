//! The small dialogs Settings opens over a page to add or replace something: an API key (a
//! model provider's or a service's), one way of adding a ready-made connector, an MCP server
//! added by its address and changes to one, the OAuth client a sign-in asks for, and a coding
//! CLI's install or sign-in.
//!
//! Which dialog shows follows the page's own state (`connectors.panel`, `connectors.client_form`),
//! so an answer that arrives later (a save, or a sign-in asking for a client) opens, changes or
//! closes it. The dialog is drawn from the last kind shown, so it keeps its content while it
//! fades out.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Div, Entity, InteractiveElement as _, IntoElement, ParentElement,
    Stateful, StatefulInteractiveElement as _, Styled, Window, div, px,
};
use gpui_component::{
    Disableable as _, WindowExt as _, h_flex,
    input::{Input, InputState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::theme::logos::render_provider_logo;
use crate::theme::{
    ActiveRushTheme as _, DialogWidth, KeyboardStop as _, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    ThemeButton, destructive_button, dialog_footer, dialog_frame, error_line, field_area,
    field_control, field_invalid, form_field, form_label, ghost_button, primary_button,
    section_heading, segmented, toolbar_title,
};

use super::SettingsView;
use super::connectors::{
    ClientForm, Panel, ServerAuth, client_form_text, initial, is_ready_made, package_logo,
    packages, shown_name, text_mark,
};
use super::providers::{MODEL_KEYS, SERVICE_KEYS};
use crate::theme::TypeScale as _;

const TITLE_LOGO: f32 = 20.0;

/// A dialog Settings can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsDialog {
    AddSubscription,
    /// Add or replace the key saved under this credentials field.
    Key(&'static str),
    /// Choose how to add the package of this name (Gmail or Gmail read only).
    Package(String),
    /// Add a server by its address.
    Custom,
    /// Change the address or key of the server of this name.
    Edit(String),
    /// Confirm removing the connector or server of this name.
    Remove(String),
    /// Confirm undoing the bot run of this checkpoint.
    UndoRun(String),
    /// The OAuth client a connector's sign-in asks for.
    Client {
        connector: String,
        setup_url: Option<String>,
        issuer: Option<String>,
    },
}

/// What the page's state asks to show: an OAuth client request first, else the open panel.
pub fn wanted_dialog(panel: Option<&Panel>, client: Option<&ClientForm>) -> Option<SettingsDialog> {
    if let Some(form) = client {
        return Some(SettingsDialog::Client {
            connector: form.connector.clone(),
            setup_url: form.setup_url.clone(),
            issuer: form.issuer.clone(),
        });
    }
    Some(match panel? {
        Panel::Key(field) => SettingsDialog::Key(field),
        Panel::Package(name) => SettingsDialog::Package(name.clone()),
        Panel::Custom => SettingsDialog::Custom,
        Panel::Edit(name) => SettingsDialog::Edit(name.clone()),
    })
}

/// A row's name as a dialog's title writes it: "Web search" as "Web Search".
fn as_title(name: &str) -> String {
    let word = |word: &str| {
        let mut letters = word.chars();
        letters.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(letters).collect()
        })
    };
    name.split(' ').map(word).collect::<Vec<String>>().join(" ")
}

/// A key's wording: the dialog title, the field's label and the line under it.
pub fn key_text(field: &str, replacing: bool) -> (String, String, String) {
    let (name, service, does) = SERVICE_KEYS
        .iter()
        .find(|tool| tool.0 == field)
        .map(|(_, title, service, does)| (*title, *service, *does))
        .or_else(|| {
            MODEL_KEYS
                .iter()
                .find(|key| key.0 == field)
                .map(|(_, name, does)| (*name, *name, *does))
        })
        .unwrap_or(("API Key", "Service", ""));
    if replacing {
        (
            format!("Replace {name} Key"),
            format!("New {service} API key"),
            "It replaces the saved key.".to_owned(),
        )
    } else {
        (
            format!("Add {}", as_title(name)),
            format!("{service} API key"),
            does.to_owned(),
        )
    }
}

/// A package option's name inside its own dialog: the full preset reads "Full access", one
/// named "Gmail (read only)" reads "Read only".
pub fn option_title(package_label: &str, preset_label: &str) -> String {
    if preset_label == package_label {
        return "Full access".to_owned();
    }
    let rest = preset_label
        .strip_prefix(package_label)
        .map(|rest| {
            rest.trim()
                .trim_start_matches('(')
                .trim_end_matches(')')
                .trim()
        })
        .filter(|rest| !rest.is_empty());
    match rest {
        Some(rest) => {
            let mut chars = rest.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
        None => preset_label.to_owned(),
    }
}

/// The parts of the dialog for one frame.
struct Parts {
    title: AnyElement,
    body: AnyElement,
    footer: AnyElement,
}

impl SettingsView {
    /// Opens, changes or closes the dialog to match the page's state. Runs every render;
    /// opening and closing wait until the frame is drawn.
    pub(super) fn sync_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let wanted = self
            .connectors
            .confirm_remove
            .clone()
            .map(SettingsDialog::Remove)
            .or_else(|| {
                self.sandbox
                    .confirm_undo
                    .clone()
                    .map(SettingsDialog::UndoRun)
            })
            .or_else(|| {
                self.add_subscription
                    .as_ref()
                    .map(|_| SettingsDialog::AddSubscription)
            })
            .or_else(|| {
                wanted_dialog(
                    self.connectors.panel.as_ref(),
                    self.connectors.client_form.as_ref(),
                )
            });
        match wanted {
            Some(kind) => {
                let opening = !self.dialog_open;
                let changed = self.dialog_kind.as_ref() != Some(&kind);
                self.dialog_kind = Some(kind);
                if opening {
                    self.dialog_open = true;
                    let settings = cx.entity();
                    cx.defer_in(window, move |this, window, cx| {
                        open_dialog(settings, window, cx);
                        this.focus_dialog_field(window, cx);
                    });
                } else if changed {
                    cx.defer_in(window, |this, window, cx| {
                        this.focus_dialog_field(window, cx)
                    });
                }
            }
            None if self.dialog_open => {
                self.dialog_open = false;
                cx.defer_in(window, |_, window, cx| window.close_dialog(cx));
            }
            None => {}
        }
    }

    fn focus_dialog_field(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.dialog_kind {
            Some(SettingsDialog::AddSubscription) => {
                if let Some(form) = &self.add_subscription {
                    form.input.update(cx, |input, cx| input.focus(window, cx));
                }
            }
            Some(SettingsDialog::Key(field)) => {
                if let Some(input) = self.credential_inputs.get(*field) {
                    input.update(cx, |input, cx| input.focus(window, cx));
                }
            }
            Some(SettingsDialog::Custom) => {
                let input = self.connectors.name_input.clone();
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            Some(SettingsDialog::Edit(_)) => {
                let input = self.connectors.url_input.clone();
                input.update(cx, |input, cx| input.focus(window, cx));
            }
            _ => {}
        }
    }

    /// × , Escape or the backdrop closed the dialog: forget what it was for and what was typed.
    pub(super) fn dialog_closed(&mut self, cx: &mut Context<Self>) {
        self.dialog_open = false;
        self.add_subscription = None;
        match &self.connectors.panel {
            Some(Panel::Key(field)) => self
                .pending_clear_credential_inputs
                .push((*field).to_owned()),
            Some(Panel::Custom | Panel::Edit(_)) => self.connectors.clear_server_inputs = true,
            _ => {}
        }
        self.connectors.panel = None;
        self.connectors.client_form = None;
        self.connectors.confirm_remove = None;
        self.sandbox.confirm_undo = None;
        if self
            .connectors
            .feedback
            .as_ref()
            .is_some_and(|(_, bad)| *bad)
        {
            self.connectors.feedback = None;
        }
        if self
            .credentials_feedback
            .as_ref()
            .is_some_and(|(_, bad)| *bad)
        {
            self.credentials_feedback = None;
        }
        cx.notify();
    }

    fn dialog_busy(&self) -> bool {
        match self.dialog_kind {
            Some(SettingsDialog::AddSubscription) => self.subscription_sign_in_busy,
            Some(SettingsDialog::Key(_)) => self.saving_credentials,
            Some(SettingsDialog::UndoRun(_)) => self.sandbox.busy,
            Some(_) => self.connectors.busy,
            None => false,
        }
    }

    /// Enter in the dialog: its main button, when it may be pressed.
    fn dialog_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialog_busy() || !self.dialog_open {
            return;
        }
        match self.dialog_kind.clone() {
            Some(SettingsDialog::AddSubscription) => self.submit_add_subscription(window, cx),
            Some(SettingsDialog::Key(field)) => {
                if self.key_typed(field, cx) {
                    self.save_credential_field(field, false, Some(window), cx);
                }
            }
            Some(SettingsDialog::Package(name)) => self.add_chosen_preset(&name, cx),
            Some(SettingsDialog::Custom) => self.add_custom(window, cx),
            Some(SettingsDialog::Edit(name)) => self.save_server_edit(name, false, cx),
            Some(SettingsDialog::Client { .. }) => self.save_client_and_sign_in(window, cx),
            // Enter never removes or rolls back: only the explicit button does.
            Some(SettingsDialog::Remove(_) | SettingsDialog::UndoRun(_)) | None => {}
        }
    }

    fn key_typed(&self, field: &str, cx: &App) -> bool {
        self.credential_inputs
            .get(field)
            .is_some_and(|input| !input.read(cx).value().trim().is_empty())
    }

    fn add_chosen_preset(&mut self, name: &str, cx: &mut Context<Self>) {
        let chosen = packages(&self.connectors.presets)
            .into_iter()
            .find(|p| p.name == name)
            .and_then(|p| p.variants.get(self.connectors.package_choice).cloned());
        if let Some(preset) = chosen {
            self.add_preset(preset, cx);
        }
    }

    fn dialog_parts(&mut self, cx: &mut Context<Self>) -> Option<Parts> {
        let rush = *cx.rush_theme();
        let kind = self.dialog_kind.clone()?;
        Some(match kind {
            SettingsDialog::AddSubscription => self.add_subscription_parts(&rush, cx)?,
            SettingsDialog::Key(field) => self.key_parts(field, &rush, cx),
            SettingsDialog::Package(name) => self.package_parts(&name, &rush, cx)?,
            SettingsDialog::Custom => self.custom_parts(&rush, cx),
            SettingsDialog::Edit(name) => self.edit_parts(&name, &rush, cx)?,
            SettingsDialog::Remove(name) => self.remove_parts(&name, &rush, cx)?,
            SettingsDialog::UndoRun(id) => self.undo_run_parts(&id, &rush, cx)?,
            SettingsDialog::Client {
                connector,
                setup_url,
                issuer,
            } => self.client_parts(&connector, setup_url, issuer.as_deref(), &rush, cx),
        })
    }

    fn add_subscription_parts(&self, rush: &RushTheme, cx: &mut Context<Self>) -> Option<Parts> {
        let form = self.add_subscription.as_ref()?;
        let busy = self.subscription_sign_in_busy;
        let ready = self.app_state.read(cx).server_status.is_ready();
        let field = field_invalid(
            field_control(Input::new(&form.input), rush),
            form.name_error.is_some(),
            rush,
        )
        .disabled(busy);
        let body = form_field("Account name", field, rush)
            .child(match form.name_error {
                Some(reason) => error_line(reason, rush),
                None => note_line(
                    "Use a name you’ll recognize when choosing a model.".to_owned(),
                    rush,
                ),
            })
            .children(form.error.as_ref().map(|message| error_line(message, rush)));
        let footer = dialog_footer()
            .child(self.cancel_button("account-cancel", busy, cx))
            .child(
                main_button(
                    "account-start",
                    if busy { "Starting…" } else { "Sign In" },
                    busy || !ready,
                )
                .on_click(cx.listener(|this, _, window, cx| this.dialog_submit(window, cx))),
            );
        Some(Parts {
            title: dialog_title(
                logo(form.provider.kind, rush, cx),
                format!("Add a {} Account", form.provider.subscription),
            ),
            body: body.into_any_element(),
            footer: footer.into_any_element(),
        })
    }

    fn key_parts(
        &mut self,
        field: &'static str,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Parts {
        let replacing = self.key_saved(field);
        let (title, label, note) = key_text(field, replacing);
        let saving = self.saving_credentials;
        let server_ready = self.app_state.read(cx).server_status.is_ready();
        let typed = self.key_typed(field, cx);
        let error = self
            .credentials_feedback
            .as_ref()
            .filter(|(_, bad)| *bad)
            .map(|(message, _)| message.clone());
        let field_block = v_flex()
            .w_full()
            .gap_1p5()
            .child(form_label(label, rush))
            .children(self.credential_inputs.get(field).map(|input| {
                field_control(Input::new(input), rush)
                    .mask_toggle()
                    .disabled(saving)
            }))
            .child(match error {
                Some(error) => error_line(&error, rush),
                None => note_line(note, rush),
            });
        let sign_in_instead = (field == "openrouter_api_key" && !replacing).then(|| {
            ghost_button("dialog-openrouter-oauth")
                .label("Sign In with OpenRouter")
                .icon(KitIcon::ExternalLink)
                .disabled(self.oauth_busy || !server_ready || saving)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.connectors.panel = None;
                    this.start_openrouter_oauth(cx);
                    cx.notify();
                }))
        });
        let footer = h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .children(sign_in_instead)
            .child(div().flex_1())
            .child(
                crate::theme::cancel_button("dialog-key-cancel")
                    .disabled(saving)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.dialog_closed(cx);
                        window.close_dialog(cx);
                    })),
            )
            .child(
                main_button(
                    "dialog-key-save",
                    if saving { "Saving…" } else { "Save Key" },
                    !typed || saving || !server_ready,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.save_credential_field(field, false, Some(window), cx);
                })),
            );
        Parts {
            title: dialog_title(logo(field, rush, cx), title),
            body: field_block.into_any_element(),
            footer: footer.into_any_element(),
        }
    }

    fn package_parts(
        &mut self,
        name: &str,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<Parts> {
        let package = packages(&self.connectors.presets)
            .into_iter()
            .find(|p| p.name == name)?;
        let busy = self.connectors.busy;
        let choice = self
            .connectors
            .package_choice
            .min(package.variants.len().saturating_sub(1));
        let options = package.variants.iter().enumerate().map(|(idx, preset)| {
            let selected = idx == choice;
            option_row(
                idx,
                option_title(&package.label, &preset.label),
                preset.description.clone(),
                selected,
                rush,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.connectors.package_choice = idx;
                cx.notify();
            }))
            .into_any_element()
        });
        let body = v_flex()
            .w_full()
            .gap_2()
            .child(note_line("Choose what bots may do.".to_owned(), rush))
            .child(crate::theme::grouped_rows(options, rush))
            .children(self.connector_error().map(|error| error_line(&error, rush)));
        let add_name = name.to_owned();
        let footer = h_flex()
            .w_full()
            .items_center()
            .justify_end()
            .gap_2()
            .child(self.cancel_button("dialog-package-cancel", busy, cx))
            .child(
                main_button(
                    "dialog-package-add",
                    if busy {
                        "Adding…".to_owned()
                    } else {
                        format!("Add {}", package.label)
                    },
                    busy,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.add_chosen_preset(&add_name, cx);
                })),
            );
        Some(Parts {
            title: dialog_title(
                package_logo(&package.name, TITLE_LOGO, rush, cx),
                format!("Add {}", package.label),
            ),
            body: body.into_any_element(),
            footer: footer.into_any_element(),
        })
    }

    fn custom_parts(&mut self, rush: &RushTheme, cx: &mut Context<Self>) -> Parts {
        let busy = self.connectors.busy;
        let auth = self.connectors.custom_auth;
        let settings = cx.entity();
        let auth_choice = segmented(
            "dialog-custom-auth",
            &[
                (ServerAuth::None, "None"),
                (ServerAuth::OAuth, "Browser"),
                (ServerAuth::Key, "API Key"),
            ],
            auth,
            rush,
            move |chosen, _, cx| {
                settings.update(cx, |this, cx| {
                    this.connectors.custom_auth = chosen;
                    cx.notify();
                });
            },
        )
        .fill(true)
        .disabled(busy);
        let auth_note = match auth {
            ServerAuth::None => "It is open, such as a server on this computer.",
            ServerAuth::OAuth => "You sign in through your browser once it is added.",
            ServerAuth::Key => "Sent with every request as a Bearer token.",
        };
        // After a save stopped on an empty field, each still-empty field shows it.
        let missing =
            self.connector_error().as_deref() == Some(super::connectors::NAME_AND_ADDRESS_MISSING);
        let empty = |input: &Entity<InputState>| input.read(cx).value().trim().is_empty();
        let name_missing = missing && empty(&self.connectors.name_input);
        let url_missing = missing && empty(&self.connectors.url_input);
        let body = v_flex()
            .w_full()
            .gap_3()
            .child(form_field(
                "Name",
                field_invalid(
                    field_control(Input::new(&self.connectors.name_input), rush).disabled(busy),
                    name_missing,
                    rush,
                ),
                rush,
            ))
            .child(
                v_flex()
                    .gap_1p5()
                    .child(form_label("Address", rush))
                    .child(field_invalid(
                        field_control(Input::new(&self.connectors.url_input), rush).disabled(busy),
                        url_missing,
                        rush,
                    ))
                    .child(note_line(
                        "The server's MCP address over HTTP.".to_owned(),
                        rush,
                    )),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(form_label("Sign-in", rush))
                    .child(auth_choice)
                    .when(auth == ServerAuth::Key, |this| {
                        this.child(
                            field_control(Input::new(&self.connectors.key_input), rush)
                                .mask_toggle()
                                .disabled(busy),
                        )
                    })
                    .child(note_line(auth_note.to_owned(), rush)),
            )
            .children(self.connector_error().map(|error| error_line(&error, rush)));
        let footer = h_flex()
            .w_full()
            .items_center()
            .justify_end()
            .gap_2()
            .child(self.cancel_button("dialog-custom-cancel", busy, cx))
            .child(
                main_button(
                    "dialog-custom-add",
                    if busy { "Adding…" } else { "Add Server" },
                    busy,
                )
                .on_click(cx.listener(|this, _, window, cx| this.add_custom(window, cx))),
            );
        Parts {
            title: dialog_title(
                text_mark("MCP".to_owned(), TITLE_LOGO, 0.3, rush),
                "Add an MCP Server".to_owned(),
            ),
            body: body.into_any_element(),
            footer: footer.into_any_element(),
        }
    }

    /// Changes to a server added by its address: its address, and its key unless it signs in
    /// through the browser.
    fn edit_parts(
        &mut self,
        name: &str,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<Parts> {
        let server = self.connectors.connector(name)?.clone();
        let busy = self.connectors.busy;
        let address_note = if server.oauth {
            "A new address asks you to sign in again."
        } else {
            "Bots reconnect to the new address."
        };
        let mut body = v_flex().w_full().gap_3().child(
            v_flex()
                .gap_1p5()
                .child(form_label("Address", rush))
                .child(field_control(Input::new(&self.connectors.url_input), rush).disabled(busy))
                .child(note_line(address_note.to_owned(), rush)),
        );
        if !server.oauth {
            body = body.child(
                v_flex()
                    .gap_1p5()
                    .child(form_label("API key", rush))
                    .child(
                        field_control(Input::new(&self.connectors.key_input), rush)
                            .mask_toggle()
                            .disabled(busy),
                    )
                    .child(note_line(
                        if server.header {
                            "A key is saved. Paste a new one to replace it.".to_owned()
                        } else {
                            "Only if the server asks for one. Sent as a Bearer token.".to_owned()
                        },
                        rush,
                    )),
            );
        }
        let body = body.children(self.connector_error().map(|error| error_line(&error, rush)));
        let drop_key = (server.header && !server.oauth).then(|| {
            let target = server.name.clone();
            ghost_button("dialog-edit-drop-key")
                .label("Remove Key")
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.save_server_edit(target.clone(), true, cx);
                }))
        });
        let target = server.name.clone();
        let footer = h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .children(drop_key)
            .child(div().flex_1())
            .child(self.cancel_button("dialog-edit-cancel", busy, cx))
            .child(
                main_button(
                    "dialog-edit-save",
                    if busy { "Saving…" } else { "Save" },
                    busy,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.save_server_edit(target.clone(), false, cx);
                })),
            );
        Some(Parts {
            title: dialog_title(
                text_mark(initial(&server.name), TITLE_LOGO, 0.45, rush),
                format!("Edit {}", server.name),
            ),
            body: body.into_any_element(),
            footer: footer.into_any_element(),
        })
    }

    /// The confirmation before a connector or server goes: what goes with it, Cancel, and the
    /// red action.
    fn remove_parts(
        &mut self,
        name: &str,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<Parts> {
        let connector = self.connectors.connector(name)?;
        let ready_made = is_ready_made(connector, &self.connectors.presets);
        let (action, shown) = if ready_made {
            (
                "Remove Connector",
                shown_name(connector, &self.connectors.presets),
            )
        } else {
            ("Remove Server", connector.name.clone())
        };
        let what_goes = if connector.signed_in {
            "Its sign-in is revoked and its tools go away."
        } else {
            "Its tools go away."
        };
        let busy = self.connectors.busy;
        let target = name.to_owned();
        let body = v_flex()
            .w_full()
            .gap_3()
            .child(div().prose_size(TYPE_SECONDARY).child(what_goes))
            .children(self.connector_error().map(|error| error_line(&error, rush)));
        let footer = dialog_footer()
            .child(self.cancel_button("dialog-remove-cancel", busy, cx))
            .child(
                destructive_button("dialog-remove-confirm")
                    .label(action)
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.remove_connector(target.clone(), cx);
                    })),
            );
        Some(Parts {
            title: dialog_title(
                package_logo(name, TITLE_LOGO, rush, cx),
                format!("Remove {shown}?"),
            ),
            body: body.into_any_element(),
            footer: footer.into_any_element(),
        })
    }

    /// The confirmation before a run is undone: what changes, Cancel, and the red action.
    fn undo_run_parts(
        &mut self,
        id: &str,
        _rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<Parts> {
        let checkpoint = self
            .sandbox
            .checkpoints
            .as_ref()
            .and_then(|list| list.as_ref().ok())
            .and_then(|list| list.iter().find(|c| c.id == id))?;
        let bot = checkpoint.bot_id.clone();
        let repo = super::sandbox::repo_name(&checkpoint.repo).to_owned();
        let busy = self.sandbox.busy;
        let target = id.to_owned();
        let body = div().prose_size(TYPE_SECONDARY).child(format!(
            "The files in {repo} go back to how they were before {bot}'s run. Files it \
                 added are removed; its commits stay."
        ));
        let footer = dialog_footer()
            .child(self.cancel_button("dialog-undo-cancel", busy, cx))
            .child(
                destructive_button("dialog-undo-confirm")
                    .label("Undo Run")
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.undo_checkpoint(target.clone(), cx);
                    })),
            );
        Some(Parts {
            title: crate::theme::dialog_title(format!("Undo {bot}'s run?"))
                .mr_6()
                .into_any_element(),
            body: body.into_any_element(),
            footer: footer.into_any_element(),
        })
    }

    fn client_parts(
        &mut self,
        connector: &str,
        setup_url: Option<String>,
        issuer: Option<&str>,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Parts {
        let busy = self.connectors.busy;
        let (explain, setup_label) = client_form_text(issuer);
        let shown = self
            .connectors
            .list
            .as_ref()
            .and_then(|list| list.as_ref().ok())
            .and_then(|list| list.iter().find(|c| c.name == connector))
            .map_or_else(
                || connector.to_owned(),
                |c| shown_name(c, &self.connectors.presets),
            );
        let body = v_flex()
            .w_full()
            .gap_2()
            .child(note_line(explain.to_owned(), rush))
            .child(field_area(&self.connectors.client_input, rush))
            .children(self.connector_error().map(|error| error_line(&error, rush)));
        let footer = h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .children(setup_url.map(|url| {
                ghost_button("dialog-client-setup")
                    .label(setup_label)
                    .icon(KitIcon::ExternalLink)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.app_state.update(cx, |s, _| s.open_external_url(&url));
                    }))
            }))
            .child(div().flex_1())
            .child(self.cancel_button("dialog-client-cancel", busy, cx))
            .child(
                main_button(
                    "dialog-client-save",
                    if busy {
                        "Saving…"
                    } else {
                        "Save and Sign In"
                    },
                    busy,
                )
                .on_click(
                    cx.listener(|this, _, window, cx| this.save_client_and_sign_in(window, cx)),
                ),
            );
        Parts {
            title: dialog_title(
                package_logo(connector, TITLE_LOGO, rush, cx),
                format!("Set Up Sign-In for {shown}"),
            ),
            body: body.into_any_element(),
            footer: footer.into_any_element(),
        }
    }

    fn cancel_button(&self, id: &'static str, busy: bool, cx: &mut Context<Self>) -> ThemeButton {
        crate::theme::cancel_button(id)
            .disabled(busy)
            .on_click(cx.listener(|this, _, window, cx| {
                this.dialog_closed(cx);
                window.close_dialog(cx);
            }))
    }

    /// The last connector change's error, shown in the dialog that made it.
    fn connector_error(&self) -> Option<String> {
        self.connectors
            .feedback
            .as_ref()
            .filter(|(_, bad)| *bad)
            .map(|(message, _)| message.clone())
    }
}

fn open_dialog(settings: Entity<SettingsView>, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let Some(parts) = settings.update(cx, |view, cx| view.dialog_parts(cx)) else {
            return dialog;
        };
        let guard = settings.clone();
        let ok = settings.clone();
        let closed = settings.clone();
        dialog_frame(
            crate::theme::titled(dialog, parts.title),
            DialogWidth::Medium,
            cx,
        )
        .child(parts.body)
        .footer(parts.footer)
        // Every one of them has its Cancel or Done.
        .close_button(false)
        // A save or add in flight keeps the dialog open, so its answer is never lost.
        .on_cancel(move |_, _, cx| !guard.read(cx).dialog_busy())
        .on_ok(move |_, window, cx| {
            ok.update(cx, |view, cx| view.dialog_submit(window, cx));
            false
        })
        .on_close(move |_, _, cx| closed.update(cx, |view, cx| view.dialog_closed(cx)))
    });
}

/// A dialog's one main button, at the end of its footer.
fn main_button(
    id: &'static str,
    label: impl Into<gpui::SharedString>,
    disabled: bool,
) -> ThemeButton {
    primary_button(id).label(label).disabled(disabled)
}

fn dialog_title(logo: AnyElement, title: String) -> AnyElement {
    h_flex()
        .mr_6()
        .min_w_0()
        .items_center()
        .gap_2()
        .child(logo)
        .child(toolbar_title(div()).min_w_0().truncate().child(title))
        .into_any_element()
}

fn logo(field: &str, rush: &RushTheme, cx: &App) -> AnyElement {
    render_provider_logo(field, TITLE_LOGO, cx)
        .unwrap_or_else(|| package_logo(field, TITLE_LOGO, rush, cx))
}

fn note_line(text: String, rush: &RushTheme) -> gpui::Div {
    div()
        .type_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text)
}

/// One way of adding a package: a radio mark, its name and what it lets bots do.
fn option_row(
    idx: usize,
    title: String,
    detail: String,
    selected: bool,
    rush: &RushTheme,
) -> Stateful<Div> {
    let focused = rush.fill;
    h_flex()
        .id(("dialog-option", idx))
        .w_full()
        .py_2p5()
        .gap_3()
        .items_start()
        .cursor_pointer()
        .keyboard_stop()
        .focus_visible(move |s| s.bg(focused))
        .child(
            div()
                .mt(px(1.0))
                .size(px(16.0))
                .flex_shrink_0()
                .rounded_full()
                .border_1()
                .border_color(if selected {
                    rush.accent
                } else {
                    rush.border_strong
                })
                .flex()
                .items_center()
                .justify_center()
                .when(selected, |mark| {
                    mark.child(div().size(px(8.0)).rounded_full().bg(rush.accent))
                }),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    section_heading(div())
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(title),
                )
                .child(note_line(detail, rush)),
        )
}
