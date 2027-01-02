//! Settings › Sandbox: pending folder/host approval requests (`GET /api/security/pending`,
//! `POST /api/security/pending/:id/resolve`), undoing a bot's run from the snapshot taken before
//! it first changed a repository (`GET /api/security/checkpoints`,
//! `POST /api/security/checkpoints/:id/restore`), and the folders and hosts bots were granted
//! beyond their turn's own (`GET` and `DELETE /api/security/grants`).

use gpui::{AnyElement, Context, IntoElement, ParentElement, Styled, div};
use gpui_component::{Disableable as _, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::ApiClient;
use crate::theme::{RushTheme, action_icon, ghost_button, secondary_button};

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

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingEntry {
    pub id: String,
    pub bot_id: String,
    #[serde(default)]
    pub conversation_id: String,
    /// `path` or `host`.
    pub kind: String,
    pub value: String,
    #[serde(default)]
    pub reason: String,
    pub created_at: String,
    pub expires_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PendingDecision {
    Once,
    Always,
    Deny,
}

impl PendingDecision {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Always => "always",
            Self::Deny => "deny",
        }
    }
}

#[derive(Default)]
pub struct SandboxState {
    pub checkpoints: Option<Result<Vec<CheckpointEntry>, String>>,
    pub grants: Option<Result<Vec<GrantEntry>, String>>,
    pub pending: Option<Result<Vec<PendingEntry>, String>>,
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

pub fn parse_pending(value: &Value) -> Result<Vec<PendingEntry>, String> {
    items(value, "pending approval")
}

/// The last folder of a repository path: `/Users/kim/code/app` is `app`.
pub fn repo_name(repo: &str) -> &str {
    repo.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(repo)
}

fn kind_noun(kind: &str) -> &'static str {
    if kind == "path" { "folder" } else { "host" }
}

/// "expired", "< 1 min left", "15 min left", "2 h left" for an RFC 3339 expiry time.
pub fn expires_in(at: &str, now_secs: i64) -> String {
    let Ok(then) = chrono::DateTime::parse_from_rfc3339(at) else {
        return String::new();
    };
    let secs = then.timestamp() - now_secs;
    let Ok(left) = u64::try_from(secs) else {
        return "expired".to_owned();
    };
    match left {
        0 => "expired".to_owned(),
        1..60 => "< 1 min left".to_owned(),
        60..3_600 => format!("{} min left", left.div_ceil(60)),
        _ => format!("{} h left", left.div_ceil(3_600)),
    }
}

/// The line under a pending request: which bot asks, what it is, and why.
pub fn pending_detail(pending: &PendingEntry) -> String {
    let what = kind_noun(&pending.kind);
    let mut detail = format!("{}, {what}", pending.bot_id);
    let reason = pending.reason.trim();
    if !reason.is_empty() {
        detail.push_str(": ");
        detail.push_str(reason);
    }
    detail
}

/// Inline confirmation after resolving a pending sandbox request.
pub fn pending_feedback(pending: &PendingEntry, decision: PendingDecision) -> String {
    match decision {
        PendingDecision::Once => {
            format!("Allowed {} to use {} once.", pending.bot_id, pending.value)
        }
        PendingDecision::Always => format!(
            "Allowed {} to use {} beyond this turn.",
            pending.bot_id, pending.value
        ),
        PendingDecision::Deny => format!("Denied {} access to {}.", pending.bot_id, pending.value),
    }
}

/// The line under a grant: who has it, what it is and why.
pub fn grant_detail(grant: &GrantEntry) -> String {
    let what = kind_noun(&grant.kind);
    let by = match grant.granted_by.as_str() {
        "operator" => "allowed by you",
        "reviewer" => "allowed by the reviewer",
        _ => "reached before the sandbox blocked",
    };
    let mut detail = format!("{}, {what}, {by}", grant.bot_id);
    let reason = grant.reason.trim();
    if !reason.is_empty() && grant.granted_by != "learned" {
        detail.push_str(": ");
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
        let conn_gen = self.last_connection_generation;
        self.sandbox.loading = true;
        self.spawn_api(
            cx,
            async move {
                tokio::join!(
                    api.get_json("/api/security/checkpoints?limit=30"),
                    api.get_json("/api/security/grants"),
                    api.get_json("/api/security/pending")
                )
            },
            move |view, (checkpoints, grants, pending), cx| {
                if view.last_connection_generation != conn_gen {
                    return;
                }
                view.sandbox.loading = false;
                let prev_checkpoints = view.sandbox.checkpoints.take();
                let next_checkpoints = checkpoints
                    .as_ref()
                    .map_err(|err| err.message.clone())
                    .and_then(parse_checkpoints);
                view.sandbox.checkpoints =
                    crate::models::keep_loaded(prev_checkpoints, next_checkpoints);

                let prev_grants = view.sandbox.grants.take();
                let next_grants = grants
                    .as_ref()
                    .map_err(|err| err.message.clone())
                    .and_then(parse_grants);
                view.sandbox.grants = crate::models::keep_loaded(prev_grants, next_grants);

                let prev_pending = view.sandbox.pending.take();
                let next_pending = pending
                    .as_ref()
                    .map_err(|err| err.message.clone())
                    .and_then(parse_pending);
                view.sandbox.pending = crate::models::keep_loaded(prev_pending, next_pending);

                let cached_checkpoints = checkpoints.ok();
                let cached_grants = grants.ok();
                if cached_checkpoints.is_some() || cached_grants.is_some() {
                    view.persist_settings_cache(cx, |entry| {
                        if let Some(val) = cached_checkpoints {
                            entry.sandbox_checkpoints = Some(val);
                        }
                        if let Some(val) = cached_grants {
                            entry.sandbox_grants = Some(val);
                        }
                    });
                }
            },
        );
    }

    fn resolve_pending(
        &mut self,
        pending: PendingEntry,
        decision: PendingDecision,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.sandbox.busy {
            return;
        }
        self.sandbox.busy = true;
        self.sandbox.feedback = None;
        let path = format!(
            "/api/security/pending/{}/resolve",
            ApiClient::path_segment(&pending.id)
        );
        let body = json!({ "decision": decision.as_str() });
        self.spawn_api(
            cx,
            async move { api.post_json::<Value>(&path, Some(&body)).await },
            move |view, result, cx| {
                view.sandbox.busy = false;
                view.sandbox.feedback = Some(match result {
                    Ok(_) => (pending_feedback(&pending, decision), false),
                    Err(err) => (err.message, true),
                });
                view.hide_note_later(|v| Some(&mut v.sandbox.feedback), cx);
                view.refresh_sandbox(cx);
            },
        );
    }

    pub(super) fn undo_checkpoint(&mut self, id: String, cx: &mut Context<Self>) {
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
    if let Some(pending) = render_pending(view, rush, cx) {
        root = root.child(pending);
    }
    root.child(render_checkpoints(view, rush, cx))
        .child(render_grants(view, rush, cx))
        .into_any_element()
}

fn render_pending(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<AnyElement> {
    let list = view.sandbox.pending.as_ref()?.as_ref().ok()?;
    if list.is_empty() {
        return None;
    }
    let busy = view.sandbox.busy;
    let now = chrono::Utc::now().timestamp();
    let rows: Vec<AnyElement> = list
        .iter()
        .enumerate()
        .map(|(idx, pending)| {
            let what = kind_noun(&pending.kind);
            let expiry = expires_in(&pending.expires_at, now);
            let deny_entry = pending.clone();
            let once_entry = pending.clone();
            let always_entry = pending.clone();
            settings_row(
                pending.value.clone(),
                Some(status_line(
                    DotTone::Attention,
                    "Waiting",
                    (!expiry.is_empty()).then_some(expiry.as_str()),
                    false,
                    rush,
                )),
                Some(pending_detail(pending)),
                [
                    ghost_button(("pending-deny", idx))
                        .label("Deny")
                        .tooltip("Refuse this request.")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.resolve_pending(deny_entry.clone(), PendingDecision::Deny, cx);
                        }))
                        .into_any_element(),
                    secondary_button(("pending-allow-once", idx))
                        .label("Allow Once")
                        .tooltip(format!("Allow this {what} for one turn."))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.resolve_pending(once_entry.clone(), PendingDecision::Once, cx);
                        }))
                        .into_any_element(),
                    secondary_button(("pending-allow-always", idx))
                        .label("Allow Always")
                        .tooltip(format!("Allow this {what} for future runs."))
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.resolve_pending(always_entry.clone(), PendingDecision::Always, cx);
                        }))
                        .into_any_element(),
                ],
                rush,
            )
            .into_any_element()
        })
        .collect();
    Some(
        settings_group(
            Some("Waiting for Approval"),
            None,
            Some(
                "A bot asks before writing outside its allowed folders or reaching an unfamiliar \
                 host.",
            ),
            rows,
            rush,
        )
        .into_any_element(),
    )
}

fn note(text: &str, rush: &RushTheme) -> AnyElement {
    crate::theme::note(text.to_owned(), rush)
        .py_4()
        .into_any_element()
}

fn load_error(err: &str, rush: &RushTheme) -> AnyElement {
    div()
        .py_3()
        .child(inline_feedback(
            &crate::theme::plain_reason(err),
            true,
            rush,
        ))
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
                let mut trailing: Vec<AnyElement> = Vec::new();
                let mut status = None;
                let detail = if let Some(restored) = &checkpoint.restored_at {
                    let when = crate::models::format::ago_verbose(restored, now);
                    status = Some(status_line(
                        DotTone::Idle,
                        "Undone",
                        Some(&when),
                        false,
                        rush,
                    ));
                    format!(
                        "{}'s run: {}",
                        checkpoint.bot_id,
                        crate::models::format::ago_verbose(&checkpoint.created_at, now)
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
                        "{}'s run: {}",
                        checkpoint.bot_id,
                        crate::models::format::ago_verbose(&checkpoint.created_at, now)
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
        Some("Allowed Beyond the Turn"),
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
