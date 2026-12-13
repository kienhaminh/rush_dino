//! Settings › Server › Move data: the dialog that moves one server's data to another, in place
//! of the target's data or merged into it. It picks the two servers, the mode, what happens to
//! the source and to each linked Space, then follows the move (`client::state_transfer`) and
//! reports what arrived and what is left to do.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, Icon, IconName, Sizable as _, WindowExt as _, h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    notification::{Notification, NotificationDelivery},
    scroll::ScrollableElement as _,
    switch::Switch,
    v_flex,
};

use crate::client::ServerKind;
use crate::client::state_transfer::{
    self, LinkedMode, LinkedSpace, Manifest, MoveFailure, MoveOptions, MoveReport, Progress, Step,
};
use crate::models::spaces::human_size;
use crate::state::{OpenedServer, TransferServer};
use crate::theme::{
    RADIUS_LG, RushTheme, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE, backdrop_entrance,
    destructive_button, ghost_button, grouped_list, icon_button, primary_button, secondary_button,
    section_label, segmented_control, surface_entrance,
};

use super::SettingsView;
use super::components::{DotTone, status_dot};

/// How often the dialog redraws while bytes move.
const PROGRESS_REDRAW: Duration = Duration::from_millis(120);

pub(crate) enum Phase {
    Choosing,
    Running(Progress),
    Done(Box<MoveReport>),
    Failed(MoveFailure),
}

pub(crate) struct MoveData {
    pub servers: Vec<TransferServer>,
    pub from: usize,
    pub to: usize,
    /// The source stops its outside work and the target runs it, rather than
    /// both running.
    pub hand_over: bool,
    /// The target keeps its data and adds what it lacks, rather than taking the source's data
    /// in its place.
    pub merge: bool,
    pub skip_traces: bool,
    pub leave_secrets: bool,
    /// The source's linked Spaces: `None` while they load.
    pub linked: Option<Result<Vec<LinkedSpace>, String>>,
    pub linked_modes: BTreeMap<String, LinkedMode>,
    /// The current load of `linked`, so a slower one for an earlier source is dropped.
    linked_load: u64,
    /// Servers opened for this dialog, by key. A local server started for it stays up until the
    /// move ends or the dialog closes.
    opened: HashMap<String, OpenedServer>,
    background: bool,
    show_details: bool,
    pub phase: Phase,
}

impl MoveData {
    pub fn source(&self) -> &TransferServer {
        &self.servers[self.from]
    }

    pub fn target(&self) -> &TransferServer {
        &self.servers[self.to]
    }

    pub fn running(&self) -> bool {
        matches!(self.phase, Phase::Running(_))
    }

    fn hide_if_running(&mut self) -> bool {
        self.background = self.running();
        self.background
    }

    pub(super) fn background_status(&self) -> Option<(&'static str, String)> {
        if !self.background {
            return None;
        }
        let route = format!("{} → {}", self.source().name, self.target().name);
        match &self.phase {
            Phase::Running(p) => {
                let stage = match p.step {
                    Step::Checking => "Checking servers",
                    Step::Packing => "Packing",
                    Step::Downloading => "Downloading",
                    Step::Sending => "Sending",
                    Step::Applying => "Applying data",
                    Step::HandingOver => "Handing over",
                };
                let bytes = bytes_detail(p)
                    .map(|s| format!(" · {s}"))
                    .unwrap_or_default();
                Some(("View progress", format!("{route} · {stage}{bytes}")))
            }
            Phase::Done(_) => Some(("View report", format!("{route} · Move complete"))),
            Phase::Failed(_) => Some(("View details", format!("{route} · Move failed"))),
            Phase::Choosing => None,
        }
    }
}

/// Prefer copying from this computer to the connected remote server.
pub(crate) fn default_pair(servers: &[TransferServer], connected: Option<usize>) -> (usize, usize) {
    if let Some(to) = connected
        && servers[to].kind == ServerKind::Remote
        && let Some(from) = servers.iter().position(|s| s.kind == ServerKind::Local)
    {
        return (from, to);
    }
    let from = connected.unwrap_or(0);
    let to = (0..servers.len()).find(|&i| i != from).unwrap_or(from);
    (from, to)
}

/// "3 bots · 9 chats · 120 Memory records · 4 Spaces": the main kinds of data that arrived.
pub(crate) fn summary_line(manifest: &Manifest, bytes: u64) -> String {
    const SHOWN: [(&str, &str, &str); 6] = [
        ("bots", "bot", "bots"),
        ("conversations", "chat", "chats"),
        ("memory", "Memory record", "Memory records"),
        ("tasks", "task", "tasks"),
        ("spaces", "Space", "Spaces"),
        ("routines", "routine", "routines"),
    ];
    let mut parts: Vec<String> = SHOWN
        .iter()
        .filter_map(|(key, one, many)| {
            let count = *manifest.counts.get(*key)?;
            (count > 0).then(|| {
                format!(
                    "{} {}",
                    group_thousands(count),
                    if count == 1 { one } else { many }
                )
            })
        })
        .collect();
    if bytes > 0 {
        parts.push(human_size(bytes));
    }
    parts.join(" · ")
}

fn group_thousands(n: i64) -> String {
    let digits = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// The steps a move shows, by its options.
pub(crate) fn steps(hand_over: bool) -> Vec<Step> {
    Step::ALL
        .into_iter()
        .filter(|step| hand_over || *step != Step::HandingOver)
        .collect()
}

/// A server's name inside a sentence: "This computer" reads as "this computer".
pub(crate) fn mid(name: &str) -> String {
    if name == "This computer" {
        "this computer".to_owned()
    } else {
        name.to_owned()
    }
}

fn step_label(step: Step, data: &MoveData) -> String {
    let (source, target) = (&data.source().name, &data.target().name);
    let (source, target_mid) = (mid(source), mid(target));
    let hand_over = data.hand_over;
    match step {
        Step::Checking => "Check both servers".to_owned(),
        Step::Packing if hand_over => format!("Pause the work on {source} and pack its data"),
        Step::Packing => format!("Pack the data on {source}"),
        Step::Downloading => "Fetch the packed data".to_owned(),
        Step::Sending => format!("Send it to {target_mid}"),
        Step::Applying if data.merge => {
            format!("{target} backs up its data, merges the new data in and restarts")
        }
        Step::Applying => format!("{target} backs up its data, applies the new data and restarts"),
        Step::HandingOver => format!("Finish the hand-over on {source}"),
    }
}

/// "12.0 MB of 80.0 MB" while bytes move.
fn bytes_detail(progress: &Progress) -> Option<String> {
    matches!(progress.step, Step::Downloading | Step::Sending).then(|| {
        if progress.total > 0 {
            format!(
                "{} of {}",
                human_size(progress.done),
                human_size(progress.total)
            )
        } else {
            human_size(progress.done)
        }
    })
}

struct MoveNotice;

impl SettingsView {
    pub(super) fn notify_background_move(
        &self,
        window: gpui::AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let Some(data) = self.move_data.as_ref().filter(|data| data.background) else {
            return;
        };
        let route = format!("{} → {}", data.source().name, data.target().name);
        let (notice, action) = match &data.phase {
            Phase::Done(_) => (
                Notification::success(route).title("Move complete"),
                "View report",
            ),
            Phase::Failed(failure) => {
                let message = if failure.resumed == Some(false) {
                    format!("{} is still paused.", data.source().name)
                } else {
                    route
                };
                (
                    Notification::error(message).title("Move failed"),
                    "View details",
                )
            }
            _ => return,
        };
        let settings = cx.weak_entity();
        let notice = notice
            .id::<MoveNotice>()
            .delivery(NotificationDelivery::InApp)
            .action(move |_, _, _| {
                let settings = settings.clone();
                secondary_button("move-notice-open")
                    .label(action)
                    .on_click(move |_, window, cx| {
                        let _ = settings.update(cx, |view, cx| {
                            if view.move_data.as_ref().is_some_and(|data| data.background) {
                                view.app_state.update(cx, |state, cx| {
                                    state.show_server_connect = false;
                                    state.navigate_settings(
                                        crate::state::SettingsSectionKind::Server,
                                        cx,
                                    );
                                    cx.notify();
                                });
                                view.open_move_data(window, cx);
                            }
                        });
                    })
            });
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| window.push_notification(notice, cx));
        });
    }

    pub(crate) fn open_move_data(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if let Some(data) = self.move_data.as_mut() {
            window.remove_notification::<MoveNotice>(cx);
            data.background = false;
            cx.notify();
            return;
        }
        let (servers, connected) = {
            let state = self.app_state.read(cx);
            let servers = state.transfer_servers();
            let connected = servers.iter().position(|s| state.is_connected_to(s));
            (servers, connected)
        };
        if servers.len() < 2 {
            return;
        }
        let (from, to) = default_pair(&servers, connected);
        let copying_local =
            servers[from].kind == ServerKind::Local && servers[to].kind == ServerKind::Remote;
        self.move_data = Some(MoveData {
            servers,
            from,
            to,
            hand_over: !copying_local,
            merge: copying_local,
            skip_traces: false,
            leave_secrets: copying_local,
            linked: None,
            linked_modes: BTreeMap::new(),
            linked_load: 0,
            opened: HashMap::new(),
            background: false,
            show_details: false,
            phase: Phase::Choosing,
        });
        self.load_linked_spaces(cx);
        cx.notify();
    }

    pub(crate) fn close_move_data(&mut self, cx: &mut Context<Self>) {
        if self
            .move_data
            .as_mut()
            .is_some_and(MoveData::hide_if_running)
        {
            cx.notify();
            return;
        }
        if let Some(data) = self.move_data.take() {
            self.close_opened(data.opened.into_values().collect(), cx);
        }
        cx.notify();
    }

    fn close_opened(&self, opened: Vec<OpenedServer>, cx: &mut Context<Self>) {
        if opened.is_empty() {
            return;
        }
        self.app_state.read(cx).runtime().spawn(async move {
            for server in opened {
                server.close().await;
            }
        });
    }

    pub(crate) fn pick_move_server(&mut self, source: bool, index: usize, cx: &mut Context<Self>) {
        let Some(data) = self.move_data.as_mut() else {
            return;
        };
        if data.running() || index >= data.servers.len() {
            return;
        }
        let before = data.from;
        let (mine, other) = if source {
            (&mut data.from, &mut data.to)
        } else {
            (&mut data.to, &mut data.from)
        };
        if *other == index {
            *other = *mine;
        }
        *mine = index;
        if data.from != before {
            self.load_linked_spaces(cx);
        }
        cx.notify();
    }

    /// Lists the source's linked Spaces, opening the source first if the app does not use it.
    fn load_linked_spaces(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.move_data.as_mut() else {
            return;
        };
        data.linked = None;
        data.linked_modes.clear();
        data.linked_load += 1;
        let load = data.linked_load;
        let server = data.source().clone();
        let cached = data.opened.get(&server.key).map(|o| o.api.clone());
        let endpoint = match cached {
            Some(_) => None,
            None => match self.app_state.read(cx).transfer_endpoint(&server) {
                Ok(endpoint) => Some(endpoint),
                Err(err) => {
                    data.linked = Some(Err(err));
                    return;
                }
            },
        };
        self.spawn_api(
            cx,
            async move {
                let (api, opened) = match (cached, endpoint) {
                    (Some(api), _) => (api, None),
                    (None, Some(endpoint)) => match endpoint.open().await {
                        Ok(opened) => (opened.api.clone(), Some(opened)),
                        Err(err) => return (None, Err(err)),
                    },
                    (None, None) => return (None, Err("Nothing to open.".to_owned())),
                };
                let listed = api.linked_spaces().await.map_err(|e| e.message);
                (opened, listed)
            },
            move |view, (opened, listed), cx| {
                let Some(data) = view.move_data.as_mut() else {
                    view.close_opened(opened.into_iter().collect(), cx);
                    return;
                };
                if let Some(opened) = opened {
                    data.opened.insert(server.key.clone(), opened);
                }
                if data.linked_load != load {
                    return;
                }
                if let Ok(spaces) = &listed {
                    data.linked_modes = spaces
                        .iter()
                        .map(|space| (space.id.clone(), space.suggested))
                        .collect();
                }
                data.linked = Some(listed);
            },
        );
    }

    pub(crate) fn start_move(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let window = window.window_handle();
        let Some(data) = self.move_data.as_mut() else {
            return;
        };
        if !matches!(data.phase, Phase::Choosing) || data.from == data.to {
            return;
        }
        let source = data.source().clone();
        let target = data.target().clone();
        let hand_over = data.hand_over;
        let options = MoveOptions {
            secrets: !data.leave_secrets,
            traces: !data.skip_traces,
            hand_over,
            linked: data.linked_modes.clone(),
            merge: data.merge,
        };
        let mut opened = std::mem::take(&mut data.opened);
        let state = self.app_state.read(cx);
        let mut endpoint = |server: &TransferServer| match opened.remove(&server.key) {
            Some(open) => Ok(Ok(open)),
            None => state.transfer_endpoint(server).map(Err),
        };
        let ends = (endpoint(&source), endpoint(&target));
        let rest: Vec<OpenedServer> = opened.into_values().collect();
        let runtime = state.runtime().clone();
        let (source_end, target_end) = match ends {
            (Ok(s), Ok(t)) => (s, t),
            (Err(err), _) | (_, Err(err)) => {
                data.phase = Phase::Failed(MoveFailure {
                    message: err,
                    resumed: None,
                });
                cx.notify();
                return;
            }
        };
        data.phase = Phase::Running(Progress {
            step: Step::Checking,
            done: 0,
            total: 0,
        });
        cx.notify();

        let (progress_tx, mut progress_rx) = tokio::sync::watch::channel(Progress {
            step: Step::Checking,
            done: 0,
            total: 0,
        });
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let (source_name, target_name) = (source.name.clone(), target.name.clone());
        runtime.spawn(async move {
            for server in rest {
                server.close().await;
            }
            let open = |end: Result<OpenedServer, crate::state::TransferEndpoint>| async move {
                match end {
                    Ok(open) => Ok(open),
                    Err(endpoint) => endpoint.open().await,
                }
            };
            let result = match (open(source_end).await, open(target_end).await) {
                (Ok(from), Ok(to)) => {
                    let report = |p: Progress| {
                        progress_tx.send_replace(p);
                    };
                    let moved = state_transfer::move_state(
                        &from.api,
                        &to.api,
                        &source_name,
                        &target_name,
                        options,
                        &report,
                    )
                    .await;
                    // A local server started for the move stops before the app may start its
                    // own on the same home.
                    from.close().await;
                    to.close().await;
                    moved
                }
                (from, to) => {
                    let failure = [&from, &to]
                        .into_iter()
                        .find_map(|end| end.as_ref().err().cloned())
                        .unwrap_or_default();
                    for open in [from, to].into_iter().flatten() {
                        open.close().await;
                    }
                    Err(MoveFailure {
                        message: failure,
                        resumed: None,
                    })
                }
            };
            drop(progress_tx);
            let _ = done_tx.send(result);
        });

        cx.spawn(async move |this, cx| {
            while progress_rx.changed().await.is_ok() {
                let progress = *progress_rx.borrow_and_update();
                let alive = this.update(cx, |view, cx| {
                    if let Some(data) = view.move_data.as_mut()
                        && data.running()
                    {
                        data.phase = Phase::Running(progress);
                        if !data.background || view.was_on_settings {
                            cx.notify();
                        }
                    }
                });
                if alive.is_err() {
                    return;
                }
                cx.background_executor().timer(PROGRESS_REDRAW).await;
            }
            let result = done_rx.await.unwrap_or_else(|_| {
                Err(MoveFailure {
                    message:
                        "The transfer stopped unexpectedly. Check both servers before trying again."
                            .into(),
                    resumed: None,
                })
            });
            let _ = this.update(cx, |view, cx| {
                if let Some(data) = view.move_data.as_mut() {
                    data.phase = match result {
                        Ok(report) => Phase::Done(Box::new(report)),
                        Err(failure) => Phase::Failed(failure),
                    };
                }
                if matches!(
                    view.move_data.as_ref().map(|d| &d.phase),
                    Some(Phase::Done(_))
                ) {
                    view.app_state
                        .update(cx, |s, cx| s.finish_move(&source, &target, hand_over, cx));
                }
                view.notify_background_move(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Back to the choices after a failed move.
    pub(crate) fn retry_move(&mut self, cx: &mut Context<Self>) {
        if let Some(data) = self.move_data.as_mut()
            && matches!(data.phase, Phase::Failed(_))
        {
            data.phase = Phase::Choosing;
            self.load_linked_spaces(cx);
        }
        cx.notify();
    }

    /// Switches the app to the server that took the data.
    pub(crate) fn switch_to_move_target(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.move_data.as_ref().map(|d| d.target().clone()) else {
            return;
        };
        self.close_move_data(cx);
        self.app_state.update(cx, |s, cx| match target.profile_id {
            Some(id) => s.select_server_profile(id, cx),
            None => s.use_local_server(cx),
        });
    }
}

/// The dialog over the Settings page, while it is open.
pub(crate) fn render_move_overlay(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<AnyElement> {
    let data = view.move_data.as_ref().filter(|data| !data.background)?;
    let running = data.running();
    let (body, footer) = match &data.phase {
        Phase::Choosing => (
            render_choices(data, rush, cx),
            render_choices_footer(data, cx),
        ),
        Phase::Running(progress) => (
            render_progress(data, progress, rush),
            h_flex()
                .w_full()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(rush.text_subtle)
                        .child("Keep RushDino open until the move finishes."),
                )
                .child(
                    secondary_button("move-data-background")
                        .label("Run in background")
                        .on_click(cx.listener(|this, _, _, cx| this.close_move_data(cx))),
                )
                .into_any_element(),
        ),
        Phase::Done(report) => (
            render_report(view, data, report, rush, cx),
            render_report_footer(view, data, cx),
        ),
        Phase::Failed(failure) => (
            render_failure(data, failure, rush),
            h_flex()
                .gap_2()
                .child(
                    ghost_button("move-data-close")
                        .label("Close")
                        .on_click(cx.listener(|this, _, _, cx| this.close_move_data(cx))),
                )
                .child(
                    secondary_button("move-data-retry")
                        .label("Try again")
                        .on_click(cx.listener(|this, _, _, cx| this.retry_move(cx))),
                )
                .into_any_element(),
        ),
    };

    Some(backdrop_entrance(
        "move-data-backdrop-enter",
        div()
            .id("move-data-backdrop")
            .absolute()
            .inset_0()
            .bg(rush.chrome.alpha(0.65))
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .on_click(cx.listener(|this, _, _, cx| this.close_move_data(cx)))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    this.close_move_data(cx);
                }
            }))
            .child(surface_entrance(
                "move-data-dialog-enter",
                v_flex()
                    .id("move-data-dialog")
                    .w(px(520.0))
                    .max_h_full()
                    .p_6()
                    .gap_4()
                    .rounded(RADIUS_LG)
                    .bg(rush.raised)
                    .shadow(rush.shadow_float())
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(TYPE_TITLE)
                                    .line_height(px(26.0))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child("Move data"),
                            )
                            .when(!running, |this| {
                                this.child(
                                    icon_button("move-data-x")
                                        .tooltip("Close")
                                        .on_click(
                                            cx.listener(|this, _, _, cx| this.close_move_data(cx)),
                                        )
                                        .child(Icon::new(IconName::Close).size(px(14.0))),
                                )
                            }),
                    )
                    .child(
                        v_flex()
                            .id("move-data-body")
                            .flex_1()
                            .min_h_0()
                            .gap_4()
                            .overflow_y_scrollbar()
                            .child(body),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .flex_shrink_0()
                            .justify_end()
                            .child(footer),
                    ),
            )),
    ))
}

/// A result line that wraps: a check or alert icon, then the message in the matching colour.
fn note_line(message: &str, is_error: bool, rush: &RushTheme) -> AnyElement {
    let fg = if is_error { rush.danger } else { rush.success };
    h_flex()
        .w_full()
        .items_start()
        .gap_1p5()
        .child(
            div().pt(px(2.0)).child(
                Icon::new(if is_error {
                    IconName::CircleAlert
                } else {
                    IconName::CircleCheck
                })
                .small()
                .text_color(fg),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .text_color(fg)
                .child(message.to_owned()),
        )
        .into_any_element()
}

/// One row of a dialog list: label, optional detail lines, trailing controls.
fn dialog_row(
    label: impl Into<String>,
    details: Vec<(String, bool)>,
    trailing: Vec<AnyElement>,
    rush: &RushTheme,
) -> AnyElement {
    h_flex()
        .w_full()
        .min_h(px(44.0))
        .px_4()
        .py_2p5()
        .gap_4()
        .items_center()
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.text)
                        .child(label.into()),
                )
                .children(details.into_iter().map(|(text, warn)| {
                    div()
                        .text_size(TYPE_MICRO)
                        .line_height(px(16.0))
                        .text_color(if warn {
                            rush.attention
                        } else {
                            rush.text_subtle
                        })
                        .child(text)
                })),
        )
        .child(
            h_flex()
                .flex_shrink_0()
                .items_center()
                .gap_2()
                .children(trailing),
        )
        .into_any_element()
}

fn server_picker(
    id: &'static str,
    data: &MoveData,
    source: bool,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let chosen = if source { data.from } else { data.to };
    let names: Vec<String> = data
        .servers
        .iter()
        .map(|server| match server.kind {
            ServerKind::Local => format!("{} (this computer)", server.name),
            ServerKind::Remote => server.name.clone(),
        })
        .collect();
    let entity = cx.entity();
    secondary_button(id)
        .label(data.servers[chosen].name.clone())
        .icon(IconName::ChevronDown)
        .dropdown_menu(move |menu, _, _| {
            names
                .iter()
                .enumerate()
                .fold(menu.min_w(px(200.0)), |menu, (index, name)| {
                    let entity = entity.clone();
                    menu.item(
                        PopupMenuItem::new(name.clone())
                            .checked(index == chosen)
                            .on_click(move |_, _, cx| {
                                entity.update(cx, |this, cx| {
                                    this.pick_move_server(source, index, cx)
                                });
                            }),
                    )
                })
        })
        .into_any_element()
}

fn render_choices(data: &MoveData, rush: &RushTheme, cx: &mut Context<SettingsView>) -> AnyElement {
    let source = data.source().name.clone();
    let target = data.target().name.clone();
    let (source_mid, target_mid) = (mid(&source), mid(&target));
    let settings = cx.entity();

    let after = match (data.hand_over, data.merge) {
        (true, false) => format!(
            "Telegram, routines and scheduled Dreaming stop on {source_mid} and run on {target_mid}. \
             The OpenAI and Anthropic sign-ins move too."
        ),
        (true, true) => format!(
            "Telegram, routines and scheduled Dreaming stop on {source_mid} and run on {target_mid}. \
             The OpenAI and Anthropic sign-ins move too where {target_mid} has none."
        ),
        (false, false) => format!(
            "{source} keeps running. On {target_mid}, Telegram and routines start off, and the \
             OpenAI and Anthropic sign-ins stay on {source_mid}."
        ),
        (false, true) => format!(
            "{source} keeps running. The Telegram chats and routines it adds start off on \
             {target_mid}, and the OpenAI and Anthropic sign-ins stay on {source_mid}."
        ),
    };
    let after_control = segmented_control(
        "move-data-after",
        &[(true, "Hand over"), (false, "Keep running")],
        data.hand_over,
        rush,
        {
            let settings = settings.clone();
            move |hand_over, _, cx| {
                settings.update(cx, |this, cx| {
                    if let Some(data) = this.move_data.as_mut() {
                        data.hand_over = hand_over;
                    }
                    cx.notify();
                });
            }
        },
    );
    let mode = if data.merge {
        format!(
            "{target} keeps everything it has and adds what it lacks. Where both have the same \
             thing, {target_mid}'s stays."
        )
    } else {
        format!("{target} backs up its own data, then takes {source_mid}'s in its place.")
    };
    let mode_control = segmented_control(
        "move-data-mode",
        &[(false, "Replace"), (true, "Merge")],
        data.merge,
        rush,
        {
            let settings = settings.clone();
            move |merge, _, cx| {
                settings.update(cx, |this, cx| {
                    if let Some(data) = this.move_data.as_mut() {
                        data.merge = merge;
                    }
                    cx.notify();
                });
            }
        },
    );
    let servers = grouped_list(
        [
            dialog_row(
                "From",
                Vec::new(),
                vec![server_picker("move-data-from", data, true, cx)],
                rush,
            ),
            dialog_row(
                "To",
                Vec::new(),
                vec![server_picker("move-data-to", data, false, cx)],
                rush,
            ),
            dialog_row(
                format!("Data on {target_mid}"),
                vec![(mode, false)],
                vec![mode_control],
                rush,
            ),
            dialog_row(
                format!("{source} after the move"),
                vec![(after, false)],
                vec![after_control],
                rush,
            ),
        ],
        rush,
    );

    let linked = render_linked(data, &source_mid, rush, cx);

    let switch_row =
        |id: &'static str, label: &str, detail: String, on: bool, set: fn(&mut MoveData, bool)| {
            let settings = settings.clone();
            dialog_row(
                label,
                vec![(detail, false)],
                vec![
                    Switch::new(id)
                        .checked(on)
                        .small()
                        .color(rush.accent)
                        .on_change(move |checked: &bool, _, cx| {
                            let checked = *checked;
                            settings.update(cx, |this, cx| {
                                if let Some(data) = this.move_data.as_mut() {
                                    set(data, checked);
                                }
                                cx.notify();
                            });
                        })
                        .into_any_element(),
                ],
                rush,
            )
        };
    let options = grouped_list(
        [
            switch_row(
                "move-data-skip-traces",
                "Skip traces and logs",
                "Often the largest part. Chats, Memory and settings still move.".to_owned(),
                data.skip_traces,
                |data, on| data.skip_traces = on,
            ),
            switch_row(
                "move-data-leave-secrets",
                "Leave secrets out",
                format!(
                    "API keys, bot tokens and connector sign-ins stay on {source_mid}; add them \
                     again on {target_mid}."
                ),
                data.leave_secrets,
                |data, on| data.leave_secrets = on,
            ),
        ],
        rush,
    );

    v_flex()
        .w_full()
        .gap_4()
        .child(servers)
        .children(linked)
        .child(options)
        .child(
            div()
                .px(px(2.0))
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(rush.text_subtle)
                .child("CLI sign-ins stay on each computer."),
        )
        .into_any_element()
}

fn render_linked(
    data: &MoveData,
    source: &str,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> Option<AnyElement> {
    let rows: Vec<AnyElement> = match data.linked.as_ref() {
        None => vec![dialog_row(
            format!("Checking linked Spaces on {source}…"),
            Vec::new(),
            Vec::new(),
            rush,
        )],
        Some(Err(err)) => vec![
            div()
                .px_4()
                .py_3()
                .child(note_line(
                    &format!("Could not list linked Spaces: {err}"),
                    true,
                    rush,
                ))
                .into_any_element(),
        ],
        Some(Ok(spaces)) if spaces.is_empty() => return None,
        Some(Ok(spaces)) => spaces
            .iter()
            .enumerate()
            .map(|(index, space)| {
                let mode = data
                    .linked_modes
                    .get(&space.id)
                    .copied()
                    .unwrap_or(space.suggested);
                let mut details = vec![(
                    if space.exists {
                        format!("{} · {}", space.path, human_size(space.bytes))
                    } else {
                        space.path.clone()
                    },
                    false,
                )];
                if !space.exists {
                    details.push((format!("This folder isn't on {source}."), true));
                } else if mode == LinkedMode::Clone && space.dirty {
                    details.push((
                        "Uncommitted changes stay behind with Clone; Copy carries them.".to_owned(),
                        true,
                    ));
                }
                let settings = cx.entity();
                let id = space.id.clone();
                let on_pick = move |mode: LinkedMode, _: &mut gpui::Window, cx: &mut gpui::App| {
                    let id = id.clone();
                    settings.update(cx, |this, cx| {
                        if let Some(data) = this.move_data.as_mut() {
                            data.linked_modes.insert(id, mode);
                        }
                        cx.notify();
                    });
                };
                let control = if space.remote.is_some() && space.exists {
                    segmented_control(
                        "move-linked-mode",
                        &[
                            (LinkedMode::Clone, "Clone"),
                            (LinkedMode::Copy, "Copy"),
                            (LinkedMode::Leave, "Leave out"),
                        ],
                        mode,
                        rush,
                        on_pick,
                    )
                } else if space.exists {
                    segmented_control(
                        "move-linked-mode",
                        &[(LinkedMode::Copy, "Copy"), (LinkedMode::Leave, "Leave out")],
                        mode,
                        rush,
                        on_pick,
                    )
                } else {
                    div().into_any_element()
                };
                div()
                    .id(("move-linked-space", index))
                    .w_full()
                    .child(dialog_row(space.name.clone(), details, vec![control], rush))
                    .into_any_element()
            })
            .collect(),
    };
    Some(
        v_flex()
            .w_full()
            .gap_2()
            .child(
                div()
                    .px(px(2.0))
                    .child(section_label("Linked Spaces", rush)),
            )
            .child(grouped_list(rows, rush))
            .into_any_element(),
    )
}

fn render_choices_footer(data: &MoveData, cx: &mut Context<SettingsView>) -> AnyElement {
    let target = mid(&data.target().name);
    h_flex()
        .gap_2()
        .child(
            ghost_button("move-data-cancel")
                .label("Cancel")
                .on_click(cx.listener(|this, _, _, cx| this.close_move_data(cx))),
        )
        .child({
            let start = if data.merge {
                main_button("move-data-start").label(format!("Merge into {target}"))
            } else {
                destructive_button("move-data-start").label(format!("Replace data on {target}"))
            };
            start
                .disabled(data.linked.is_none() || data.from == data.to)
                .on_click(cx.listener(|this, _, window, cx| this.start_move(window, cx)))
        })
        .into_any_element()
}

/// The dialog's main action. Only one shows at a time: start a merge, or close the report.
fn main_button(id: &'static str) -> gpui_component::button::Button {
    primary_button(id)
}

fn render_progress(data: &MoveData, progress: &Progress, rush: &RushTheme) -> AnyElement {
    let rows = steps(data.hand_over).into_iter().map(|step| {
        let tone = match step.cmp(&progress.step) {
            std::cmp::Ordering::Less => DotTone::Ok,
            std::cmp::Ordering::Equal => DotTone::Live,
            std::cmp::Ordering::Greater => DotTone::Idle,
        };
        let detail = (step == progress.step)
            .then(|| bytes_detail(progress))
            .flatten();
        h_flex()
            .w_full()
            .min_h(px(36.0))
            .px_4()
            .py_2()
            .gap_3()
            .items_center()
            .child(status_dot(tone, rush))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(TYPE_SECONDARY)
                    .line_height(px(18.0))
                    .text_color(if tone == DotTone::Idle {
                        rush.text_muted
                    } else {
                        rush.text
                    })
                    .child(step_label(step, data)),
            )
            .when_some(detail, |this, detail| {
                this.child(
                    div()
                        .flex_shrink_0()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(detail),
                )
            })
            .into_any_element()
    });
    grouped_list(rows, rush).into_any_element()
}

// Servers send prose rather than structured counts. Only collapse known
// informational notes so a new warning stays visible on older desktops.
#[derive(Default)]
struct ReportLines {
    summary: Vec<String>,
    details: Vec<String>,
    up_to_date: bool,
}

fn report_lines(notes: &[String]) -> ReportLines {
    let mut lines = ReportLines::default();
    for note in notes {
        if note.starts_with("Filled in settings this server lacked:") {
            lines.details.push("Imported missing settings.".into());
        } else if note.starts_with("Filled in secrets this server lacked:") {
            lines.details.push("Imported missing credentials.".into());
        } else if let Some(counts) = note.strip_prefix(
            "Kept this server's version of what both had (the same id or the same content): ",
        ) {
            lines.details.push(format!("Kept {counts}"));
        } else if let Some(files) = note.strip_prefix("Kept this server's copy of ") {
            lines
                .details
                .push(format!("Kept {}.", files.trim_end_matches(" both had.")));
        } else if note.starts_with("Added ") {
            lines.summary.push(
                note.replace(" other records.", " records.")
                    .replace(" other record.", " record.")
                    .replace(" and kept this server's copy of ", " and kept ")
                    .replace(" both had.", "."),
            );
        } else if note.starts_with("Nothing new came in:") {
            lines.up_to_date = true;
            lines
                .summary
                .push("Everything was already up to date.".into());
        } else if note.starts_with("Telegram connections and routines ") {
            lines
                .details
                .push("Imported Telegram connections and routines are off.".into());
        } else if note.starts_with("Coding CLIs (") || note == "CLI sign-ins stay on each computer."
        {
            lines
                .details
                .push("CLI sign-ins stay on each computer.".into());
        } else if note.starts_with("OpenAI and Anthropic sign-ins stay with ")
            || note.starts_with("The bundle carries no secrets")
            || note.contains(" handed its work over: ")
            || (note.starts_with("Space \"")
                && (note.contains("\" is now at ") || note.ends_with("it keeps its own folder.")))
        {
            lines.details.push(note.clone());
        } else {
            lines.summary.push(note.clone());
        }
    }
    lines
}

fn render_report(
    view: &SettingsView,
    data: &MoveData,
    report: &MoveReport,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let target = &data.target().name;
    let source = &data.source().name;
    let action = if data.merge {
        "Merged into"
    } else {
        "Copied to"
    };
    let headline = format!("{action} {} · {}", mid(target), human_size(report.bytes));
    let mut lines = report_lines(&report.notes);
    lines.details.extend(report.cli_notes.iter().cloned());
    if !data.merge {
        let counts = summary_line(&report.manifest, 0);
        if !counts.is_empty() {
            lines.summary.insert(0, counts);
        }
    }
    if data.merge && !lines.up_to_date {
        lines.summary.push("Existing data stayed unchanged.".into());
    }
    if data.hand_over && view.app_state.read(cx).is_connected_to(data.target()) {
        lines
            .details
            .push(format!("This desktop now uses {}.", mid(target)));
    }
    let work = if data.hand_over {
        format!("Work moved from {} to {}.", mid(source), mid(target))
    } else {
        format!("{source} keeps running.")
    };
    v_flex()
        .w_full()
        .gap_3()
        .child(note_line(&headline, false, rush))
        .child(
            v_flex()
                .gap_1()
                .children(lines.summary.into_iter().chain([work]).map(|line| {
                    div()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.text)
                        .child(line)
                })),
        )
        .when(!lines.details.is_empty(), |this| {
            this.child(
                h_flex().child(
                    ghost_button("move-report-details")
                        .label(if data.show_details {
                            "Hide details"
                        } else {
                            "Show details"
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(data) = this.move_data.as_mut() {
                                data.show_details = !data.show_details;
                                cx.notify();
                            }
                        })),
                ),
            )
            .when(data.show_details, |this| {
                this.child(
                    v_flex()
                        .gap_1()
                        .children(lines.details.into_iter().map(|line| {
                            div()
                                .text_size(TYPE_MICRO)
                                .line_height(px(16.0))
                                .text_color(rush.text_subtle)
                                .child(line)
                        })),
                )
            })
        })
        .into_any_element()
}

fn render_report_footer(
    view: &SettingsView,
    data: &MoveData,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let target = mid(&data.target().name);
    let offer_switch = !view.app_state.read(cx).is_connected_to(data.target());
    h_flex()
        .gap_2()
        .when(offer_switch, |this| {
            this.child(
                secondary_button("move-data-switch")
                    .label(format!("Switch to {target}"))
                    .on_click(cx.listener(|this, _, _, cx| this.switch_to_move_target(cx))),
            )
        })
        .child(
            main_button("move-data-done")
                .label("Done")
                .on_click(cx.listener(|this, _, _, cx| this.close_move_data(cx))),
        )
        .into_any_element()
}

fn render_failure(data: &MoveData, failure: &MoveFailure, rush: &RushTheme) -> AnyElement {
    let source = &data.source().name;
    let target = &data.target().name;
    let resumed = match failure.resumed {
        Some(true) => Some(format!("{source} runs its work again.")),
        Some(false) => Some(format!(
            "{source} still has its work paused. Use Resume here on {} to run it again.",
            mid(source)
        )),
        None => None,
    };
    v_flex()
        .w_full()
        .gap_2()
        .child(note_line(
            &format!("The move to {} stopped: {}", mid(target), failure.message),
            true,
            rush,
        ))
        .when_some(resumed, |this, line| {
            this.child(
                div()
                    .pl(px(22.0))
                    .text_size(TYPE_MICRO)
                    .line_height(px(16.0))
                    .text_color(rush.text_muted)
                    .child(line),
            )
        })
        .child(
            div()
                .pl(px(22.0))
                .text_size(TYPE_MICRO)
                .line_height(px(16.0))
                .text_color(rush.text_muted)
                .child(format!("{target} keeps its own data.")),
        )
        .into_any_element()
}

/// The dialog as `capture_ui` shows it.
#[cfg(feature = "visual-snapshot")]
pub(super) fn from_fixture(fixture: super::snapshot::MoveDataFixture) -> MoveData {
    use super::snapshot::MoveDataShown;
    MoveData {
        linked_modes: fixture
            .linked
            .iter()
            .map(|space| (space.id.clone(), space.suggested))
            .collect(),
        linked: Some(Ok(fixture.linked)),
        servers: fixture.servers,
        from: 0,
        to: 1,
        hand_over: fixture.hand_over,
        merge: fixture.merge,
        skip_traces: false,
        leave_secrets: false,
        linked_load: 0,
        opened: HashMap::new(),
        background: fixture.background,
        show_details: false,
        phase: match fixture.shown {
            MoveDataShown::Choosing => Phase::Choosing,
            MoveDataShown::Running(progress) => Phase::Running(progress),
            MoveDataShown::Done(report) => Phase::Done(Box::new(report)),
            MoveDataShown::Failed(failure) => Phase::Failed(failure),
        },
    }
}

#[cfg(test)]
#[path = "move_data_tests.rs"]
mod tests;
