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
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, Window, div, px,
};
use gpui_component::{
    Disableable as _, IconName, WindowExt as _, h_flex,
    input::{Input, InputState},
    v_flex,
};

use crate::brand_logos::render_provider_logo;
use crate::theme::{
    ActiveRushTheme as _, DialogWidth, KeyboardStop as _, RADIUS_MD, RushTheme, SmoothDiv,
    SmoothHoverExt as _, TYPE_MICRO, TYPE_SECONDARY, ThemeButton, destructive_button,
    dialog_footer, dialog_frame, error_line, field_area, field_control, field_invalid, form_field,
    form_label, ghost_button, primary_button, section_heading, segmented, toolbar_title,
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
    /// Move data between servers, while it is in front.
    MoveData,
    /// Save chats as JSON Lines.
    ExportChats,
    /// Confirm removing the connector or server of this name.
    Remove(String),
    /// Confirm undoing the bot run of this checkpoint.
    UndoRun(String),
    /// Confirm deleting a goal routine or Board follow-up.
    DeleteBackgroundItem(super::background::ConfirmDeleteTarget),
    /// Confirm applying a tuned eval candidate to the live bot.
    EvalApply {
        run_id: String,
        iteration: i64,
        label: String,
    },
    /// Confirm rolling back an applied eval tuning version.
    EvalRollback {
        version_id: String,
        label: String,
    },
    /// Confirm installing the coding CLI of this id.
    CliInstall(String),
    /// How to sign in to the coding CLI of this id.
    CliSignIn(String),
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
        let moving = self.move_data.as_ref().is_some_and(|data| !data.background);
        let wanted = moving
            .then_some(SettingsDialog::MoveData)
            .or_else(|| {
                self.export_chats
                    .as_ref()
                    .map(|_| SettingsDialog::ExportChats)
            })
            .or_else(|| {
                self.connectors
                    .confirm_remove
                    .clone()
                    .map(SettingsDialog::Remove)
            })
            .or_else(|| {
                self.sandbox
                    .confirm_undo
                    .clone()
                    .map(SettingsDialog::UndoRun)
            })
            .or_else(|| {
                self.background
                    .confirm_delete
                    .clone()
                    .map(SettingsDialog::DeleteBackgroundItem)
            })
            .or_else(|| {
                self.evals
                    .confirm_apply
                    .clone()
                    .map(|(run_id, iteration, label)| SettingsDialog::EvalApply {
                        run_id,
                        iteration,
                        label,
                    })
            })
            .or_else(|| {
                self.evals
                    .confirm_rollback
                    .clone()
                    .map(|(version_id, label)| SettingsDialog::EvalRollback { version_id, label })
            })
            .or_else(|| {
                self.cli_dialog.clone().map(|dialog| match dialog {
                    super::cli_install::CliDialog::Install(id) => SettingsDialog::CliInstall(id),
                    super::cli_install::CliDialog::SignIn(id) => SettingsDialog::CliSignIn(id),
                })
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
        self.export_chats = None;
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
        self.background.confirm_delete = None;
        self.evals.confirm_apply = None;
        self.evals.confirm_rollback = None;
        self.cli_dialog = None;
        self.cli_command_copied = false;
        self.stop_cli_sign_in(cx);
        if self.move_data.as_ref().is_some_and(|data| !data.background) {
            self.close_move_data(cx);
        }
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
            Some(SettingsDialog::DeleteBackgroundItem(_)) => self.background.busy,
            Some(SettingsDialog::EvalApply { .. } | SettingsDialog::EvalRollback { .. }) => {
                self.evals.busy
            }
            Some(SettingsDialog::MoveData) => self.move_data.as_ref().is_some_and(|d| d.running()),
            Some(SettingsDialog::ExportChats) => {
                self.export_chats.as_ref().is_some_and(|e| e.saving())
            }
            Some(SettingsDialog::CliInstall(_) | SettingsDialog::CliSignIn(_)) => false,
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
            Some(SettingsDialog::CliInstall(id)) => self.confirm_cli_install(id, cx),
            Some(SettingsDialog::ExportChats) => {
                if self
                    .export_chats
                    .as_ref()
                    .is_some_and(|e| matches!(e.phase, super::export_chats::Phase::Saved { .. }))
                {
                    self.dialog_closed(cx);
                    window.close_dialog(cx);
                } else {
                    self.start_export_chats(cx);
                }
            }
            Some(SettingsDialog::CliSignIn(id)) => {
                if self.signs_in_from_app(&id) {
                    self.cli_sign_in_main(id, window, cx);
                } else {
                    self.check_cli_sign_in(cx);
                }
            }
            // Enter never removes or applies/rolls back: only the explicit button does.
            Some(
                SettingsDialog::MoveData
                | SettingsDialog::Remove(_)
                | SettingsDialog::UndoRun(_)
                | SettingsDialog::DeleteBackgroundItem(_)
                | SettingsDialog::EvalApply { .. }
                | SettingsDialog::EvalRollback { .. },
            )
            | None => {}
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
            SettingsDialog::DeleteBackgroundItem(target) => {
                self.delete_background_target_parts(target, &rush, cx)?
            }
            SettingsDialog::EvalApply {
                run_id,
                iteration,
                label,
            } => self.eval_apply_parts(&run_id, iteration, &label, cx),
            SettingsDialog::EvalRollback { version_id, label } => {
                self.eval_rollback_parts(&version_id, &label, cx)
            }
            SettingsDialog::CliInstall(id) => self.cli_parts(&id, true, &rush, cx)?,
            SettingsDialog::CliSignIn(id) if self.signs_in_from_app(&id) => {
                self.cli_sign_in_parts(&id, &rush, cx)?
            }
            SettingsDialog::CliSignIn(id) => self.cli_parts(&id, false, &rush, cx)?,
            SettingsDialog::MoveData => {
                let (body, footer) = super::move_data::move_dialog_content(self, &rush, cx)?;
                Parts {
                    title: crate::theme::dialog_title("Move Data")
                        .mr_6()
                        .into_any_element(),
                    body,
                    footer,
                }
            }
            SettingsDialog::ExportChats => {
                let (body, footer) = super::export_chats::export_dialog_content(self, &rush, cx)?;
                Parts {
                    title: crate::theme::dialog_title("Export Chats")
                        .mr_6()
                        .into_any_element(),
                    body,
                    footer,
                }
            }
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
            field_control(Input::new(&form.input)),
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
                field_control(Input::new(input))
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
                .icon(IconName::ExternalLink)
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
        });
        let body = v_flex()
            .w_full()
            .gap_2()
            .child(note_line("Choose what bots may do.".to_owned(), rush))
            .children(options)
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
                    field_control(Input::new(&self.connectors.name_input)).disabled(busy),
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
                        field_control(Input::new(&self.connectors.url_input)).disabled(busy),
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
                            field_control(Input::new(&self.connectors.key_input))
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
                .child(field_control(Input::new(&self.connectors.url_input)).disabled(busy))
                .child(note_line(address_note.to_owned(), rush)),
        );
        if !server.oauth {
            body = body.child(
                v_flex()
                    .gap_1p5()
                    .child(form_label("API key", rush))
                    .child(
                        field_control(Input::new(&self.connectors.key_input))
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

    fn delete_background_target_parts(
        &mut self,
        target: super::background::ConfirmDeleteTarget,
        _rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<Parts> {
        let (title, label) = match &target {
            super::background::ConfirmDeleteTarget::GoalLoop(id) => {
                let name = self
                    .background
                    .goal_loops
                    .as_ref()
                    .and_then(|list| list.as_ref().ok())
                    .and_then(|list| list.iter().find(|g| g.id == *id))
                    .map(|g| format!("\"{}\"", g.name))
                    .unwrap_or_else(|| "this goal".to_owned());
                ("Delete goal?", name)
            }
            super::background::ConfirmDeleteTarget::FollowUp(id) => {
                let name = self
                    .background
                    .follow_ups
                    .as_ref()
                    .and_then(|list| list.as_ref().ok())
                    .and_then(|list| list.iter().find(|g| g.id == *id))
                    .map(|g| format!("follow-up for \"{}\"", g.display_title()))
                    .unwrap_or_else(|| "this follow-up".to_owned());
                ("Delete follow-up?", name)
            }
        };
        let busy = self.background.busy;
        let body = div()
            .prose_size(TYPE_SECONDARY)
            .child(format!("Delete {label} and its history?"));
        let footer = dialog_footer()
            .child(self.cancel_button("dialog-goal-delete-cancel", busy, cx))
            .child(
                destructive_button("dialog-goal-delete-confirm")
                    .label("Delete")
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.delete_background_target(target.clone(), cx);
                    })),
            );
        Some(Parts {
            title: crate::theme::dialog_title(title).mr_6().into_any_element(),
            body: body.into_any_element(),
            footer: footer.into_any_element(),
        })
    }

    fn eval_apply_parts(
        &mut self,
        run_id: &str,
        iteration: i64,
        label: &str,
        cx: &mut Context<Self>,
    ) -> Parts {
        let busy = self.evals.busy;
        let run_owned = run_id.to_owned();
        let body = div().prose_size(TYPE_SECONDARY).child(format!(
            "Update live bot configuration ({label}). The current text will be saved in version \
             history so you can roll back anytime."
        ));
        let footer = dialog_footer()
            .child(self.cancel_button("dialog-eval-apply-cancel", busy, cx))
            .child(
                main_button("dialog-eval-apply-confirm", "Apply to Bot", busy).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.confirm_apply_eval_run(run_owned.clone(), iteration, cx);
                    }),
                ),
            );
        Parts {
            title: crate::theme::dialog_title("Apply tuned prompt?")
                .mr_6()
                .into_any_element(),
            body: body.into_any_element(),
            footer: footer.into_any_element(),
        }
    }

    fn eval_rollback_parts(
        &mut self,
        version_id: &str,
        label: &str,
        cx: &mut Context<Self>,
    ) -> Parts {
        let busy = self.evals.busy;
        let ver_owned = version_id.to_owned();
        let body = div().prose_size(TYPE_SECONDARY).child(format!(
            "Restore {label} to the exact text saved before this eval version was applied."
        ));
        let footer = dialog_footer()
            .child(self.cancel_button("dialog-eval-rollback-cancel", busy, cx))
            .child(
                destructive_button("dialog-eval-rollback-confirm")
                    .label("Rollback")
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm_rollback_eval_version(ver_owned.clone(), cx);
                    })),
            );
        Parts {
            title: crate::theme::dialog_title("Roll back prompt version?")
                .mr_6()
                .into_any_element(),
            body: body.into_any_element(),
            footer: footer.into_any_element(),
        }
    }

    /// Install closes the dialog and runs in the CLI's row.
    fn confirm_cli_install(&mut self, id: String, cx: &mut Context<Self>) {
        self.cli_dialog = None;
        self.start_cli_install(id, cx);
    }

    /// After signing in from a terminal: look for the CLIs again; the row shows the answer.
    fn check_cli_sign_in(&mut self, cx: &mut Context<Self>) {
        self.cli_dialog = None;
        self.refresh_cli_providers_and_usage(cx);
    }

    /// Whether the server runs `id`'s sign-in itself and hands back the page to open.
    fn signs_in_from_app(&self, id: &str) -> bool {
        matches!(&self.cli_providers, Some(Ok(clis))
            if clis.iter().any(|cli| cli.id == id && cli.sign_in_from_app))
    }

    /// The sign-in dialog's main button: start the sign-in, hand back the page's code, or start
    /// again after one that ended without a sign-in.
    fn cli_sign_in_main(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let waiting_for_code = self.cli_sign_in.as_ref().is_some_and(|run| {
            run.running()
                && run
                    .session
                    .as_ref()
                    .is_some_and(|s| s.state == "waiting" && s.asks_for_code)
        });
        if waiting_for_code {
            self.send_cli_sign_in_code(cx);
        } else if !self
            .cli_sign_in
            .as_ref()
            .is_some_and(super::cli_install::CliSignIn::running)
        {
            self.start_cli_sign_in(id, window, cx);
        }
    }

    /// A CLI whose sign-in the server runs: what Sign in does and where; once it runs, the page
    /// to open with the code to type there (Codex) or a field for the code it gives back
    /// (Claude Code); and, before it starts or after it failed, the command to run by hand.
    fn cli_sign_in_parts(
        &mut self,
        id: &str,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<Parts> {
        let cli = self
            .cli_providers
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .find(|cli| cli.id == id)?
            .clone();
        let place = if self.app_state.read(cx).server_is_remote() {
            "on the server"
        } else {
            "on the local server"
        };
        let run = self.cli_sign_in.as_ref().filter(|run| run.cli == id);
        let session = run.and_then(|run| run.session.as_ref());
        let failure = run.and_then(|run| {
            run.error
                .clone()
                .or_else(|| session.and_then(super::cli_install::sign_in_failure))
        });
        let running = run.is_some_and(super::cli_install::CliSignIn::running);
        let waiting = running && session.is_some_and(|s| s.state == "waiting");
        let busy = run.is_some_and(|run| run.busy);

        let mut body = v_flex().w_full().gap_3();
        if !waiting {
            body = body.child(div().prose_size(TYPE_SECONDARY).child(format!(
                "RushDino starts {name}'s own sign-in {place} and opens its sign-in page in your \
                 browser. {name} keeps the sign-in; RushDino stores nothing.",
                name = cli.name
            )));
        }
        if let Some(session) = session.filter(|_| waiting) {
            let page = session
                .url
                .clone()
                .filter(|url| super::cli_install::openable_page(url));
            if let Some(url) = page {
                let host = super::cli_install::page_host(&url).unwrap_or_default();
                body = body.child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .prose_size(TYPE_SECONDARY)
                                .child(format!("Sign in on {host} in your browser.")),
                        )
                        .child(
                            ghost_button("dialog-cli-open-page")
                                .label("Open Page")
                                .icon(IconName::ExternalLink)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.app_state.update(cx, |s, _| s.open_external_url(&url));
                                })),
                        ),
                );
            }
            if let Some(code) = session.code.clone() {
                let copy_text = code.clone();
                let copied = self.cli_command_copied;
                let copy = crate::theme::action_icon(
                    "dialog-cli-copy-code",
                    if copied {
                        gpui_kit_assets::IconName::Check
                    } else {
                        gpui_kit_assets::IconName::Copy
                    },
                    if copied {
                        "Code copied"
                    } else {
                        "Copy the code"
                    },
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_text.clone()));
                    this.cli_command_copied = true;
                    cx.notify();
                }));
                body = body.child(form_field(
                    "Code to type on that page",
                    crate::theme::command_field(code, copy, rush),
                    rush,
                ));
            }
            if session.asks_for_code
                && let Some(run) = run
            {
                body = body.child(form_field(
                    "Code from that page",
                    field_control(Input::new(&run.code_input)).disabled(busy),
                    rush,
                ));
            }
            body = body.child(note_line(
                "The row turns Ready once the sign-in finishes.".to_owned(),
                rush,
            ));
        } else if running {
            body = body.child(note_line("Starting the sign-in…".to_owned(), rush));
        }
        if let Some(failure) = &failure {
            body = body.child(error_line(failure, rush));
        }
        if !running {
            let command = cli.login_command.clone();
            let copied = self.cli_command_copied;
            let copy_text = command.clone();
            let copy = crate::theme::action_icon(
                "dialog-cli-copy",
                if copied {
                    gpui_kit_assets::IconName::Check
                } else {
                    gpui_kit_assets::IconName::Copy
                },
                if copied {
                    "Command copied"
                } else {
                    "Copy the command"
                },
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_text.clone()));
                this.cli_command_copied = true;
                cx.notify();
            }));
            body = body.child(form_field(
                "Or in a terminal",
                v_flex()
                    .w_full()
                    .gap_1p5()
                    .child(crate::theme::command_field(command, copy, rush))
                    .child(note_line(
                        format!("Run this in a terminal {place}, then check again."),
                        rush,
                    )),
                rush,
            ));
        }

        let typed = run.is_some_and(|run| !run.code_input.read(cx).value().trim().is_empty());
        let step = super::cli_install::SignInStep::of(run, typed);
        let (main, disabled) = (step.label(), !step.enabled());
        let target = cli.id.clone();
        let footer = h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .children(cli.install_guide.clone().map(|url| {
                ghost_button("dialog-cli-guide")
                    .label("Sign-In Guide")
                    .icon(IconName::ExternalLink)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.app_state.update(cx, |s, _| s.open_external_url(&url));
                    }))
            }))
            .child(div().flex_1())
            .when(!running, |footer| {
                footer.child(
                    ghost_button("dialog-cli-check")
                        .label("Check Again")
                        .on_click(cx.listener(|this, _, _, cx| this.check_cli_sign_in(cx))),
                )
            })
            .child(self.cancel_button("dialog-cli-cancel", false, cx))
            .child(
                main_button("dialog-cli-main", main, disabled).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.cli_sign_in_main(target.clone(), window, cx);
                    },
                )),
            );
        Some(Parts {
            title: dialog_title(logo(&cli.id, rush, cx), format!("Sign In to {}", cli.name)),
            body: body.into_any_element(),
            footer: footer.into_any_element(),
        })
    }

    /// A coding CLI's install (`install`) or sign-in: what happens and where, the command to
    /// run by hand with a copy icon, the vendor's guide, Cancel and the main action.
    fn cli_parts(
        &mut self,
        id: &str,
        install: bool,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<Parts> {
        let cli = self
            .cli_providers
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .find(|cli| cli.id == id)?
            .clone();
        let remote = self.app_state.read(cx).server_is_remote();
        let place = if remote {
            "on the server"
        } else {
            "on the local server"
        };
        let (title, explain, label, command, after, main, guide_label) = if install {
            let command = cli.install_command.clone()?;
            let host = super::cli_install::script_host(&command).unwrap_or("its maker");
            (
                format!("Install {}?", cli.name),
                format!(
                    "RushDino downloads the official install script from {host} and runs it \
                     {place}, as the account the server runs under. It installs into that \
                     account's home folder and asks for no admin password."
                ),
                "What it runs",
                command,
                format!("To install it yourself instead, run this in a terminal {place}."),
                "Install",
                "Install Guide",
            )
        } else {
            (
                format!("Sign In to {}", cli.name),
                format!(
                    "{} keeps its own sign-in, so RushDino can't sign in for it. Run this in a \
                     terminal {place} and finish signing in.",
                    cli.name
                ),
                "Command",
                cli.login_command.clone(),
                "Then check again: the row turns Ready once it is signed in.".to_owned(),
                "Check Again",
                "Sign-In Guide",
            )
        };
        let copied = self.cli_command_copied;
        let copy_text = command.clone();
        let copy = crate::theme::action_icon(
            "dialog-cli-copy",
            if copied {
                gpui_kit_assets::IconName::Check
            } else {
                gpui_kit_assets::IconName::Copy
            },
            if copied {
                "Command copied"
            } else {
                "Copy the command"
            },
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_text.clone()));
            this.cli_command_copied = true;
            cx.notify();
        }));
        let body = v_flex()
            .w_full()
            .gap_3()
            .child(div().prose_size(TYPE_SECONDARY).child(explain))
            .child(form_field(
                label,
                v_flex()
                    .w_full()
                    .gap_1p5()
                    .child(crate::theme::command_field(command, copy, rush))
                    .child(note_line(after, rush)),
                rush,
            ));
        let target = cli.id.clone();
        let footer = h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .children(cli.install_guide.clone().map(|url| {
                ghost_button("dialog-cli-guide")
                    .label(guide_label)
                    .icon(IconName::ExternalLink)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.app_state.update(cx, |s, _| s.open_external_url(&url));
                    }))
            }))
            .child(div().flex_1())
            .child(self.cancel_button("dialog-cli-cancel", false, cx))
            .child(
                main_button("dialog-cli-main", main, false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if install {
                            this.confirm_cli_install(target.clone(), cx);
                        } else {
                            this.check_cli_sign_in(cx);
                        }
                    },
                )),
            );
        Some(Parts {
            title: dialog_title(logo(&cli.id, rush, cx), title),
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
            .child(field_area(&self.connectors.client_input))
            .children(self.connector_error().map(|error| error_line(&error, rush)));
        let footer = h_flex()
            .w_full()
            .items_center()
            .gap_2()
            .children(setup_url.map(|url| {
                ghost_button("dialog-client-setup")
                    .label(setup_label)
                    .icon(IconName::ExternalLink)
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
        // Move data lists servers and linked Spaces beside its choices: the large width.
        let width = match settings.read(cx).dialog_kind {
            Some(SettingsDialog::MoveData) => DialogWidth::Large,
            _ => DialogWidth::Medium,
        };
        dialog_frame(crate::theme::titled(dialog, parts.title), width, cx)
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
) -> SmoothDiv {
    let focus_edge = rush.focus_edge();
    h_flex()
        .id(("dialog-option", idx))
        .w_full()
        .px_3()
        .py_2p5()
        .gap_3()
        .items_start()
        .rounded(RADIUS_MD)
        .border_1()
        .border_color(if selected { rush.accent } else { rush.border })
        .bg(if selected {
            rush.selection
        } else {
            gpui::transparent_black()
        })
        .smooth()
        .transition_bg()
        .transition_border()
        .when(!selected, |row| row.hover_bg(rush.fill))
        .active_bg(rush.selection)
        .cursor_pointer()
        .keyboard_stop()
        .focus_visible(move |s| s.border_color(focus_edge))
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
