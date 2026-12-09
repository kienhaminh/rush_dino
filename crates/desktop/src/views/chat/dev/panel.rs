//! Dino's Developer section in the bot panel (web `BotPanelDeveloper`): **Context** (share of
//! the window used, breakdown, Compact session, View context) and **Activity Monitor**
//! (host CPU, memory, swap and uptime, read every 2 s only while expanded).

use std::time::Duration;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    Disableable as _, IconName, Sizable as _, WindowExt as _, h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    spinner::Spinner,
    v_flex,
};

use gpui_kit_assets::IconName as KitIcon;

use super::model::{
    COMPACT_HINT, ContextReading, ContextSnapshot, HOST_MEASURING, HOST_PATH, HOST_REFRESH_MS,
    HostMetrics, NOT_MEASURED, REFRESHED, SNAPSHOT_EMPTY, SNAPSHOT_FOOTER, SNAPSHOT_MISSING,
    SNAPSHOT_TRUNCATED, TraceDetail, activity_on_screen, compact_blocked, context_path,
    context_reading, context_span, format_section, host_error_line, host_summary, live_metrics,
    trace_path,
};
use super::{SERVER_NOT_READY, request, snapshot_mode};
use crate::fonts::MONO_FONT_FAMILY;
use crate::models::ConversationMetrics;
use crate::state::{AppState, NavSection};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_PILL, RADIUS_SM, RushTheme, TYPE_MICRO, TYPE_SECONDARY,
    action_icon, dialog_entrance, dialog_surface, ghost_button, secondary_button, segmented,
};
use crate::views::metrics::model::Slot;

/// What the Context item reads from the chat: the conversation, its latest metrics, the
/// last assistant trace and whether a run is active.
struct ChatFacts {
    conversation_id: String,
    metrics: Option<ConversationMetrics>,
    trace_id: Option<String>,
    run_active: bool,
}

impl ChatFacts {
    fn measured_at(&self) -> &str {
        self.metrics
            .as_ref()
            .and_then(|m| m.measured_at.as_deref())
            .unwrap_or("")
    }

    /// The breakdown belongs to one trace and one measurement.
    fn trace_key(&self) -> Option<String> {
        self.trace_id
            .as_ref()
            .map(|id| format!("{id}|{}", self.measured_at()))
    }

    /// A compaction result belongs to one conversation and one measurement.
    fn compact_key(&self) -> String {
        format!("{}|{}", self.conversation_id, self.measured_at())
    }
}

fn facts(app_state: &Entity<AppState>, cx: &gpui::App) -> ChatFacts {
    let s = app_state.read(cx);
    let state = s.conversation_state.as_ref();
    ChatFacts {
        conversation_id: s.active_conversation_id.clone(),
        metrics: state.and_then(|c| c.latest_metrics.clone()),
        trace_id: s
            .messages
            .iter()
            .rev()
            .find(|m| m.role == crate::models::ChatRole::Assistant && m.trace_id.is_some())
            .and_then(|m| m.trace_id.clone()),
        run_active: state
            .and_then(|c| c.active_run.as_ref())
            .is_some_and(|r| r.is_active()),
    }
}

/// Trace id, span id and saved input excerpt of the call the Context view reads.
type SnapshotRef = (String, String, Option<String>);

pub struct DevPanel {
    app_state: Entity<AppState>,
    context_open: bool,
    activity_open: bool,
    /// The last assistant trace, read for the Context breakdown (key = trace id).
    trace: Slot<TraceDetail>,
    compacting: bool,
    compact_result: Option<Result<String, String>>,
    /// `ChatFacts::compact_key` when the result arrived; another key hides it.
    compact_key: String,
    host: Slot<HostMetrics>,
    /// Whether a poll loop runs; it stops by itself once the section is not on screen.
    polling: bool,
    /// Mirrors the chat's bot panel (closed → nothing here is on screen).
    inspector_open: bool,
    last_connection_generation: u64,
    _subscriptions: Vec<Subscription>,
}

impl DevPanel {
    pub fn new(app_state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let initial_gen = app_state.read(cx).connection_generation;
        // A new reply (new trace id) re-reads the breakdown while Context is actually visible.
        let sub = cx.observe(&app_state, |this, state, cx| {
            let (next_gen, context_visible, panel_visible) = {
                let s = state.read(cx);
                let panel_vis = this.inspector_open
                    && s.developer_mode
                    && s.active_section == NavSection::Chat
                    && s.active_bot_id.as_deref() == Some("main");
                (
                    s.connection_generation,
                    this.context_open && panel_vis,
                    panel_vis,
                )
            };
            let prev_gen = this.last_connection_generation;
            if next_gen != prev_gen {
                this.last_connection_generation = next_gen;
                this.trace = Slot::default();
                this.host = Slot::default();
                this.compact_result = None;
                this.compact_key.clear();
            }
            if context_visible {
                this.ensure_trace(false, cx);
            }
            this.sync_polling(cx);
            if panel_visible || next_gen != prev_gen {
                cx.notify();
            }
        });
        #[cfg_attr(not(feature = "visual-snapshot"), allow(unused_mut))]
        let mut panel = Self {
            app_state,
            context_open: false,
            activity_open: false,
            trace: Slot::default(),
            compacting: false,
            compact_result: None,
            compact_key: String::new(),
            host: Slot::default(),
            polling: false,
            inspector_open: true,
            last_connection_generation: initial_gen,
            _subscriptions: vec![sub],
        };
        #[cfg(feature = "visual-snapshot")]
        panel.apply_snapshot();
        panel
    }

    #[cfg(feature = "visual-snapshot")]
    fn apply_snapshot(&mut self) {
        let Some(f) = super::snapshot::current() else {
            return;
        };
        let expand: Vec<String> = f
            .get("expand")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        self.context_open = expand.iter().any(|e| e == "context");
        self.activity_open = expand.iter().any(|e| e == "activity");
        self.trace.data = f
            .get("trace")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        if let Some(d) = &self.trace.data {
            self.trace.key = d.trace_id.clone();
        }
        self.trace.error = f
            .get("contextError")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        self.host.data = f
            .get("host")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        self.host.error = f
            .get("hostError")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        if let Some(r) = f.get("compactResult").and_then(|v| v.as_str()) {
            self.compact_result = Some(if let Some(e) = r.strip_prefix("error:") {
                Err(e.to_owned())
            } else {
                Ok(r.to_owned())
            });
        }
    }

    fn ensure_trace(&mut self, force: bool, cx: &mut Context<Self>) {
        if snapshot_mode() {
            return;
        }
        let f = facts(&self.app_state, cx);
        let (Some(id), Some(key)) = (f.trace_id.clone(), f.trace_key()) else {
            return;
        };
        if !force
            && self.trace.key == key
            && (self.trace.data.is_some() || self.trace.loading || self.trace.error.is_some())
        {
            return;
        }
        if self.trace.key != key {
            self.trace = Slot {
                key: key.clone(),
                ..Slot::default()
            };
        }
        let sent = self.trace.start();
        let path = trace_path(&id);
        let id = key;
        let ok = request(
            &self.app_state,
            cx,
            move |api| async move { api.get::<TraceDetail>(&path).await.map_err(|e| e.message) },
            move |p: &mut Self, result, cx| {
                if p.trace.key == id {
                    p.trace.finish(sent, result);
                }
                cx.notify();
            },
        );
        if !ok {
            self.trace.finish(sent, Err(SERVER_NOT_READY.to_owned()));
        }
    }

    fn toggle_context(&mut self, cx: &mut Context<Self>) {
        self.context_open = !self.context_open;
        if self.context_open {
            self.ensure_trace(false, cx);
        }
        cx.notify();
    }

    fn toggle_activity(&mut self, cx: &mut Context<Self>) {
        self.activity_open = !self.activity_open;
        self.sync_polling(cx);
        cx.notify();
    }

    /// The chat's bot panel opened or closed.
    pub fn set_inspector_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.inspector_open = open;
        self.sync_polling(cx);
    }

    /// Activity Monitor is on screen: expanded, in Dino's open bot panel, Developer mode on,
    /// and the chat shown.
    fn activity_shown(&self, cx: &gpui::App) -> bool {
        let s = self.app_state.read(cx);
        activity_on_screen(
            self.activity_open,
            self.inspector_open,
            s.developer_mode,
            s.active_bot_id.as_deref(),
            s.active_section == NavSection::Chat,
        )
    }

    /// Starts the 2 s host read while Activity Monitor is on screen; the loop ends as soon
    /// as it is not (collapsed, Developer mode off, panel closed, another bot or page).
    fn sync_polling(&mut self, cx: &mut Context<Self>) {
        if self.polling || snapshot_mode() || !self.activity_shown(cx) {
            return;
        }
        self.polling = true;
        self.read_host(cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(HOST_REFRESH_MS))
                    .await;
                let keep = this
                    .update(cx, |p, cx| {
                        let keep = p.activity_shown(cx);
                        if keep {
                            p.read_host(cx);
                        } else {
                            p.polling = false;
                        }
                        keep
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    fn read_host(&mut self, cx: &mut Context<Self>) {
        if self.host.loading {
            return;
        }
        let sent = self.host.start();
        let ok = request(
            &self.app_state,
            cx,
            move |api| async move {
                api.get::<HostMetrics>(HOST_PATH)
                    .await
                    .map_err(|e| e.message)
            },
            move |p: &mut Self, result, cx| {
                p.host.finish(sent, result);
                cx.notify();
            },
        );
        if !ok {
            self.host.finish(sent, Err(SERVER_NOT_READY.to_owned()));
        }
    }

    fn compact(&mut self, cx: &mut Context<Self>) {
        if self.compacting || snapshot_mode() {
            return;
        }
        let f = facts(&self.app_state, cx);
        let conversation = f.conversation_id.clone();
        let key = f.compact_key();
        self.compacting = true;
        self.compact_result = None;
        self.compact_key = key.clone();
        let ok = request(
            &self.app_state,
            cx,
            move |api| async move {
                api.compact_conversation(&conversation)
                    .await
                    .map(|r| r.status)
                    .map_err(|e| e.message)
            },
            move |p: &mut Self, result, cx| {
                p.compacting = false;
                p.compact_result = Some(result);
                p.compact_key = key;
                // The new state (compactedAt) arrives with the conversation feed.
                cx.notify();
            },
        );
        if !ok {
            self.compacting = false;
            self.compact_result = Some(Err(SERVER_NOT_READY.to_owned()));
        }
        cx.notify();
    }

    fn reading(
        &self,
        f: &ChatFacts,
    ) -> (
        Option<ConversationMetrics>,
        ContextReading,
        Option<SnapshotRef>,
    ) {
        let live = live_metrics(f.metrics.as_ref()).cloned();
        let span = self
            .trace
            .data
            .as_ref()
            .filter(|_| {
                snapshot_mode() || f.trace_key().as_deref() == Some(self.trace.key.as_str())
            })
            .and_then(|t| context_span(t, &f.conversation_id, live.as_ref()));
        let reading = context_reading(live.as_ref(), span);
        let snapshot = span.map(|s| {
            (
                s.trace_id.clone(),
                s.span_id.clone(),
                s.input_excerpt.clone(),
            )
        });
        (live, reading, snapshot)
    }

    fn context_body(&self, f: &ChatFacts, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let (live, r, snapshot) = self.reading(f);
        let compacted = f.metrics.is_some() && live.is_none();
        let Some(m) = live else {
            return v_flex()
                .gap_2()
                .child(muted(
                    if compacted { REFRESHED } else { NOT_MEASURED },
                    rush,
                ))
                .child(self.actions(f, &r, None, compacted, None, rush, cx))
                .into_any_element();
        };
        let meter =
            r.segments().map(|segs| {
                h_flex()
                    .w_full()
                    .h(px(8.0))
                    .rounded(RADIUS_PILL)
                    .bg(rush.fill)
                    .overflow_hidden()
                    .children(segs.into_iter().enumerate().map(
                        |(i, (label, color, tokens, frac))| {
                            let tip = format!("{label}: {}", super::model::compact(tokens));
                            div()
                                .id(SharedString::from(format!("context-seg-{i}")))
                                .h_full()
                                .w(relative(frac))
                                .bg(crate::views::metrics::series(rush, color))
                                .tooltip(move |w, cx| {
                                    gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                                })
                        },
                    ))
            });
        let loading_parts = r.parts.is_none() && self.trace.loading;
        let failed_parts = r.parts.is_none() && self.trace.error.is_some();
        v_flex()
            .gap_2()
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(r.title()),
                    )
                    .child(
                        div()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(r.amount()),
                    ),
            )
            .children(meter)
            .child(
                h_flex()
                    .justify_between()
                    .child(muted("Prompt caching", rush))
                    .child(muted(r.cache_line(), rush)),
            )
            .when(r.limit.is_none(), |this| {
                this.child(muted("Window limit unavailable", rush))
            })
            .children(r.rows().into_iter().map(|(label, color, amount, pct)| {
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .size(px(8.0))
                            .rounded(px(2.0))
                            .when(color > 0, |this| {
                                this.bg(crate::views::metrics::series(rush, color))
                            })
                            .when(color == 0, |this| this.border_1().border_color(rush.hair)),
                    )
                    .child(div().flex_1().min_w_0().child(muted(label, rush)))
                    .child(
                        div()
                            .w(px(48.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_right()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text)
                            .child(amount),
                    )
                    .child(
                        div()
                            .w(px(52.0))
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_right()
                            .child(muted(pct, rush)),
                    )
            }))
            .when(loading_parts, |this| {
                this.child(muted("Loading usage breakdown…", rush))
            })
            .when(failed_parts, |this| {
                this.child(
                    h_flex().child(
                        ghost_button("context-retry-breakdown")
                            .small()
                            .label("Retry breakdown")
                            .on_click(cx.listener(|p, _, _, cx| p.ensure_trace(true, cx))),
                    ),
                )
            })
            .child(self.actions(f, &r, Some(&m), compacted, snapshot, rush, cx))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn actions(
        &self,
        f: &ChatFacts,
        r: &ContextReading,
        metrics: Option<&ConversationMetrics>,
        compacted: bool,
        snapshot: Option<SnapshotRef>,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let blocked = compact_blocked(f.run_active, r.share());
        let result = self
            .compact_result
            .clone()
            .filter(|_| self.compact_key == f.compact_key());
        let done = matches!(&result, Some(Ok(status)) if status == "compacted");
        let label = if self.compacting {
            "Compacting…"
        } else if done {
            "Compacted"
        } else {
            "Compact session"
        };
        let model = metrics.map(|m| m.model.clone());
        let app_state = self.app_state.clone();
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        secondary_button("context-compact")
                            .small()
                            .label(label)
                            .loading(self.compacting)
                            .disabled(blocked.is_some() || self.compacting || done || compacted)
                            .tooltip(blocked.unwrap_or(COMPACT_HINT))
                            .on_click(cx.listener(|p, _, _, cx| p.compact(cx))),
                    )
                    .when_some(snapshot, |this, (trace, span, excerpt)| {
                        this.child(
                            action_icon("context-view", KitIcon::FileText, "View context")
                                .on_click(move |_, window, cx| {
                                    open_context(
                                        app_state.clone(),
                                        trace.clone(),
                                        span.clone(),
                                        excerpt.clone(),
                                        model.clone(),
                                        window,
                                        cx,
                                    )
                                }),
                        )
                    }),
            )
            .when_some(result, |this, result| {
                this.child(match result {
                    Ok(status) if status == "unchanged" => {
                        muted("No older history to compact.", rush)
                    }
                    Ok(_) => div().into_any_element(),
                    Err(e) => muted(format!("Could not compact session. {e}"), rush),
                })
            })
            .into_any_element()
    }

    fn activity_body(&self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let Some(h) = &self.host.data else {
            return match &self.host.error {
                Some(_) => self.host_error(false, rush, cx),
                None => muted(HOST_MEASURING, rush),
            };
        };
        v_flex()
            .gap_2()
            .when(self.host.error.is_some(), |this| {
                this.child(self.host_error(true, rush, cx))
            })
            .children(h.rows().into_iter().map(|(label, value, bar)| {
                v_flex()
                    .gap_1()
                    .child(
                        h_flex().justify_between().child(muted(label, rush)).child(
                            div()
                                .text_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(value),
                        ),
                    )
                    .when_some(bar, |this, frac| {
                        this.child(
                            div()
                                .w_full()
                                .h(px(4.0))
                                .rounded(RADIUS_PILL)
                                .bg(rush.fill)
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(frac))
                                        .rounded(RADIUS_PILL)
                                        .bg(rush.series.indigo),
                                ),
                        )
                    })
            }))
            .child(
                h_flex()
                    .justify_between()
                    .child(muted(
                        if self.app_state.read(cx).server_is_remote() {
                            "Server uptime"
                        } else {
                            "Host uptime"
                        },
                        rush,
                    ))
                    .child(muted(h.uptime(), rush)),
            )
            .into_any_element()
    }

    fn host_error(&self, has_sample: bool, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap_1()
            .items_start()
            .child(
                div()
                    .w_full()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.danger)
                    .child(host_error_line(has_sample)),
            )
            .child(
                secondary_button("host-retry")
                    .small()
                    .label("Retry")
                    .disabled(self.host.loading)
                    .on_click(cx.listener(|p, _, _, cx| p.read_host(cx))),
            )
            .into_any_element()
    }
}

/// One accordion item: header (title, summary on the right, chevron) and its body.
fn item(
    id: &'static str,
    title: &'static str,
    summary: Option<AnyElement>,
    open: bool,
    body: Option<AnyElement>,
    rush: &RushTheme,
    on_toggle: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    v_flex()
        .w_full()
        .child(
            h_flex()
                .id(id)
                .h(px(36.0))
                .px_2()
                .gap_2()
                .items_center()
                .rounded(px(7.0))
                .cursor_pointer()
                .hover(|s| s.bg(rush.fill))
                .on_click(on_toggle)
                .child(
                    div()
                        .flex_1()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(title),
                )
                .children(summary)
                .child(
                    gpui_component::Icon::new(if open {
                        IconName::ChevronUp
                    } else {
                        IconName::ChevronDown
                    })
                    .size(px(14.0))
                    .text_color(rush.icon),
                ),
        )
        .when_some(body.filter(|_| open), |this, body| {
            this.child(div().px_2().pb_2().child(body))
        })
        .into_any_element()
}

impl Render for DevPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let f = facts(&self.app_state, cx);
        #[cfg(feature = "visual-snapshot")]
        self.open_from_snapshot(&f, window, cx);
        let _ = &window;
        let (_, r, _) = self.reading(&f);
        let context_summary = if self.context_open {
            None
        } else {
            Some(match r.share() {
                Some(p) => h_flex()
                    .gap_1p5()
                    .items_center()
                    .child(
                        div()
                            .w(px(80.0))
                            .h(px(4.0))
                            .rounded(RADIUS_PILL)
                            .bg(rush.fill)
                            .child(
                                div()
                                    .h_full()
                                    .w(relative((p / 100.0).clamp(0.0, 1.0) as f32))
                                    .rounded(RADIUS_PILL)
                                    .bg(rush.series.indigo),
                            ),
                    )
                    .child(muted(format!("{p:.1}%"), &rush))
                    .into_any_element(),
                None => muted("Unavailable", &rush),
            })
        };
        let activity_summary = self.activity_open.then(|| {
            muted(
                host_summary(self.host.data.is_some(), self.host.error.is_some()),
                &rush,
            )
        });
        let entity = cx.entity();
        let entity2 = entity.clone();
        let context_body = self.context_open.then(|| self.context_body(&f, &rush, cx));
        let activity_body = self.activity_open.then(|| self.activity_body(&rush, cx));
        // The numbers are the server's machine, which may not be this computer.
        let activity_title = if self.app_state.read(cx).server_is_remote() {
            "Server activity"
        } else {
            "Activity Monitor"
        };
        v_flex()
            .w_full()
            .p(px(3.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(rush.hair)
            .bg(rush.canvas)
            .child(item(
                "dev-context",
                "Context",
                context_summary,
                self.context_open,
                context_body,
                &rush,
                move |_, _, cx| entity.update(cx, |p, cx| p.toggle_context(cx)),
            ))
            .child(item(
                "dev-activity",
                activity_title,
                activity_summary,
                self.activity_open,
                activity_body,
                &rush,
                move |_, _, cx| entity2.update(cx, |p, cx| p.toggle_activity(cx)),
            ))
    }
}

#[cfg(feature = "visual-snapshot")]
impl DevPanel {
    /// Opens the dialog a capture scene asks for, once.
    fn open_from_snapshot(&self, f: &ChatFacts, window: &mut Window, cx: &mut Context<Self>) {
        let app_state = self.app_state.clone();
        if let Some(id) =
            super::snapshot::take("openTrace").and_then(|v| v.as_str().map(str::to_owned))
        {
            window.defer(cx, move |window, cx| {
                super::open_trace(app_state, id, window, cx)
            });
            return;
        }
        if super::snapshot::take("openContext").is_some() {
            let (live, _, snap) = self.reading(f);
            if let Some((trace, span, excerpt)) = snap {
                let model = live.map(|m| m.model);
                window.defer(cx, move |window, cx| {
                    open_context(app_state, trace, span, excerpt, model, window, cx)
                });
            }
        }
    }
}

fn muted(text: impl Into<SharedString>, rush: &RushTheme) -> AnyElement {
    div()
        .text_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text.into())
        .into_any_element()
}

// ---------- Context details ----------

struct ContextDetails {
    app_state: Entity<AppState>,
    path: String,
    excerpt: Option<String>,
    snapshot: Slot<Option<ContextSnapshot>>,
    section: usize,
    raw: bool,
}

const SECTION_LABELS: [&str; 7] = [
    "System prompt",
    "Workspace instructions",
    "Session context",
    "Tool definitions",
    "Messages",
    "Attached context",
    "Tool results",
];

#[allow(clippy::too_many_arguments)]
fn open_context(
    app_state: Entity<AppState>,
    trace: String,
    span: String,
    excerpt: Option<String>,
    model: Option<String>,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let view = cx.new(|cx| {
        let mut d = ContextDetails {
            app_state,
            path: context_path(&trace, &span),
            excerpt,
            snapshot: Slot::default(),
            section: 0,
            raw: false,
        };
        #[cfg(feature = "visual-snapshot")]
        if let Some(f) = super::snapshot::current() {
            d.snapshot.data = f
                .get("snapshot")
                .map(|v| serde_json::from_value(v.clone()).unwrap_or(None));
            d.raw = f
                .get("contextRaw")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            if let Some(i) = f.get("contextSection").and_then(|v| v.as_u64()) {
                d.section = i as usize;
            }
        }
        d.load(cx);
        d
    });
    let subtitle: SharedString = match model {
        Some(m) => format!("Latest recorded request · {m}").into(),
        None => "Latest recorded request".into(),
    };
    window.open_dialog(cx, move |d, window, cx| {
        let h = (f32::from(window.viewport_size().height) - 200.0).clamp(300.0, 640.0);
        d.title(
            v_flex().child("Context details").child(
                div()
                    .text_size(TYPE_MICRO)
                    .font_weight(FontWeight::NORMAL)
                    .child(subtitle.clone()),
            ),
        )
        .w(px(760.0))
        .child(div().h(px(h)).child(view.clone()))
        .entrance(dialog_entrance())
        .map(|d| dialog_surface(d, cx.rush_theme()))
    });
}

impl ContextDetails {
    fn load(&mut self, cx: &mut Context<Self>) {
        if snapshot_mode() {
            return;
        }
        let path = self.path.clone();
        let sent = self.snapshot.start();
        let ok = request(
            &self.app_state,
            cx,
            move |api| async move {
                api.get::<Option<ContextSnapshot>>(&path)
                    .await
                    .map_err(|e| e.message)
            },
            move |d: &mut Self, result, cx| {
                d.snapshot.finish(sent, result);
                cx.notify();
            },
        );
        if !ok {
            self.snapshot.finish(sent, Err(SERVER_NOT_READY.to_owned()));
        }
        cx.notify();
    }
}

impl Render for ContextDetails {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let body = match (&self.snapshot.data, &self.snapshot.error) {
            (None, Some(_)) => v_flex()
                .gap_2()
                .child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.danger)
                        .child("Could not load context."),
                )
                .child(
                    h_flex().child(
                        secondary_button("context-details-retry")
                            .small()
                            .label("Try again")
                            .disabled(self.snapshot.loading)
                            .on_click(cx.listener(|d, _, _, cx| d.load(cx))),
                    ),
                )
                .into_any_element(),
            (None, None) => h_flex()
                .gap_2()
                .child(Spinner::new().small())
                .child(muted("Loading context…", &rush))
                .into_any_element(),
            (Some(None), _) => v_flex()
                .gap_2()
                .child(muted(SNAPSHOT_MISSING, &rush))
                .when_some(self.excerpt.clone().filter(|e| !e.is_empty()), |this, e| {
                    this.child(
                        div()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child("Saved input excerpt"),
                    )
                    .child(code(e, &rush))
                })
                .into_any_element(),
            (Some(Some(snap)), _) => {
                let entity = cx.entity();
                let entity2 = entity.clone();
                let label = SECTION_LABELS[self.section.min(SECTION_LABELS.len() - 1)];
                let section = snap
                    .sections
                    .iter()
                    .find(|s| s.label == label)
                    .cloned()
                    .unwrap_or_default();
                let picker = secondary_button("context-section")
                    .small()
                    .label(label)
                    .icon(IconName::ChevronDown)
                    .dropdown_menu(move |menu, _, _| {
                        SECTION_LABELS.iter().enumerate().fold(
                            menu.min_w(px(220.0)),
                            |menu, (i, l)| {
                                let entity = entity.clone();
                                menu.item(PopupMenuItem::new(*l).checked(*l == label).on_click(
                                    move |_, _, cx| {
                                        entity.update(cx, |d, cx| {
                                            d.section = i;
                                            cx.notify();
                                        })
                                    },
                                ))
                            },
                        )
                    });
                let mode = segmented(
                    "context-mode",
                    &[(false, "Formatted"), (true, "Raw")],
                    self.raw,
                    &rush,
                    move |raw, _, cx| {
                        entity2.update(cx, |d, cx| {
                            d.raw = raw;
                            cx.notify();
                        })
                    },
                );
                let text = if section.content.trim().is_empty() {
                    muted(SNAPSHOT_EMPTY, &rush)
                } else if self.raw {
                    code(section.content.clone(), &rush)
                } else {
                    v_flex()
                        .gap_3()
                        .children(
                            format_section(label, &section.content)
                                .into_iter()
                                .enumerate()
                                .map(|(i, b)| {
                                    v_flex()
                                        .gap_1()
                                        .when(i > 0, |this| {
                                            this.pt_3().border_t_1().border_color(rush.hair)
                                        })
                                        .when_some(b.heading, |this, h| {
                                            this.child(
                                                div()
                                                    .text_size(TYPE_SECONDARY)
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(rush.text)
                                                    .child(h),
                                            )
                                        })
                                        .when(!b.body.is_empty(), |this| {
                                            this.child(
                                                div()
                                                    .text_size(TYPE_SECONDARY)
                                                    .text_color(rush.text)
                                                    .child(b.body),
                                            )
                                        })
                                        .when_some(b.schema, |this, schema| {
                                            this.child(muted("Parameters", &rush))
                                                .child(code(schema, &rush))
                                        })
                                }),
                        )
                        .into_any_element()
                };
                v_flex()
                    .size_full()
                    .min_h_0()
                    .gap_2()
                    .child(h_flex().gap_2().child(picker).child(mode))
                    .when(section.truncated, |this| {
                        this.child(muted(SNAPSHOT_TRUNCATED, &rush))
                    })
                    .child(
                        div()
                            .id("context-details-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scrollbar()
                            .child(text),
                    )
                    .into_any_element()
            }
        };
        v_flex()
            .size_full()
            .gap_2()
            .child(div().flex_1().min_h_0().child(body))
            .when(matches!(self.snapshot.data, Some(Some(_))), |this| {
                this.child(muted(SNAPSHOT_FOOTER, &rush))
            })
    }
}

fn code(text: impl Into<SharedString>, rush: &RushTheme) -> AnyElement {
    div()
        .p_2()
        .rounded(RADIUS_SM)
        .bg(rush.sunken)
        .font_family(MONO_FONT_FAMILY)
        .text_size(TYPE_MICRO)
        .text_color(rush.text)
        .child(text.into())
        .into_any_element()
}
