//! Settings › Usage shows bot consumption and cost from `/api/metrics`.
//! Developer mode adds diagnostics and detailed tabs.

mod analysis;
mod dreaming;
mod model;
mod quota;
mod tabs;
mod tools;
mod work_log;

pub(crate) use model::Slot;
pub(crate) use quota::*;

#[cfg(test)]
mod analysis_tests;
#[cfg(test)]
mod usage_tests;

/// Fixture seam for `capture_ui`: the page normally loads from the server.
#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use std::cell::RefCell;

    use serde_json::Value;

    thread_local! {
        static FIXTURE: RefCell<Option<Value>> = const { RefCell::new(None) };
    }

    /// `{"overview": {...} | "error": "...", "refreshError": "...", "range": "24h"}`;
    /// `None` clears it.
    pub fn set(fixture: Option<Value>) {
        FIXTURE.with(|f| *f.borrow_mut() = fixture);
    }

    pub(super) fn current() -> Option<Value> {
        FIXTURE.with(|f| f.borrow().clone())
    }
}

use gpui::{
    AnyElement, App, Bounds, Context, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement, PathBuilder, Render, SharedString, StatefulInteractiveElement as _,
    Styled, Subscription, Window, canvas, div, point, prelude::FluentBuilder as _, px, relative,
    size,
};
use gpui_component::{Disableable, h_flex, tooltip::Tooltip, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::{AgentSummary, agent_display_name};
use crate::state::{AppState, NavSection, SettingsSectionKind};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_PILL, RushTheme, SmoothHoverExt as _, TYPE_BODY, TYPE_MICRO,
    TYPE_TITLE, segmented,
};
use crate::views::chat::avatar::render_bot_avatar;

use self::model::{
    Kpi, LOAD_ERROR_TITLE, LoadState, MetricsRange, NO_MEASUREMENTS, NO_SERIES, Overview,
    SERVER_NOT_READY, compact, duration, label, latency_tooltip, metrics_path, money, nice_max,
    number, percent, token_stack, token_tooltip, tz_offset_minutes,
};
use crate::theme::TypeScale as _;

const CHART_HEIGHT: f32 = 132.0;
const BAR_MAX_WIDTH: f32 = 28.0;
const SPARK_HEIGHT: f32 = 22.0;
const AXIS_WIDTH: f32 = 44.0;

/// Whether `UsagePanel` should reload overview (and force-refresh the active tab once
/// overview lands) on an `AppState` notification. Reloads when the panel becomes visible
/// or owes an initial/post-reconnect load, while suppressing duplicate in-flight loads.
fn should_reload_on_usage_observe(
    visible: bool,
    was_visible: bool,
    needs_load: bool,
    loading: bool,
) -> bool {
    visible && !loading && (!was_visible || needs_load)
}

pub(super) struct UsagePanel {
    app_state: Entity<AppState>,
    range: MetricsRange,
    load: LoadState,
    /// A read is owed: set at start and when one was refused because the server was not
    /// ready, so the page loads by itself once it is.
    needs_load: bool,
    was_visible: bool,
    /// The Developer-mode tabs, each loaded only while it is shown.
    tabs: tabs::TabsState,
    log: work_log::Log,
    dream: dreaming::DreamState,
    show_dream: bool,
    last_connection_generation: u64,
    last_server_identity: Option<crate::state::ServerIdentity>,
    _subscriptions: Vec<Subscription>,
}

impl UsagePanel {
    fn hydrate_overview_from_cache(
        &mut self,
        identity: Option<&crate::state::ServerIdentity>,
    ) -> bool {
        let Some(entry) = identity.and_then(crate::client::settings_cache::load_entry) else {
            return false;
        };
        let Some(raw) = entry.usage_overviews.get(self.range.as_str()) else {
            return false;
        };
        let Ok(overview) = serde_json::from_value::<Overview>(raw.clone()) else {
            return false;
        };
        self.load.data = Some(overview);
        self.load.error = None;
        true
    }

    pub(super) fn new(app_state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let (initial_gen, initial_identity) = {
            let s = app_state.read(cx);
            (s.connection_generation, s.server_identity())
        };
        // Loads when the section is shown and the server is ready; no polling.
        let sub = cx.observe(&app_state, |this, state, cx| {
            #[cfg(feature = "visual-snapshot")]
            if snapshot::current().is_some() {
                return;
            }
            let (next_gen, next_identity) = {
                let s = state.read(cx);
                (s.connection_generation, s.server_identity())
            };
            match super::classify_connection_change(
                this.last_connection_generation,
                next_gen,
                this.last_server_identity.as_ref(),
                next_identity.as_ref(),
            ) {
                super::ConnectionChange::SwitchedServer => {
                    this.last_server_identity = next_identity.clone();
                    this.last_connection_generation = next_gen;
                    this.load = LoadState::default();
                    this.needs_load = true;
                    this.tabs = tabs::TabsState::default();
                    this.log.reset();
                    this.dream.reset();
                    this.hydrate_overview_from_cache(next_identity.as_ref());
                }
                super::ConnectionChange::ReconnectedSameServer => {
                    this.last_connection_generation = next_gen;
                    this.needs_load = true;
                    this.tabs.mark_stale();
                    this.dream.mark_stale();
                    if this.load.loading {
                        this.load.generation += 1;
                        this.load.loading = false;
                    }
                }
                super::ConnectionChange::None => {}
            }
            let visible = this.visible(cx);
            let should_reload = should_reload_on_usage_observe(
                visible,
                this.was_visible,
                this.needs_load,
                this.load.loading,
            );
            this.was_visible = visible;
            if should_reload {
                this.reload(cx);
            } else if visible && !this.load.loading {
                // A tab shown again (Developer mode turned back on, or sub-tab switched)
                // loads when its range or filter changed meanwhile or it never loaded.
                this.ensure_tab(false, cx);
            }
        });
        let mut panel = Self {
            app_state,
            range: MetricsRange::default(),
            load: LoadState::default(),
            needs_load: true,
            was_visible: false,
            tabs: tabs::TabsState::default(),
            log: work_log::Log::default(),
            dream: dreaming::DreamState::default(),
            show_dream: false,
            last_connection_generation: initial_gen,
            last_server_identity: initial_identity.clone(),
            _subscriptions: vec![sub],
        };
        #[cfg(feature = "visual-snapshot")]
        {
            panel.apply_snapshot();
            if snapshot::current().is_some() {
                panel.was_visible = panel.visible(cx);
                return panel;
            }
        }
        panel.hydrate_overview_from_cache(initial_identity.as_ref());
        if panel.visible(cx) {
            panel.was_visible = true;
            panel.reload(cx);
        }
        panel
    }

    #[cfg(feature = "visual-snapshot")]
    fn apply_snapshot(&mut self) {
        let Some(fixture) = snapshot::current() else {
            return;
        };
        self.range = match fixture.get("range").and_then(|v| v.as_str()) {
            Some("24h") => MetricsRange::Day,
            Some("30d") => MetricsRange::Month,
            _ => MetricsRange::Week,
        };
        self.log.apply_snapshot(&fixture);
        self.dream.apply_snapshot(&fixture);
        self.show_dream = fixture["showDream"].as_bool().unwrap_or(false);
        self.load.data = fixture
            .get("overview")
            .and_then(|v| serde_json::from_value(v.clone()).ok());
        self.load.error = fixture
            .get("error")
            .or_else(|| fixture.get("refreshError"))
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        self.load.loading = fixture
            .get("loading")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.needs_load = false;
        self.tabs.apply_snapshot(&fixture);
    }

    fn visible(&self, cx: &App) -> bool {
        let state = self.app_state.read(cx);
        state.active_section == NavSection::Settings
            && state.active_settings_section == SettingsSectionKind::Usage
            && state.server_status.is_ready()
    }

    /// Always sends a fresh read for the current range; an older one is ignored when it
    /// lands, and the figures shown stay until the new answer does.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "visual-snapshot")]
        if snapshot::current().is_some() {
            self.load.loading = true;
            cx.notify();
            return;
        }
        let state = self.app_state.read(cx);
        let Some(api) = state.api.clone().filter(|_| state.server_status.is_ready()) else {
            self.load.error = Some(SERVER_NOT_READY.to_owned());
            self.needs_load = true;
            cx.notify();
            return;
        };
        let rt = state.runtime().clone();
        let req_identity = state.server_identity();
        let range_key = self.range.as_str().to_owned();
        self.needs_load = false;
        self.tabs.mark_stale();
        self.dream.mark_stale();
        if self.show_dream {
            self.load_dream(true, cx);
        }
        if let Some(id) = self.log.agent.clone() {
            self.show_tasks(id, cx);
        }
        let sent = self.load.start();
        let offset = tz_offset_minutes(chrono::Local::now().offset().local_minus_utc());
        let path = metrics_path(self.range, offset);
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt.spawn(async move {
            let res = match api.get_json(&path).await {
                Ok(raw) => serde_json::from_value::<Overview>(raw.clone())
                    .map(|overview| (overview, raw))
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.message),
            };
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            // A dropped request still ends the loading state, with an error.
            let result = rx
                .await
                .unwrap_or_else(|_| Err("The request stopped before it answered.".to_owned()));
            let _ = this.update(cx, |panel, cx| {
                let (parsed, raw_to_cache) = match result {
                    Ok((overview, raw)) => (Ok(overview), Some(raw)),
                    Err(err) => (Err(err), None),
                };
                // Only an applied, successful answer reloads the shown tab: the tabs read its
                // `since`, so a stale or failed one would send the old range.
                let applied = panel.load.generation == sent && parsed.is_ok();
                panel.load.finish(sent, parsed);
                if applied {
                    if let (Some(raw), Some(identity)) = (raw_to_cache, req_identity)
                        && panel.last_server_identity.as_ref() == Some(&identity)
                    {
                        let rt = panel.app_state.read(cx).runtime().clone();
                        crate::client::settings_cache::update_entry(
                            &identity,
                            rt.handle(),
                            |entry| {
                                entry.usage_overviews.insert(range_key, raw);
                            },
                        );
                    }
                    panel.ensure_tab(true, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn set_range(&mut self, range: MetricsRange, cx: &mut Context<Self>) {
        if self.range == range {
            return;
        }
        self.range = range;
        let identity = self.app_state.read(cx).server_identity();
        self.hydrate_overview_from_cache(identity.as_ref());
        self.reload(cx);
    }
}

fn heading(text: impl Into<SharedString>, rush: &RushTheme) -> AnyElement {
    crate::theme::section_heading(div())
        .text_color(rush.text)
        .child(text.into())
        .into_any_element()
}

fn muted(text: impl Into<SharedString>, rush: &RushTheme) -> AnyElement {
    div()
        .type_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text.into())
        .into_any_element()
}

fn series_color(rush: &RushTheme, index: usize) -> Hsla {
    match index {
        1 => rush.series.slate,
        2 => rush.series.mist,
        3 => rush.series.indigo,
        4 => rush.series.magenta,
        5 => rush.series.green,
        6 => rush.series.amber,
        7 => rush.series.pink,
        _ => rush.series.grey,
    }
}

fn sparkline(values: &[f64], color: Hsla) -> AnyElement {
    let max = values
        .iter()
        .cloned()
        .fold(0.0_f64, f64::max)
        .max(f64::MIN_POSITIVE);
    h_flex()
        .h(px(SPARK_HEIGHT))
        .w_full()
        .items_end()
        .gap(px(1.0))
        .children(values.iter().map(|v| {
            div()
                .flex_1()
                .h(relative((v / max).clamp(0.0, 1.0) as f32))
                .min_h(px(1.0))
                .rounded_t(px(1.0))
                .bg(color.opacity(0.7))
        }))
        .into_any_element()
}

fn kpi_card(kpi: &Kpi, rush: &RushTheme) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_1()
        .child(muted(kpi.name, rush))
        .child(
            div()
                .type_size(TYPE_TITLE)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rush.text)
                .child(kpi.value.clone()),
        )
        // One line, kept even when empty, so the tiles of a row stay the same height.
        .child(
            div()
                .h(px(16.0))
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .truncate()
                .child(kpi.detail.clone().unwrap_or_default()),
        )
        .when(!kpi.values.is_empty(), |this| {
            this.child(sparkline(&kpi.values, series_color(rush, kpi.index)))
        })
        .into_any_element()
}

fn legend(items: &[(&str, Hsla)], rush: &RushTheme) -> AnyElement {
    h_flex()
        .flex_wrap()
        .gap_x_3()
        .gap_y_1()
        .children(items.iter().map(|(name, color)| {
            h_flex()
                .gap_1()
                .items_center()
                .child(
                    div()
                        .size(px(8.0))
                        .rounded(crate::theme::RADIUS_MARK)
                        .bg(*color),
                )
                .child(muted(name.to_string(), rush))
        }))
        .into_any_element()
}

fn x_axis(labels: &[String], rush: &RushTheme) -> AnyElement {
    if labels.len() == 7 {
        return h_flex()
            .children(labels.iter().map(|label| {
                div()
                    .flex_1()
                    .text_center()
                    .child(muted(label.clone(), rush))
            }))
            .into_any_element();
    }
    h_flex()
        .justify_between()
        .when_some(labels.first(), |this, first| {
            this.child(muted(first.clone(), rush))
        })
        .when(labels.len() > 1, |this| {
            this.child(muted(labels.last().cloned().unwrap_or_default(), rush))
        })
        .into_any_element()
}

/// Left axis: the rounded top, its half and zero, written with `format`.
fn y_axis(top: f64, format: fn(Option<f64>) -> String, rush: &RushTheme) -> AnyElement {
    v_flex()
        .w(px(AXIS_WIDTH))
        .h(px(CHART_HEIGHT))
        .flex_shrink_0()
        .justify_between()
        .items_end()
        .children([top, top / 2.0, 0.0].map(|v| muted(format(Some(v)), rush)))
        .into_any_element()
}

/// Hair grid lines at the axis ticks, behind the plot.
fn grid(rush: &RushTheme) -> AnyElement {
    v_flex()
        .absolute()
        .size_full()
        .justify_between()
        .children((0..3).map(|_| div().w_full().h(px(1.0)).bg(rush.hair)))
        .into_any_element()
}

/// One hover target per bucket, carrying that bucket's card.
fn hover_column(id: String, card: String) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .flex_1()
        .h_full()
        .tooltip(move |window, cx| Tooltip::new(card.clone()).build(window, cx))
}

fn plot(axis: AnyElement, body: AnyElement, labels: &[String], rush: &RushTheme) -> AnyElement {
    v_flex()
        .gap_1()
        .child(
            h_flex().gap_2().items_start().child(axis).child(
                div()
                    .relative()
                    .flex_1()
                    .h(px(CHART_HEIGHT))
                    .child(grid(rush))
                    .child(body),
            ),
        )
        .child(div().pl(px(AXIS_WIDTH + 8.0)).child(x_axis(labels, rush)))
        .into_any_element()
}

/// One column of a chart, `share` of the plot tall: its values stacked from the first at the
/// foot, in their colours. It is never wider than reads as a bar, and only its top is round.
fn bar(stack: &[f64], colors: &[Hsla], share: f64) -> gpui::Div {
    let total: f64 = stack.iter().sum();
    let parts = stack
        .iter()
        .enumerate()
        .rev()
        .filter(|(_, v)| **v > 0.0)
        .enumerate()
        .map(|(nth, (i, v))| {
            div()
                .w_full()
                .h(relative((v / total) as f32))
                .when(nth == 0, |part| part.rounded_t(crate::theme::RADIUS_SM))
                .bg(colors[i % colors.len()])
        });
    v_flex()
        .w_full()
        .max_w(px(BAR_MAX_WIDTH))
        .mx_auto()
        .h(relative(share as f32))
        .children(parts)
}

fn token_chart(data: &Overview, developer: bool, rush: &RushTheme) -> AnyElement {
    let colors = [
        rush.series.magenta.opacity(0.55),
        rush.series.mist,
        rush.series.indigo,
    ];
    let labels = data.bucket_labels();
    let stacks: Vec<[f64; 3]> = data.timeline.iter().map(token_stack).collect();
    let top = nice_max(
        stacks
            .iter()
            .map(|s| s.iter().sum::<f64>())
            .fold(0.0_f64, f64::max),
    );
    let columns = h_flex()
        .absolute()
        .size_full()
        .items_end()
        .gap(px(2.0))
        .children(
            data.timeline
                .iter()
                .zip(stacks)
                .enumerate()
                .map(|(i, (bucket, stack))| {
                    let total: f64 = stack.iter().sum();
                    let label = labels.get(i).cloned().unwrap_or_default();
                    let tip = if developer {
                        token_tooltip(&label, bucket)
                    } else {
                        format!("{label}, {} tokens", number(Some(total)))
                    };
                    let stack = if developer { stack } else { [0., 0., total] };
                    hover_column(format!("metrics-token-{i}"), tip)
                        .flex()
                        .flex_col()
                        .justify_end()
                        .when(total > 0.0, |column| {
                            column.child(bar(&stack, &colors, total / top))
                        })
                }),
        );
    v_flex()
        .gap_1p5()
        .when(developer, |this| {
            this.child(legend(
                &[
                    ("Cached input", colors[0]),
                    ("Input", colors[1]),
                    ("Output", colors[2]),
                ],
                rush,
            ))
        })
        .child(plot(
            y_axis(top, compact, rush),
            columns.into_any_element(),
            &labels,
            rush,
        ))
        .into_any_element()
}

/// Latency as two lines (web `MetricChart lines`); an unmeasured bucket breaks the line.
fn latency_chart(data: &Overview, rush: &RushTheme) -> AnyElement {
    let colors = [rush.series.slate, rush.series.mist];
    let labels = data.bucket_labels();
    let series: [Vec<Option<f64>>; 2] = [
        data.timeline.iter().map(|b| b.avg_latency_ms).collect(),
        data.timeline.iter().map(|b| b.avg_ttft_ms).collect(),
    ];
    let top = nice_max(
        series
            .iter()
            .flatten()
            .flatten()
            .cloned()
            .fold(0.0_f64, f64::max),
    );
    let count = data.timeline.len().max(1);
    let lines = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            let at = |i: usize, v: f64| {
                point(
                    bounds.origin.x + px((i as f32 + 0.5) / count as f32 * w),
                    bounds.origin.y + px(h - (v / top) as f32 * h),
                )
            };
            for (values, color) in series.iter().zip(colors) {
                let mut path: Option<PathBuilder> = None;
                let mut flush = |path: &mut Option<PathBuilder>| {
                    if let Some(b) = path.take()
                        && let Ok(built) = b.build()
                    {
                        window.paint_path(built, color);
                    }
                };
                for (i, v) in values.iter().enumerate() {
                    match v {
                        Some(v) => {
                            let p = at(i, *v);
                            match path.as_mut() {
                                Some(b) => b.line_to(p),
                                None => {
                                    let mut b = PathBuilder::stroke(px(1.75));
                                    b.move_to(p);
                                    path = Some(b);
                                }
                            }
                        }
                        None => flush(&mut path),
                    }
                }
                flush(&mut path);
                // A dot on every measured point, so a lone bucket between gaps still shows.
                for (i, v) in values.iter().enumerate() {
                    if let Some(v) = v {
                        let c = at(i, *v);
                        window.paint_quad(
                            gpui::fill(
                                Bounds::new(
                                    point(c.x - px(2.5), c.y - px(2.5)),
                                    size(px(5.0), px(5.0)),
                                ),
                                color,
                            )
                            .corner_radii(px(2.5)),
                        );
                    }
                }
            }
        },
    )
    .absolute()
    .size_full();
    let hovers = h_flex()
        .absolute()
        .size_full()
        .children(data.timeline.iter().enumerate().map(|(i, b)| {
            let label = labels.get(i).cloned().unwrap_or_default();
            hover_column(format!("metrics-latency-{i}"), latency_tooltip(&label, b))
        }));
    v_flex()
        .gap_1p5()
        .child(legend(
            &[("Full response", colors[0]), ("First token", colors[1])],
            rush,
        ))
        .child(plot(
            y_axis(top, duration, rush),
            div()
                .absolute()
                .size_full()
                .child(lines)
                .child(hovers)
                .into_any_element(),
            &labels,
            rush,
        ))
        .into_any_element()
}

fn chart_section(title: &'static str, chart: Option<AnyElement>, rush: &RushTheme) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_2()
        .child(heading(title, rush))
        .child(chart.unwrap_or_else(|| {
            div()
                .h(px(CHART_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .child(muted(NO_SERIES, rush))
                .into_any_element()
        }))
        .into_any_element()
}

fn bot_usage(
    data: &Overview,
    agents: &[AgentSummary],
    rush: &RushTheme,
    cx: &Context<UsagePanel>,
) -> AnyElement {
    let total = data.totals.total_tokens.unwrap_or_default();
    let cell = |text: String, header: bool| {
        div()
            .w(px(94.))
            .flex_shrink_0()
            .text_right()
            .type_size(if header { TYPE_MICRO } else { TYPE_BODY })
            .text_color(if header { rush.text_muted } else { rush.text })
            .truncate()
            .child(text)
    };
    v_flex()
        .w_full()
        .child(
            h_flex()
                .items_center()
                .pb_2()
                .border_b_1()
                .border_color(rush.hair)
                .child(div().flex_1().child(heading("Model Usage by Bot", rush)))
                .children(["Tokens", "Tokens / turn", "Est. cost"].map(|s| cell(s.into(), true)))
                .child(div().w(px(28.)).flex_shrink_0()),
        )
        // Rows reach past the table by their inset, so their cells line up with its header.
        .child(
            v_flex().mx(px(-8.0)).pt_1().children(
                data.by_consumption()
                    .into_iter()
                    .enumerate()
                    .map(|(i, bot)| {
                        let id = &bot.agent_id;
                        let agent = agents.iter().find(|a| a.id == *id);
                        let name = if id.is_empty() {
                            "Unassigned"
                        } else {
                            agent_display_name(id, agents)
                        };
                        let share = (total > 0.).then(|| (bot.total_tokens / total).clamp(0., 1.));
                        let mut tip = format!("{name}, {} tokens", number(Some(bot.total_tokens)));
                        if share.is_some() {
                            tip.push_str(&format!(" ({})", percent(share)));
                        }
                        if let Some(turns) = bot.turns {
                            tip.push_str(&format!(
                                ", {turns} {}",
                                if turns == 1 { "turn" } else { "turns" }
                            ));
                        } else {
                            tip.push_str(", turn count unavailable");
                        }
                        if bot.cost_usd.is_none() {
                            tip.push_str(", incomplete pricing");
                        }
                        let selected = id.clone();
                        h_flex()
                            .id(SharedString::from(format!("usage-bot-{i}")))
                            .px_2()
                            .rounded(crate::theme::RADIUS_MD)
                            .smooth()
                            .when(!id.is_empty(), |row| {
                                row.cursor_pointer()
                                    .hover_bg(rush.item)
                                    .active_bg(rush.selection)
                                    .on_click(cx.listener(move |panel, _, _, cx| {
                                        panel.show_tasks(selected.clone(), cx)
                                    }))
                            })
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            .w_full()
                            .items_center()
                            .py_2()
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_2()
                                    .items_center()
                                    .when(!id.is_empty(), |row| {
                                        row.child(render_bot_avatar(agent, id, 24., cx))
                                    })
                                    .child(
                                        div()
                                            .truncate()
                                            .type_size(TYPE_BODY)
                                            .text_color(rush.text)
                                            .child(name.to_owned()),
                                    ),
                            )
                            .when_some(share, |row, fraction| {
                                row.child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .h(px(4.))
                                        .rounded(RADIUS_PILL)
                                        .bg(rush.fill)
                                        .child(
                                            div()
                                                .h_full()
                                                .rounded(RADIUS_PILL)
                                                .w(relative(fraction as f32))
                                                .bg(rush.series.indigo),
                                        ),
                                )
                            })
                            .child(cell(compact(Some(bot.total_tokens)), false))
                            .child(cell(compact(bot.tokens_per_turn()), false))
                            .child(cell(money(bot.cost_usd), false))
                            .child(div().w(px(28.)).flex_shrink_0().flex().justify_end().when(
                                !id.is_empty(),
                                |row| {
                                    row.child(
                                        gpui_component::Icon::new(KitIcon::ChevronRight)
                                            .size(crate::theme::ICON_MD)
                                            .text_color(rush.icon),
                                    )
                                },
                            ))
                    }),
            ),
        )
        .into_any_element()
}

fn overview(
    data: &Overview,
    developer: bool,
    agents: &[AgentSummary],
    rush: &RushTheme,
    cx: &Context<UsagePanel>,
) -> AnyElement {
    let kpis = if developer {
        data.kpis()
    } else {
        data.plain_kpis()
    };
    let secondary = if developer {
        data.secondary()
    } else {
        Vec::new()
    };
    let (tokens, latency) = (
        data.has_token_measurements(),
        developer && data.has_latency_measurements(),
    );
    let top = if developer || data.bots.is_empty() {
        data.top_models()
    } else {
        Vec::new()
    };
    let groups = if developer {
        data.state_groups()
    } else {
        Vec::new()
    };

    let charts = if tokens || latency {
        h_flex()
            .gap_6()
            .items_start()
            .when(tokens, |this| {
                this.child(chart_section(
                    "Token Usage",
                    data.has_token_timeline()
                        .then(|| token_chart(data, developer, rush)),
                    rush,
                ))
            })
            .when(latency, |this| {
                this.child(chart_section(
                    "Latency",
                    data.has_latency_timeline()
                        .then(|| latency_chart(data, rush)),
                    rush,
                ))
            })
            .into_any_element()
    } else if developer {
        muted(NO_MEASUREMENTS, rush)
    } else {
        muted("No tokens used in this range.", rush)
    };

    v_flex()
        .w_full()
        .gap_6()
        .child(
            h_flex()
                .gap_6()
                .items_start()
                .children(kpis.iter().map(|k| kpi_card(k, rush))),
        )
        .when(!data.bots.is_empty(), |this| {
            this.child(bot_usage(data, agents, rush, cx))
        })
        .when(!secondary.is_empty(), |this| {
            this.child(
                h_flex()
                    .gap_6()
                    .items_start()
                    .children(secondary.into_iter().map(|(name, value, detail)| {
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(muted(name, rush))
                            .child(
                                div()
                                    .type_size(TYPE_BODY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rush.text)
                                    .child(value),
                            )
                            .when_some(detail, |this, d| this.child(muted(d, rush)))
                    })),
            )
        })
        .child(charts)
        .when(!top.is_empty() || !groups.is_empty(), |this| {
            this.child(
                h_flex()
                    .gap_6()
                    .items_start()
                    .when(!top.is_empty(), |this| {
                        this.child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap_2()
                                .child(heading("Tokens by Model", rush))
                                .children(top.iter().enumerate().map(|(i, (m, share))| {
                                    let card = format!("{}: {}", m.provider, m.model);
                                    h_flex()
                                        .id(SharedString::from(format!("metrics-model-{i}")))
                                        .pt_1()
                                        .tooltip(move |window, cx| {
                                            Tooltip::new(card.clone()).build(window, cx)
                                        })
                                        .gap_2()
                                        .items_center()
                                        .child(
                                            div()
                                                .w(px(120.0))
                                                .truncate()
                                                .type_size(TYPE_MICRO)
                                                .text_color(rush.text)
                                                .child(m.model.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .h(px(4.0))
                                                .rounded(RADIUS_PILL)
                                                .bg(rush.fill)
                                                .child(
                                                    div()
                                                        .h_full()
                                                        .rounded(RADIUS_PILL)
                                                        .w(relative(share.unwrap_or(0.0) as f32))
                                                        .bg(series_color(rush, i % 4 + 1)),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w(px(44.0))
                                                .text_right()
                                                .type_size(TYPE_MICRO)
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(rush.text)
                                                .child(compact(Some(m.total_tokens))),
                                        )
                                        .child(
                                            div()
                                                .w(px(48.0))
                                                .text_right()
                                                .flex_shrink_0()
                                                .whitespace_nowrap()
                                                .child(muted(percent(*share), rush)),
                                        )
                                })),
                        )
                    })
                    .when(!groups.is_empty(), |this| {
                        this.child(
                            v_flex()
                                .w(px(220.0))
                                .gap_4()
                                .children(groups.into_iter().map(|(title, items)| {
                                    v_flex().gap_1().child(heading(title, rush)).children(
                                        items.into_iter().map(|item| {
                                            h_flex()
                                                .pt_1()
                                                .justify_between()
                                                .child(muted(label(&item.label), rush))
                                                .child(
                                                    div()
                                                        .type_size(TYPE_MICRO)
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(rush.text)
                                                        .child(number(Some(item.count))),
                                                )
                                        }),
                                    )
                                })),
                        )
                    }),
            )
        })
        .into_any_element()
}

impl Render for UsagePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let ready = self.app_state.read(cx).server_status.is_ready();
        let range = self.range;
        let entity = cx.entity();
        let range_control = segmented(
            "metrics-range",
            &MetricsRange::ALL.map(|r| (r, r.as_str())),
            range,
            &rush,
            move |next, _, cx| entity.update(cx, |panel, cx| panel.set_range(next, cx)),
        )
        .toolbar()
        .disabled(!ready);
        let refresh =
            crate::theme::action_icon("metrics-refresh", KitIcon::RotateCw, "Refresh usage")
                .loading(self.load.loading)
                .disabled(!ready || self.load.loading)
                .on_click(cx.listener(|this, _, _, cx| this.reload(cx)));

        let header = crate::shell::window_drag(h_flex().id("metrics-header"))
            .w_full()
            .justify_between()
            .items_center()
            .gap_4()
            .child(
                crate::theme::page_title(div())
                    .text_color(rush.text)
                    .child("Usage"),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(range_control)
                    .child(crate::theme::toolbar_group([refresh], &rush)),
            );

        // Without data the page is the failure: the shared notice with Try again. With older
        // data still shown, a failed refresh is one error line above it.
        let error_block = |message: String, retry: bool, cx: &mut Context<Self>| {
            if retry {
                crate::theme::notice(
                    LOAD_ERROR_TITLE,
                    crate::theme::plain_reason(&message),
                    Some(
                        crate::theme::retry_button("metrics-retry")
                            .disabled(!ready || self.load.loading)
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
                            .into_any_element(),
                    ),
                    &rush,
                )
                .py_6()
                .into_any_element()
            } else {
                crate::theme::error_line(
                    &format!(
                        "{LOAD_ERROR_TITLE}. {}",
                        crate::theme::plain_reason(&message)
                    ),
                    &rush,
                )
                .into_any_element()
            }
        };

        let tab = self.shown_tab(cx);
        let developer = self.app_state.read(cx).developer_mode;
        let data = self.load.data.clone();
        let body = match (&data, self.load.error.clone()) {
            (Some(data), err) => v_flex()
                .gap_4()
                .when_some(err, |this, e| this.child(error_block(e, false, cx)))
                .child(self.view_control(tab, developer, &rush, cx))
                .child(if self.show_dream {
                    self.dream_view(&rush, cx)
                } else if tab == analysis::UsageTab::Overview && self.log.agent.is_some() {
                    self.task_history(&rush, cx)
                } else if tab == analysis::UsageTab::Overview {
                    overview(data, developer, &self.app_state.read(cx).agents, &rush, cx)
                } else {
                    self.render_tab(tab, data, &rush, cx)
                })
                .into_any_element(),
            (None, Some(err)) => error_block(err, true, cx),
            (None, None) => crate::theme::loading_line("Loading usage…", &rush).into_any_element(),
        };

        v_flex().w_full().gap_6().child(header).child(body)
    }
}
