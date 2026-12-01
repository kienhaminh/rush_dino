//! Settings › Security: the install-wide permission level and the Sandbox switch
//! (`security.permission_policy`, `security.sandbox` on `/api/config`).

use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, Entity, IntoElement, ParentElement, Styled, Window, div, px};
use gpui_component::{
    Disableable, Sizable as _, WindowExt as _, h_flex, switch::Switch, v_flex,
};
use serde_json::{Value, json};

use crate::theme::{
    ActiveRushTheme as _, RushTheme, TYPE_MICRO, TYPE_SECONDARY, destructive_button,
    dialog_entrance, dialog_surface, secondary_button, segmented,
};

use super::SettingsView;
use super::components::{inline_feedback, page_header, settings_group, settings_row, soft_button};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionPolicy {
    Standard,
    AutoReview,
    FullAccess,
}

impl PermissionPolicy {
    pub const ALL: [Self; 3] = [Self::Standard, Self::AutoReview, Self::FullAccess];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::AutoReview => "auto_review",
            Self::FullAccess => "full_access",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == raw)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::AutoReview => "Auto Review",
            Self::FullAccess => "Full Access",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Standard => {
                "Uses the shell sandbox when available and asks for approval when needed."
            }
            Self::AutoReview => {
                "Automatically approves routine workspace work, including bounded cleanup. Asks for potentially unsafe or unclear actions. Keeps the shell sandbox and requires TypeSafe."
            }
            Self::FullAccess => {
                "Removes the agent shell sandbox and approvals. Commands can access your account; workspace-only limits still apply."
            }
        }
    }

    /// Full Access runs agent shells with the operator's OS access: shown as a danger.
    pub fn is_broad_grant(self) -> bool {
        self == Self::FullAccess
    }
}

/// The saved level, or `None` when the server did not report a known one.
pub fn policy_from_config(config: &Value) -> Option<PermissionPolicy> {
    config
        .pointer("/security/permission_policy")
        .and_then(Value::as_str)
        .and_then(PermissionPolicy::parse)
}

/// Sandbox is on unless the server says `false` (web `sandbox !== false`); `None` when the
/// config has no security block at all.
pub fn sandbox_from_config(config: &Value) -> Option<bool> {
    let security = config.get("security")?;
    Some(security.get("sandbox").and_then(Value::as_bool) != Some(false))
}

pub fn policy_patch(policy: PermissionPolicy) -> Value {
    json!({ "security": { "permission_policy": policy.as_str() } })
}

pub fn sandbox_patch(on: bool) -> Value {
    json!({ "security": { "sandbox": on } })
}

pub fn sandbox_description(on: bool) -> &'static str {
    if on {
        "Agent shell commands can write only in their workspace, the temp folders and package caches. Tools that start their own sandbox, such as Codex, cannot run."
    } else {
        "Agent shell commands run without the write fence, Build and Research sessions included. Standard asks and Auto Review reviews dangerous commands (while routine workspace commands run); Full Access skips command checks."
    }
}

/// One change the operator asks for on this page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecurityChange {
    Policy(PermissionPolicy),
    Sandbox(bool),
}

impl SecurityChange {
    pub fn patch(self) -> Value {
        match self {
            Self::Policy(policy) => policy_patch(policy),
            Self::Sandbox(on) => sandbox_patch(on),
        }
    }
}

/// What the operator must read and accept before a broad grant is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
    pub title: &'static str,
    pub body: &'static str,
    pub confirm_label: &'static str,
}

/// Widening grants (Full Access, Sandbox off) ask first; narrowing ones save at once.
pub fn confirmation_for(
    change: SecurityChange,
    policy: PermissionPolicy,
    sandbox: bool,
) -> Option<Confirmation> {
    match change {
        SecurityChange::Policy(next) if next.is_broad_grant() && !policy.is_broad_grant() => {
            Some(Confirmation {
                title: "Turn on Full Access?",
                body: "Agent shell commands and the background processes they start will run without the sandbox or approvals, with your account's access, including RushDino's saved credentials. Workspace-only limits for delegates still apply.",
                confirm_label: "Turn on Full Access",
            })
        }
        SecurityChange::Sandbox(false) if sandbox => Some(Confirmation {
            title: "Turn off Sandbox?",
            body: if policy.is_broad_grant() {
                "Full Access already runs commands without the fence. With Sandbox off, Standard and Auto Review will also run them without it, Build and Research sessions included, if you switch back later."
            } else {
                "Agent shell commands will run without the write fence, Build and Research sessions included, and can write anywhere your account can. Standard and Auto Review still check dangerous commands."
            },
            confirm_label: "Turn off Sandbox",
        }),
        _ => None,
    }
}

pub const AUTO_REVIEW_NEEDS_TYPESAFE: &str =
    "Auto Review needs a TypeSafe key. Add one in Providers first.";

/// Why Auto Review cannot be chosen yet, or `None` when it can (or the server did not say).
pub fn auto_review_blocked(config: &Value) -> Option<&'static str> {
    let key_set = config.pointer("/agent/typesafe_key_set").and_then(Value::as_bool)?;
    (!key_set && policy_from_config(config) != Some(PermissionPolicy::AutoReview))
        .then_some(AUTO_REVIEW_NEEDS_TYPESAFE)
}

impl SettingsView {
    /// Saves a change, after a confirmation dialog for a broad grant; Cancel (or Escape,
    /// or Enter) keeps the current setting.
    pub(crate) fn request_security_change(
        &mut self,
        change: SecurityChange,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(config) = self.config.as_ref() else {
            return;
        };
        let (Some(policy), Some(sandbox)) = (policy_from_config(config), sandbox_from_config(config))
        else {
            return;
        };
        if change == SecurityChange::Policy(PermissionPolicy::AutoReview)
            && let Some(reason) = auto_review_blocked(config)
        {
            self.security_error = Some(reason.to_owned());
            cx.notify();
            return;
        }
        match confirmation_for(change, policy, sandbox) {
            None => self.save_security(change.patch(), cx),
            Some(confirm) => open_confirmation(cx.entity(), change, confirm, window, cx),
        }
    }

    /// PATCH one security field; the page then shows the config the server returned, and
    /// keeps the previous value when the save fails.
    pub(crate) fn save_security(&mut self, patch: Value, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.security_saving {
            self.security_error =
                Some("Another security change is still saving. Try again in a moment.".to_owned());
            cx.notify();
            return;
        }
        self.security_saving = true;
        self.security_error = None;
        cx.notify();
        self.spawn_api(
            cx,
            async move { api.patch_config(patch).await },
            |view, result, cx| {
                view.security_saving = false;
                match result {
                    Ok(updated) => view.apply_loaded_config(updated),
                    Err(err) => view.security_error = Some(err.message),
                }
                cx.notify();
            },
        );
    }
}

fn open_confirmation(
    view: Entity<SettingsView>,
    change: SecurityChange,
    confirm: Confirmation,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    window.open_dialog(cx, move |d, _, cx| {
        let view = view.clone();
        d.title(confirm.title)
            .w(px(440.0))
            .child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .line_height(px(20.0))
                    .child(confirm.body),
            )
            .footer(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        secondary_button("security-confirm-cancel")
                            .label("Cancel")
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(
                        destructive_button("security-confirm-ok")
                            .label(confirm.confirm_label)
                            .on_click(move |_, window, cx| {
                                window.close_dialog(cx);
                                view.update(cx, |this, cx| this.save_security(change.patch(), cx));
                            }),
                    ),
            )
            .entrance(dialog_entrance())
            .map(|d| dialog_surface(d, cx.rush_theme()))
    });
}

pub fn render_security_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let header = page_header("Security", rush);
    let ready = view.app_state.read(cx).server_status.is_ready();

    let (Some(policy), Some(sandbox)) = (
        view.config.as_ref().and_then(policy_from_config),
        view.config.as_ref().and_then(sandbox_from_config),
    ) else {
        let message = if view.loading_data || (view.config.is_none() && view.config_error.is_none())
        {
            "Loading security settings…".to_owned()
        } else {
            match view.config_error.as_deref() {
                Some(err) => format!("Security settings are unavailable: {err}"),
                None => "Security settings are unavailable.".to_owned(),
            }
        };
        let retry = soft_button("settings-security-retry", cx, rush)
            .label("Try again")
            .disabled(!ready || view.loading_data)
            .on_click(cx.listener(|this, _, _, cx| this.reload_all(cx)));
        return v_flex()
            .w_full()
            .gap_6()
            .child(header)
            .child(settings_group(
                Some("Approvals"),
                None,
                None,
                [settings_row(
                    "Permission policy",
                    None,
                    Some(message),
                    [retry.into_any_element()],
                    rush,
                )
                .into_any_element()],
                rush,
            ))
            .into_any_element();
    };

    let busy = view.security_saving || !ready;
    let options: Vec<(PermissionPolicy, &'static str)> =
        PermissionPolicy::ALL.iter().map(|p| (*p, p.label())).collect();
    let policy_control = segmented("settings-security-policy", &options, policy, rush, {
        let view = cx.entity();
        move |next: PermissionPolicy, window, cx| {
            if next != policy {
                view.update(cx, |this, cx| {
                    this.request_security_change(SecurityChange::Policy(next), window, cx)
                });
            }
        }
    })
    .disabled(busy)
    .into_any_element();
    let typesafe_note = view.config.as_ref().and_then(auto_review_blocked);

    let policy_detail = v_flex()
        .gap_1()
        .when_some(typesafe_note, |this, note| {
            this.child(
                div()
                    .text_size(TYPE_MICRO)
                    .line_height(px(16.0))
                    .text_color(rush.text_muted)
                    .child(note),
            )
        })
        .child(
            div()
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(if policy.is_broad_grant() {
                    rush.danger
                } else {
                    rush.text_muted
                })
                .child(policy.description()),
        )
        .child(
            div()
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(rush.text_subtle)
                .child(
                    "All bots share this local workspace and saved connections; host security enforces the environment boundary while each bot runs autonomously inside it.",
                ),
        );

    let policy_row = v_flex()
        .w_full()
        .py_3()
        .gap_2()
        .child(settings_row(
            "Permission policy",
            None,
            None,
            [policy_control],
            rush,
        ))
        .child(policy_detail);

    let sandbox_switch = Switch::new("settings-security-sandbox")
        .checked(sandbox)
        .small()
        .color(rush.accent)
        .disabled(busy)
        .on_change(cx.listener(|this, checked: &bool, window, cx| {
            this.request_security_change(SecurityChange::Sandbox(*checked), window, cx);
        }));

    let mut rows = vec![
        policy_row.into_any_element(),
        settings_row(
            "Sandbox",
            None,
            Some(sandbox_description(sandbox).to_owned()),
            [sandbox_switch.into_any_element()],
            rush,
        )
        .into_any_element(),
    ];
    if let Some(err) = view.security_error.as_deref() {
        rows.push(div().py_3().child(inline_feedback(err, true, rush)).into_any_element());
    } else if view.security_saving {
        rows.push(
            div()
                .py_3()
                .text_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child("Saving…")
                .into_any_element(),
        );
    }

    v_flex()
        .w_full()
        .gap_6()
        .child(header)
        .child(settings_group(Some("Approvals"), None, None, rows, rush))
        .into_any_element()
}
