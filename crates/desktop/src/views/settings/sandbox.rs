//! Settings › Sandbox: undoing a bot's run from the snapshot taken before it first changed a
//! repository (`GET /api/security/checkpoints`, `POST /api/security/checkpoints/:id/restore`),
//! and the folders and hosts bots were granted beyond their turn's own (`GET` and `DELETE
//! /api/security/grants`).

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div};
use gpui_component::{Disableable as _, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::ApiClient;
use crate::theme::{RushTheme, TYPE_MICRO, action_icon, destructive_button, ghost_button};

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_header, settings_group, settings_row, status_line,
};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointEntry {
    pub id: String,
    pub bot_id: String,
    pub repo: String,
    pub created_at: String,
    #[serde(default)]
    pub restored_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GrantEntry {
    pub bot_id: String,
    /// `path` or `host`.
    pub kind: String,
    pub value: String,
    /// `reviewer`, `operator` or `learned`.
    pub granted_by: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Default)]
pub struct SandboxState {
    pub checkpoints: Option<Result<Vec<CheckpointEntry>, String>>,
    pub grants: Option<Result<Vec<GrantEntry>, String>>,
    pub loading: bool,
    pub busy: bool,
    pub feedback: Option<(String, bool)>,
    /// The checkpoint whose undo waits to be confirmed.
    pub confirm_undo: Option<String>,
}

fn items<T: serde::de::DeserializeOwned>(value: &Value, what: &str) -> Result<Vec<T>, String> {
    value
        .get("items")
        .cloned()
        .and_then(|list| serde_json::from_value(list).ok())
        .ok_or_else(|| format!("The server sent an unexpected {what} list."))
}

pub fn parse_checkpoints(value: &Value) -> Result<Vec<CheckpointEntry>, String> {
    items(value, "checkpoint")
}

pub fn parse_grants(value: &Value) -> Result<Vec<GrantEntry>, String> {
    items(value, "grant")
}

/// The last folder of a repository path: `/Users/kim/code/app` is `app`.
pub fn repo_name(repo: &str) -> &str {
    repo.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(repo)
}

/// "just now", "5 min ago", "3 h ago", "yesterday", "4 days ago" for an RFC 3339 time.
pub fn ago(at: &str, now_secs: i64) -> String {
    let Ok(then) = chrono::DateTime::parse_from_rfc3339(at) else {
        return at.to_owned();
    };
    let secs = (now_secs - then.timestamp()).max(0);
    match secs {
        0..120 => "just now".to_owned(),
        120..3_600 => format!("{} min ago", secs / 60),
        3_600..86_400 => format!("{} h ago", secs / 3_600),
        86_400..172_800 => "yesterday".to_owned(),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// The line under a grant: who has it, what it is and why.
pub fn grant_detail(grant: &GrantEntry) -> String {
    let what = if grant.kind == "path" {
        "folder"
    } else {
        "host"
    };
    let by = match grant.granted_by.as_str() {
        "operator" => "allowed by you",
        "reviewer" => "allowed by the reviewer",
        _ => "reached before the sandbox blocked",
    };
    let mut detail = format!("{} · {what} · {by}", grant.bot_id);
    let reason = grant.reason.trim();
    if !reason.is_empty() && grant.granted_by != "learned" {
        detail.push_str(" · ");
        detail.push_str(reason);
    }
    detail
}

/// "Put back 3 files and removed 1 the run added." from a restore's answer.
pub fn undo_summary(value: &Value) -> String {
    let count = |key: &str| value[key].as_array().map_or(0, Vec::len);
    let files = |n: usize| super::count_noun(n, "file", "files");
    let (restored, removed) = (count("restored"), count("removed"));
    let mut text = match (restored, removed) {
        (0, 0) => "Nothing had changed since the snapshot.".to_owned(),
        (_, 0) => format!("Put back {}.", files(restored)),
        (0, _) => format!("Removed {} the run added.", files(removed)),
        _ => format!(
            "Put back {} and removed {} the run added.",
            files(restored),
            files(removed)
        ),
    };
    if value["headNow"].is_string() {
        text.push_str(" The run's commits stay.");
    }
    text
}

impl SettingsView {
    pub(crate) fn refresh_sandbox(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.sandbox.loading {
            return;
        }
        self.sandbox.loading = true;
        self.spawn_api(
            cx,
            async move {
                tokio::join!(
                    api.get_json("/api/security/checkpoints?limit=30"),
                    api.get_json("/api/security/grants")
                )
            },
            |view, (checkpoints, grants), _| {
                view.sandbox.loading = false;
                view.sandbox.checkpoints = Some(
                    checkpoints
                        .map_err(|err| err.message)
                        .and_then(|value| parse_checkpoints(&value)),
                );
                view.sandbox.grants = Some(
                    grants
                        .map_err(|err| err.message)
                        .and_then(|value| parse_grants(&value)),
                );
            },
        );
    }

    fn undo_checkpoint(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.sandbox.busy {
            return;
        }
        self.sandbox.busy = true;
        self.sandbox.confirm_undo = None;
        self.sandbox.feedback = None;
        let path = format!(
            "/api/security/checkpoints/{}/restore",
            ApiClient::path_segment(&id)
        );
        self.spawn_api(
            cx,
            async move { api.post_json::<Value>(&path, Some(&json!({}))).await },
            |view, result, cx| {
                view.sandbox.busy = false;
                view.sandbox.feedback = Some(match result {
                    Ok(value) => (undo_summary(&value), false),
                    Err(err) => (err.message, true),
                });
                view.hide_note_later(|v| Some(&mut v.sandbox.feedback), cx);
                view.refresh_sandbox(cx);
            },
        );
    }

    fn remove_grant(&mut self, grant: GrantEntry, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.sandbox.busy {
            return;
        }
        self.sandbox.busy = true;
        self.sandbox.feedback = None;
        let mut url = reqwest::Url::parse("http://localhost/api/security/grants").expect("URL");
        url.query_pairs_mut()
            .append_pair("bot", &grant.bot_id)
            .append_pair("kind", &grant.kind)
            .append_pair("value", &grant.value);
        let path = format!("{}?{}", url.path(), url.query().unwrap_or_default());
        self.spawn_api(
            cx,
            async move {
                api.send_json::<Value>(Method::DELETE, &path, None::<&Value>)
                    .await
            },
            move |view, result, cx| {
                view.sandbox.busy = false;
                view.sandbox.feedback = Some(match result {
                    Ok(_) => (
                        format!(
                            "{} no longer has {}. It asks again if it needs it.",
                            grant.bot_id, grant.value
                        ),
                        false,
                    ),
                    Err(err) => (err.message, true),
                });
                view.hide_note_later(|v| Some(&mut v.sandbox.feedback), cx);
                view.refresh_sandbox(cx);
            },
        );
    }
}

pub fn render_sandbox_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let mut root = v_flex()
        .w_full()
        .gap(GROUP_GAP)
        .child(page_header("Sandbox", rush));
    if let Some((message, is_error)) = view.sandbox.feedback.as_ref() {
        root = root.child(inline_feedback(message, *is_error, rush));
    }
    root.child(render_checkpoints(view, rush, cx))
        .child(render_grants(view, rush, cx))
        .into_any_element()
}

fn note(text: &str, rush: &RushTheme) -> AnyElement {
    div()
        .py_4()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text.to_owned())
        .into_any_element()
}

fn load_error(err: &str, rush: &RushTheme) -> AnyElement {
    div()
        .py_3()
        .child(inline_feedback(err, true, rush))
        .into_any_element()
}

fn render_checkpoints(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.sandbox.busy;
    let now = chrono::Utc::now().timestamp();
    let rows: Vec<AnyElement> = match view.sandbox.checkpoints.as_ref() {
        None => vec![note("Loading runs…", rush)],
        Some(Err(err)) => vec![load_error(err, rush)],
        Some(Ok(list)) if list.is_empty() => {
            vec![note("No bot has changed a git repository yet.", rush)]
        }
        Some(Ok(list)) => list
            .iter()
            .enumerate()
            .map(|(idx, checkpoint)| {
                let confirming =
                    view.sandbox.confirm_undo.as_deref() == Some(checkpoint.id.as_str());
                let mut trailing: Vec<AnyElement> = Vec::new();
                let mut status = None;
                let detail = if let Some(restored) = &checkpoint.restored_at {
                    let when = ago(restored, now);
                    status = Some(status_line(
                        DotTone::Idle,
                        "Undone",
                        Some(&when),
                        false,
                        rush,
                    ));
                    format!(
                        "{}'s run · {}",
                        checkpoint.bot_id,
                        ago(&checkpoint.created_at, now)
                    )
                } else if confirming {
                    let id = checkpoint.id.clone();
                    trailing.push(
                        ghost_button(("checkpoint-undo-cancel", idx))
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sandbox.confirm_undo = None;
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                    trailing.push(
                        destructive_button(("checkpoint-undo-confirm", idx))
                            .label("Undo run")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.undo_checkpoint(id.clone(), cx);
                            }))
                            .into_any_element(),
                    );
                    format!(
                        "Put the files back as they were before {}'s run? Files it added are \
                         removed; its commits stay.",
                        checkpoint.bot_id
                    )
                } else {
                    let id = checkpoint.id.clone();
                    trailing.push(
                        action_icon(("checkpoint-undo", idx), KitIcon::Undo2, "Undo run")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.sandbox.confirm_undo = Some(id.clone());
                                cx.notify();
                            }))
                            .into_any_element(),
                    );
                    format!(
                        "{}'s run · {}",
                        checkpoint.bot_id,
                        ago(&checkpoint.created_at, now)
                    )
                };
                settings_row(
                    repo_name(&checkpoint.repo).to_owned(),
                    status,
                    Some(detail),
                    trailing,
                    rush,
                )
                .into_any_element()
            })
            .collect(),
    };
    settings_group(
        Some("Runs"),
        None,
        Some(
            "Before a bot's run first changes a git repository, its files are kept as they were. \
             Undoing puts them back.",
        ),
        rows,
        rush,
    )
    .into_any_element()
}

fn render_grants(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.sandbox.busy;
    let rows: Vec<AnyElement> = match view.sandbox.grants.as_ref() {
        None => vec![note("Loading…", rush)],
        Some(Err(err)) => vec![load_error(err, rush)],
        Some(Ok(list)) if list.is_empty() => vec![note(
            "No bot has been allowed more than its own folders and the usual hosts.",
            rush,
        )],
        Some(Ok(list)) => list
            .iter()
            .enumerate()
            .map(|(idx, grant)| {
                let removed = grant.clone();
                settings_row(
                    grant.value.clone(),
                    None,
                    Some(grant_detail(grant)),
                    [action_icon(("grant-remove", idx), KitIcon::Trash, "Remove")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.remove_grant(removed.clone(), cx);
                        }))
                        .into_any_element()],
                    rush,
                )
                .into_any_element()
            })
            .collect(),
    };
    settings_group(
        Some("Allowed beyond the turn"),
        None,
        Some(
            "A bot asks, with a reason, when its sandbox refuses a folder or host. Removing one \
             makes it ask again.",
        ),
        rows,
        rush,
    )
    .into_any_element()
}
