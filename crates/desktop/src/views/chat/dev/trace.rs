//! The message trace browser (web `MessageTrace`): recent traces on the left, the span tree
//! with timing bars in the middle, the selected span on the right. Reads only while open:
//! every 2 s while a span runs, every 5 s otherwise.

use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, Utc};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    Disableable as _, IconName, WindowExt as _, h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::model::{
    NO_SPANS, NO_TRACES, PAGE, SpanFilter, StatusFilter, TimeFilter, TraceDetail, TraceList,
    TraceScope, detail_blocks, detail_refresh_ms, detail_sections, history_line, pager_label,
    row_tokens, trace_duration, trace_path, traces_path,
};
use super::{SERVER_NOT_READY, pill, request, snapshot_mode, status_color};
use crate::fonts::MONO_FONT_FAMILY;
use crate::state::AppState;
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, RADIUS_SM, RushTheme, SmoothHoverExt as _, TYPE_HEADLINE, TYPE_MICRO,
    TYPE_SECONDARY, TYPE_TITLE, action_icon, secondary_button, segmented,
};
use crate::views::settings::usage::Slot;

const LOAD_TITLE: &str = "Couldn't load the trace";

pub struct TraceBrowser {
    app_state: Entity<AppState>,
    /// The trace the browser was opened for; "Back to original trace" returns to it.
    origin: String,
    trace_id: String,
    detail: Slot<TraceDetail>,
    list: Slot<TraceList>,
    filter: SpanFilter,
    scope: TraceScope,
    status: StatusFilter,
    time: TimeFilter,
    offset: usize,
    opened_at: DateTime<Utc>,
    selected: Option<String>,
    collapsed: HashSet<String>,
    show_tokens: bool,
}

/// Opens the browser for `trace_id` in a dialog sized to the window.
pub fn open_trace(
    app_state: Entity<AppState>,
    trace_id: String,
    window: &mut Window,
    cx: &mut App,
) {
    let browser = cx.new(|cx| TraceBrowser::new(app_state, trace_id, cx));
    window.open_dialog(cx, move |d, window, cx| {
        let size = window.viewport_size();
        let w = (f32::from(size.width) - 48.0).clamp(640.0, 1200.0);
        let h = (f32::from(size.height) - 160.0).clamp(360.0, 720.0);
        crate::theme::dialog_frame(d, crate::theme::DialogWidth::Viewer(px(w)), cx)
            .p_0()
            .close_button(false)
            .child(div().h(px(h)).child(browser.clone()))
    });
}

impl TraceBrowser {
    fn new(app_state: Entity<AppState>, trace_id: String, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            app_state,
            origin: trace_id.clone(),
            trace_id,
            detail: Slot::default(),
            list: Slot::default(),
            filter: SpanFilter::All,
            scope: TraceScope::Conversation,
            status: StatusFilter::Any,
            time: TimeFilter::Any,
            offset: 0,
            opened_at: Utc::now(),
            selected: None,
            collapsed: HashSet::new(),
            show_tokens: true,
        };
        #[cfg(feature = "visual-snapshot")]
        this.apply_snapshot();
        if !snapshot_mode() {
            this.load_detail(cx);
            this.load_list(cx);
            // Two loops, one per pane; each stops when the dialog (and so this view) is gone.
            cx.spawn(async move |this, cx| {
                loop {
                    let Ok(ms) =
                        this.read_with(cx, |b, _| detail_refresh_ms(b.detail.data.as_ref()))
                    else {
                        break;
                    };
                    cx.background_executor()
                        .timer(Duration::from_millis(ms))
                        .await;
                    if this.update(cx, |b, cx| b.load_detail(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(5_000))
                        .await;
                    if this.update(cx, |b, cx| b.load_list(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        this
    }

    #[cfg(feature = "visual-snapshot")]
    fn apply_snapshot(&mut self) {
        let Some(f) = super::snapshot::current() else {
            return;
        };
        self.detail.data = f
            .get("trace")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        self.detail.error = f
            .get("traceError")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        self.list.data = f
            .get("traces")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        if let Some(label) = f.get("traceFilter").and_then(|v| v.as_str()) {
            self.filter = SpanFilter::ALL
                .into_iter()
                .find(|s| s.label() == label)
                .unwrap_or_default();
        }
        if let Some(d) = &self.detail.data {
            self.trace_id = d.trace_id.clone();
            self.selected = d.default_selection();
        }
    }

    fn load_detail(&mut self, cx: &mut Context<Self>) {
        if self.detail.loading {
            return;
        }
        let path = trace_path(&self.trace_id);
        let key = self.trace_id.clone();
        let sent = self.detail.start();
        let ok = request(
            &self.app_state,
            cx,
            move |api| async move { api.get::<TraceDetail>(&path).await.map_err(|e| e.message) },
            move |b: &mut Self, result, cx| {
                // An answer for a trace no longer shown is dropped.
                if b.trace_id != key {
                    return;
                }
                let first = b.detail.data.is_none();
                b.detail.finish(sent, result);
                if first
                    || b.selected
                        .as_ref()
                        .is_none_or(|s| b.detail.data.as_ref().is_some_and(|d| d.span(s).is_none()))
                {
                    b.selected = b
                        .detail
                        .data
                        .as_ref()
                        .and_then(TraceDetail::default_selection);
                }
                cx.notify();
            },
        );
        if !ok {
            self.detail.finish(sent, Err(SERVER_NOT_READY.to_owned()));
        }
        cx.notify();
    }

    fn load_list(&mut self, cx: &mut Context<Self>) {
        let path = traces_path(
            self.scope,
            self.status,
            self.time,
            self.offset,
            self.opened_at,
        );
        let sent = self.list.start();
        let ok = request(
            &self.app_state,
            cx,
            move |api| async move { api.get::<TraceList>(&path).await.map_err(|e| e.message) },
            move |b: &mut Self, result, cx| {
                b.list.finish(sent, result);
                cx.notify();
            },
        );
        if !ok {
            self.list.finish(sent, Err(SERVER_NOT_READY.to_owned()));
        }
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if snapshot_mode() {
            return;
        }
        self.load_detail(cx);
        self.load_list(cx);
    }

    fn show_trace(&mut self, id: String, cx: &mut Context<Self>) {
        if id == self.trace_id {
            return;
        }
        self.trace_id = id;
        // Keep the generation so an answer for the previous trace cannot land; the span
        // filter stays as the reader chose it.
        self.detail.data = None;
        self.detail.error = None;
        self.detail.loading = false;
        self.selected = None;
        self.collapsed.clear();
        if !snapshot_mode() {
            self.load_detail(cx);
        }
        cx.notify();
    }

    fn set_list_filter(&mut self, apply: impl FnOnce(&mut Self), cx: &mut Context<Self>) {
        apply(self);
        self.offset = 0;
        if !snapshot_mode() {
            self.load_list(cx);
        }
        cx.notify();
    }

    fn page(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.offset = if forward {
            self.offset + PAGE
        } else {
            self.offset.saturating_sub(PAGE)
        };
        if !snapshot_mode() {
            self.load_list(cx);
        }
        cx.notify();
    }

    fn header(&self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let loading = self.detail.loading || self.list.loading;
        h_flex()
            .h(px(44.0))
            .px_4()
            .gap_3()
            .items_center()
            .border_b_1()
            .border_color(rush.hair)
            .child(
                div()
                    .type_size(TYPE_HEADLINE)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text)
                    .child("Trace"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_family(MONO_FONT_FAMILY)
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .child(self.trace_id.clone()),
            )
            .when(self.trace_id != self.origin, |this| {
                let origin = self.origin.clone();
                this.child(
                    action_icon("trace-back", KitIcon::ArrowLeft, "Back to original trace")
                        .on_click(cx.listener(move |b, _, _, cx| b.show_trace(origin.clone(), cx))),
                )
            })
            .child(segmented(
                "trace-filter",
                &SpanFilter::ALL.map(|f| (f, f.label())),
                self.filter,
                rush,
                move |next, _, cx| {
                    entity.update(cx, |b, cx| {
                        b.filter = next;
                        cx.notify();
                    })
                },
            ))
            .child(
                action_icon("trace-refresh", KitIcon::RotateCw, "Refresh traces")
                    .disabled(loading)
                    .on_click(cx.listener(|b, _, _, cx| b.refresh(cx))),
            )
            .child(
                action_icon("trace-done", KitIcon::X, "Close trace")
                    .on_click(|_, window, cx| window.close_dialog(cx)),
            )
            .into_any_element()
    }

    fn menu<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        options: &[T],
        chosen: T,
        label: fn(T) -> &'static str,
        set: fn(&mut Self, T),
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let options = options.to_vec();
        secondary_button(id)
            .label(label(chosen))
            .icon(IconName::ChevronDown)
            .dropdown_menu(move |menu, _, _| {
                options.iter().fold(menu.min_w(px(200.0)), |menu, o| {
                    let (entity, o) = (entity.clone(), *o);
                    menu.item(PopupMenuItem::new(label(o)).checked(o == chosen).on_click(
                        move |_, _, cx| {
                            entity.update(cx, |b, cx| b.set_list_filter(|b| set(b, o), cx))
                        },
                    ))
                })
            })
            .into_any_element()
    }

    fn history(&self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let total = self.list.data.as_ref().map(|l| l.total);
        let items = self
            .list
            .data
            .as_ref()
            .map(|l| l.items.clone())
            .unwrap_or_default();
        let body = match (&self.list.data, &self.list.error) {
            (None, Some(err)) => error_state("trace-list-retry", err.clone(), rush, cx, |b, cx| {
                b.load_list(cx)
            }),
            (None, None) => loading_state(rush),
            (Some(_), _) if items.is_empty() => muted(NO_TRACES, rush),
            (Some(_), _) => v_flex()
                .children(items.into_iter().enumerate().map(|(i, t)| {
                    let current = t.trace_id == self.trace_id;
                    let id = t.trace_id.clone();
                    v_flex()
                        .rounded(crate::theme::RADIUS_SM)
                        .id(SharedString::from(format!("trace-history-{i}")))
                        .px_2()
                        .py_1p5()
                        .gap_0p5()
                        .cursor_pointer()
                        .bg(if current {
                            rush.selection
                        } else {
                            gpui::transparent_black()
                        })
                        .smooth()
                        .transition_bg()
                        .when(!current, |this| this.hover_bg(rush.fill))
                        .active_bg(rush.selection)
                        .on_click(cx.listener(move |b, _, _, cx| b.show_trace(id.clone(), cx)))
                        .child(
                            h_flex()
                                .w_full()
                                .min_w_0()
                                .gap_2()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .type_size(TYPE_SECONDARY)
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rush.text)
                                        .child(t.name.clone()),
                                )
                                .child(pill(t.status.clone(), status_color(&t.status, rush))),
                        )
                        .when_some(t.failure_class.clone(), |this, f| {
                            this.child(div().type_size(TYPE_MICRO).text_color(rush.danger).child(f))
                        })
                        .child(mono(history_line(&t), rush))
                }))
                .into_any_element(),
        };
        let pager = total
            .and_then(|t| pager_label(self.offset, t))
            .map(|label| {
                let total = total.unwrap_or_default() as usize;
                h_flex()
                    .gap_2()
                    .items_center()
                    .justify_between()
                    .child(
                        action_icon("trace-prev", KitIcon::ChevronLeft, "Previous traces")
                            .disabled(self.offset == 0)
                            .on_click(cx.listener(|b, _, _, cx| b.page(false, cx))),
                    )
                    .child(muted(label, rush))
                    .child(
                        action_icon("trace-next", KitIcon::ChevronRight, "Next traces")
                            .disabled(self.offset + PAGE >= total)
                            .on_click(cx.listener(|b, _, _, cx| b.page(true, cx))),
                    )
            });
        v_flex()
            .size_full()
            .min_h_0()
            .gap_2()
            .p_3()
            .child(
                h_flex()
                    .gap_1()
                    .child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child("Recent traces"),
                    )
                    .when_some(total, |this, t| {
                        this.child(muted(super::model::integer(Some(t)), rush))
                    }),
            )
            .child(self.menu(
                "trace-scope",
                &TraceScope::ALL,
                self.scope,
                TraceScope::label,
                |b, v| b.scope = v,
                cx,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap_1()
                    .child(self.menu(
                        "trace-status",
                        &StatusFilter::ALL,
                        self.status,
                        StatusFilter::label,
                        |b, v| b.status = v,
                        cx,
                    ))
                    .child(self.menu(
                        "trace-time",
                        &TimeFilter::ALL,
                        self.time,
                        TimeFilter::label,
                        |b, v| b.time = v,
                        cx,
                    )),
            )
            .when_some(
                self.list.data.as_ref().and(self.list.error.clone()),
                |this, err| {
                    this.child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.danger)
                            .child(err),
                    )
                },
            )
            .child(
                div()
                    .id("trace-history-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(body),
            )
            .children(pager)
            .into_any_element()
    }

    fn tree(&self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let detail = match (&self.detail.data, &self.detail.error) {
            (Some(d), _) => d,
            (None, Some(err)) => {
                return error_state("trace-detail-retry", err.clone(), rush, cx, |b, cx| {
                    b.load_detail(cx)
                });
            }
            (None, None) => return loading_state(rush),
        };
        let Some(root) = detail.root() else {
            return muted(NO_SPANS, rush);
        };
        let failure: HashSet<String> = detail.failure_path().into_iter().collect();
        let cause = detail.failure_span().map(|s| s.span_id.clone());
        let rows = detail.rows(self.filter, &self.collapsed);
        let summary = v_flex()
            .gap_1()
            .pb_2()
            .border_b_1()
            .border_color(rush.hair)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(pill(root.status.clone(), status_color(&root.status, rush)))
                    .child(
                        div()
                            .type_size(TYPE_HEADLINE)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(root.name.clone()),
                    )
                    .child(muted(root.kind.clone(), rush)),
            )
            .child(mono(detail.summary_line(), rush))
            .when_some(detail.failure_link(), |this, link| {
                let target = cause.clone();
                this.child(
                    div()
                        .id("trace-failure-link")
                        .cursor_pointer()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.danger)
                        .hover(|s| s.underline())
                        .on_click(cx.listener(move |b, _, _, cx| {
                            b.selected = target.clone();
                            b.filter = SpanFilter::All;
                            b.collapsed.clear();
                            cx.notify();
                        }))
                        .child(link),
                )
            });
        let list =
            if rows.is_empty() {
                muted(NO_SPANS, rush)
            } else {
                v_flex()
                    .children(rows.into_iter().enumerate().map(|(i, row)| {
                        let Some(s) = detail.span(&row.span_id) else {
                            return div().into_any_element();
                        };
                        let selected = self.selected.as_deref() == Some(s.span_id.as_str());
                        let on_path = failure.contains(&s.span_id);
                        let collapsed = self.collapsed.contains(&s.span_id);
                        let (left, width) = detail.bar(s).unwrap_or((0.0, 0.0));
                        let id = s.span_id.clone();
                        let toggle_id = s.span_id.clone();
                        let icon = match s.kind.as_str() {
                            "llm_call" => IconName::Bot,
                            "tool_call" => IconName::Settings,
                            _ => IconName::Map,
                        };
                        h_flex()
                            .rounded(crate::theme::RADIUS_SM)
                            .id(SharedString::from(format!("trace-span-{i}")))
                            .h(px(30.0))
                            .pr_2()
                            .pl(px(row.depth as f32 * 16.0 + 8.0))
                            .gap_1p5()
                            .items_center()
                            .cursor_pointer()
                            .bg(if selected {
                                rush.selection
                            } else if on_path {
                                rush.danger_surface
                            } else {
                                gpui::transparent_black()
                            })
                            .smooth()
                            .transition_bg()
                            .when(!selected, |this| this.hover_bg(rush.fill))
                            .active_bg(rush.selection)
                            .on_click(cx.listener(move |b, _, _, cx| {
                                b.selected = Some(id.clone());
                                cx.notify();
                            }))
                            .child(div().w(px(16.0)).when(row.has_children, |this| {
                                this.child(
                                    crate::theme::icon_button_xs(SharedString::from(format!(
                                        "trace-toggle-{i}"
                                    )))
                                    .icon(if collapsed {
                                        IconName::ChevronRight
                                    } else {
                                        IconName::ChevronDown
                                    })
                                    .tooltip(if collapsed {
                                        format!("Expand {}", s.name)
                                    } else {
                                        format!("Collapse {}", s.name)
                                    })
                                    .on_click(cx.listener(move |b, _, _, cx| {
                                        cx.stop_propagation();
                                        if !b.collapsed.remove(&toggle_id) {
                                            b.collapsed.insert(toggle_id.clone());
                                        }
                                        cx.notify();
                                    })),
                                )
                            }))
                            .child(
                                gpui_component::Icon::new(icon)
                                    .size(crate::theme::ICON_MD)
                                    .text_color(rush.icon),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(72.0))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text)
                                    .child(s.name.clone()),
                            )
                            .when(cause.as_deref() == Some(s.span_id.as_str()), |this| {
                                this.child(pill("root cause", rush.danger))
                            })
                            .when_some(s.failure_class.clone(), |this, f| {
                                this.child(pill(f, rush.danger))
                            })
                            .when(s.failure_class.is_none() && s.status == "running", |this| {
                                this.child(pill("running", status_color("running", rush)))
                            })
                            .when(self.show_tokens, |this| {
                                this.child(
                                    div()
                                        .w(px(120.0))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .text_right()
                                        .child(mono(row_tokens(s), rush)),
                                )
                            })
                            .child(
                                div()
                                    .relative()
                                    .w(px(72.0))
                                    .h(px(4.0))
                                    .rounded(crate::theme::RADIUS_MARK)
                                    .bg(rush.fill)
                                    .child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .h_full()
                                            .left(relative(left))
                                            .w(relative(width))
                                            .rounded(crate::theme::RADIUS_MARK)
                                            .bg(status_color(&s.status, rush)),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(64.0))
                                    .text_right()
                                    .child(mono(trace_duration(s.duration_ms), rush)),
                            )
                            .into_any_element()
                    }))
                    .into_any_element()
            };
        v_flex()
            .size_full()
            .min_h_0()
            .gap_2()
            .p_3()
            .child(summary)
            .when_some(self.detail.error.clone(), |this, err| {
                this.child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.danger)
                        .child(err),
                )
            })
            .child(
                div()
                    .id("trace-tree-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(list),
            )
            .into_any_element()
    }

    fn details(&self, rush: &RushTheme) -> AnyElement {
        let Some(detail) = &self.detail.data else {
            return div().into_any_element();
        };
        let Some(s) = self.selected.as_deref().and_then(|id| detail.span(id)) else {
            return div()
                .p_3()
                .child(muted("Select a span.", rush))
                .into_any_element();
        };
        let is_cause = detail
            .failure_span()
            .is_some_and(|c| c.span_id == s.span_id);
        v_flex()
            .id("trace-details-scroll")
            .size_full()
            .min_h_0()
            .p_3()
            .gap_3()
            .overflow_y_scrollbar()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(mono(s.kind.clone(), rush))
                    .when(is_cause, |this| {
                        this.child(
                            h_flex()
                                .items_center()
                                .gap_1p5()
                                .child(crate::theme::status_dot(crate::theme::DotTone::Bad, rush))
                                .child(
                                    div()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.danger)
                                        .child("Root cause"),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .type_size(TYPE_TITLE)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text)
                    .child(s.name.clone()),
            )
            .child(
                h_flex()
                    .gap_1p5()
                    .child(pill(s.status.clone(), status_color(&s.status, rush)))
                    .when_some(s.failure_class.clone(), |this, f| {
                        this.child(pill(f, rush.danger))
                    }),
            )
            .children(detail_sections(s).into_iter().map(|(title, rows)| {
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(title),
                    )
                    .children(rows.into_iter().map(|(label, value)| {
                        h_flex()
                            .rounded(crate::theme::RADIUS_SM)
                            .items_start()
                            .py_1()
                            .child(
                                div()
                                    .w(px(118.0))
                                    .flex_shrink_0()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text)
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child(value),
                            )
                    }))
            }))
            .children(detail_blocks(s).into_iter().map(|(title, text)| {
                v_flex()
                    .gap_1()
                    .child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(title),
                    )
                    .child(
                        div()
                            .p_2()
                            .rounded(RADIUS_SM)
                            .bg(rush.sunken)
                            .font_family(MONO_FONT_FAMILY)
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text)
                            .child(text),
                    )
            }))
            .into_any_element()
    }
}

impl Render for TraceBrowser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let width = f32::from(window.viewport_size().width);
        let (left, right) = match width {
            w if w < 1000.0 => (200.0, 240.0),
            w if w < 1100.0 => (220.0, 300.0),
            _ => (280.0, 360.0),
        };
        // Narrow: the token column gives way to span names (the detail pane still has them).
        self.show_tokens = width >= 1000.0;
        v_flex().size_full().child(self.header(&rush, cx)).child(
            h_flex()
                .flex_1()
                .min_h_0()
                .items_start()
                .child(
                    div()
                        .w(px(left))
                        .h_full()
                        .flex_shrink_0()
                        .border_r_1()
                        .border_color(rush.hair)
                        .child(self.history(&rush, cx)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(self.tree(&rush, cx)),
                )
                .child(
                    div()
                        .w(px(right))
                        .h_full()
                        .flex_shrink_0()
                        .border_l_1()
                        .border_color(rush.hair)
                        .child(self.details(&rush)),
                ),
        )
    }
}

fn muted(text: impl Into<SharedString>, rush: &RushTheme) -> AnyElement {
    div()
        .type_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text.into())
        .into_any_element()
}

fn mono(text: impl Into<SharedString>, rush: &RushTheme) -> AnyElement {
    div()
        .font_family(MONO_FONT_FAMILY)
        .type_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text.into())
        .into_any_element()
}

fn loading_state(rush: &RushTheme) -> AnyElement {
    crate::theme::loading_line("Loading trace…", rush)
        .p_3()
        .into_any_element()
}

fn error_state(
    id: &'static str,
    err: String,
    rush: &RushTheme,
    cx: &mut Context<TraceBrowser>,
    retry: fn(&mut TraceBrowser, &mut Context<TraceBrowser>),
) -> AnyElement {
    crate::theme::load_failed(
        id,
        LOAD_TITLE,
        &err,
        cx.listener(move |b, _, _, cx| retry(b, cx)),
        rush,
    )
    .p_6()
    .into_any_element()
}
