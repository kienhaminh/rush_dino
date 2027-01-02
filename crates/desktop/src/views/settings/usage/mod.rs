//! Settings › Usage: displays real aggregated token, cache, latency, and trace statistics from
//! `GET /api/metrics` (`TraceMetrics`).

mod model;
pub(crate) use model::Slot;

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

    /// `{"overview": {...} | "error": "...", "range": "24h" | "7d" | "30d" | "All"}`;
    /// `None` clears it.
    pub fn set(fixture: Option<Value>) {
        FIXTURE.with(|f| *f.borrow_mut() = fixture);
    }

    pub(super) fn current() -> Option<Value> {
        FIXTURE.with(|f| f.borrow().clone())
    }
}

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, IntoElement, ParentElement, Render, Styled,
    Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::{AgentSummary, agent_display_name};
use crate::state::{AppState, NavSection, SettingsSectionKind};
use crate::theme::TypeScale as _;
use crate::theme::{
    ActiveRushTheme as _, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE,
    action_icon, segmented,
};
use crate::views::chat::avatar::render_bot_avatar;
use crate::views::settings::components::{
    GROUP_GAP, inline_feedback, page_title_row, settings_group,
};

use self::model::{
    BotMetrics, KindMetrics, LOAD_ERROR_TITLE, LoadState, MetricsRange, ModelMetrics,
    NO_MEASUREMENTS, SERVER_NOT_READY, TraceMetrics, compact, duration, label, metrics_path,
    number, percent,
};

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
    needs_load: bool,
    was_visible: bool,
    last_connection_generation: u64,
    last_server_identity: Option<crate::state::ServerIdentity>,
    _subscriptions: Vec<Subscription>,
}

impl UsagePanel {
    fn hydrate_from_cache(&mut self, identity: Option<&crate::state::ServerIdentity>) -> bool {
        let Some(entry) = identity.map(crate::client::cache::app::load_settings) else {
            return false;
        };
        let Some(raw) = entry.usage_overviews.get(self.range.cache_key()) else {
            return false;
        };
        let Ok(metrics) = serde_json::from_value::<TraceMetrics>(raw.clone()) else {
            return false;
        };
        self.load.data = Some(metrics);
        self.load.error = None;
        true
    }

    pub(super) fn new(app_state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        let (initial_gen, initial_identity) = {
            let s = app_state.read(cx);
            (s.connection_generation, s.server_identity())
        };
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
                    this.hydrate_from_cache(next_identity.as_ref());
                }
                super::ConnectionChange::ReconnectedSameServer => {
                    this.last_connection_generation = next_gen;
                    this.needs_load = true;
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
            }
        });
        let mut panel = Self {
            app_state,
            range: MetricsRange::default(),
            load: LoadState::default(),
            needs_load: true,
            was_visible: false,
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
        panel.hydrate_from_cache(initial_identity.as_ref());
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
            Some("All") => MetricsRange::All,
            _ => MetricsRange::Week,
        };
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
    }

    fn visible(&self, cx: &App) -> bool {
        let state = self.app_state.read(cx);
        state.active_section == NavSection::Settings
            && state.active_settings_section == SettingsSectionKind::Usage
            && state.server_status.is_ready()
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "visual-snapshot")]
        if snapshot::current().is_some() {
            self.load.loading = true;
            cx.notify();
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.needs_load = true;
            self.load.error = Some(SERVER_NOT_READY.to_owned());
            cx.notify();
            return;
        };
        self.needs_load = false;
        let range = self.range;
        let path = metrics_path(range, chrono::Utc::now());
        let generation = self.load.start();
        let conn_gen = self.last_connection_generation;
        let rt = self.app_state.read(cx).runtime().clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt.spawn(async move {
            let res = api.get_json(&path).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let Ok(res) = rx.await else {
                return;
            };
            let _ = this.update(cx, |panel, cx| {
                if panel.last_connection_generation != conn_gen {
                    return;
                }
                match res {
                    Ok(raw) => match serde_json::from_value::<TraceMetrics>(raw.clone()) {
                        Ok(metrics) => {
                            let state = panel.app_state.read(cx);
                            if let Some(identity) = state.server_identity() {
                                let key = range.cache_key().to_owned();
                                let rt = state.runtime().clone();
                                crate::client::cache::app::update_settings(
                                    &identity,
                                    rt.handle(),
                                    |entry| {
                                        entry.usage_overviews.insert(key, raw);
                                    },
                                );
                            }
                            panel.load.finish(generation, Ok(metrics));
                        }
                        Err(err) => {
                            panel
                                .load
                                .finish(generation, Err(format!("Could not read usage: {err}")));
                        }
                    },
                    Err(err) => {
                        panel.load.finish(generation, Err(err.message));
                    }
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
        self.hydrate_from_cache(identity.as_ref());
        self.reload(cx);
    }
}

impl Render for UsagePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let (server_ready, agents) = {
            let s = self.app_state.read(cx);
            (s.server_status.is_ready(), s.agents.clone())
        };

        let range_options: Vec<(MetricsRange, &'static str)> = MetricsRange::ALL
            .into_iter()
            .map(|r| (r, r.as_str()))
            .collect();
        let panel_entity = cx.entity();
        let range_picker = segmented(
            "usage-range",
            &range_options,
            self.range,
            &rush,
            move |range, _, cx| {
                panel_entity.update(cx, |this, cx| this.set_range(range, cx));
            },
        );
        let refresh = action_icon(
            "usage-refresh",
            KitIcon::RotateCw,
            if self.load.loading {
                "Refreshing usage…"
            } else {
                "Refresh usage"
            },
        )
        .loading(self.load.loading)
        .disabled(self.load.loading || !server_ready)
        .on_click(cx.listener(|this, _, _, cx| this.reload(cx)));

        let header = page_title_row(
            "Usage",
            [
                range_picker.into_any_element(),
                crate::theme::toolbar_group([refresh]).into_any_element(),
            ],
            &rush,
        );

        let mut root = v_flex().w_full().gap(GROUP_GAP).child(header);

        if let Some(error) = self.load.error.as_deref() {
            if self.load.data.is_none() {
                let entity = cx.entity();
                root = root.child(
                    crate::theme::load_failed(
                        "usage-retry",
                        LOAD_ERROR_TITLE,
                        error,
                        move |_, _, cx| entity.update(cx, |this, cx| this.reload(cx)),
                        &rush,
                    )
                    .py_6(),
                );
                return root;
            }
            root = root.child(inline_feedback(error, true, &rush));
        }

        let Some(metrics) = self.load.data.as_ref() else {
            root = root.child(
                div()
                    .py_4()
                    .child(crate::theme::loading_line("Loading usage…", &rush)),
            );
            return root;
        };

        if metrics.is_empty() {
            root = root
                .child(crate::theme::notice("No usage yet", NO_MEASUREMENTS, None, &rush).py_6());
            return root;
        }

        root = root.child(render_summary_cards(metrics, &rush));
        root = root.child(render_token_breakdown(metrics, &rush));

        if !metrics.by_bot.is_empty() {
            root = root.child(render_by_bot(&metrics.by_bot, &agents, &rush, cx));
        }
        if !metrics.by_model.is_empty() {
            root = root.child(render_by_model(&metrics.by_model, &rush));
        }
        if !metrics.by_kind.is_empty() {
            root = root.child(render_by_kind(&metrics.by_kind, &rush));
        }

        root
    }
}

fn render_summary_cards(metrics: &TraceMetrics, rush: &RushTheme) -> AnyElement {
    let cards = [
        (
            "Total tokens",
            compact(metrics.total_tokens()),
            format!(
                "{} in, {} out",
                compact(metrics.prompt_tokens),
                compact(metrics.completion_tokens)
            ),
        ),
        (
            "Prompt cache",
            percent(metrics.cache_hit_rate),
            format!("{} cached read", compact(metrics.cache_read_tokens)),
        ),
        (
            "Traces",
            number(Some(metrics.traces as f64)),
            if metrics.failed_traces > 0 {
                format!("{} failed", number(Some(metrics.failed_traces as f64)))
            } else {
                format!("{} LLM calls", number(Some(metrics.llm_calls as f64)))
            },
        ),
        (
            "Avg latency",
            duration(metrics.avg_duration_ms),
            format!("TTFT {}", duration(metrics.avg_ttft_ms)),
        ),
    ];

    h_flex()
        .w_full()
        .gap_3()
        .flex_wrap()
        .children(cards.into_iter().map(|(title, value, sub)| {
            v_flex()
                .flex_1()
                .min_w(px(140.0))
                .p_3()
                .gap_1()
                .rounded(crate::theme::RADIUS_MD)
                .bg(rush.surface)
                .border_1()
                .border_color(rush.hair)
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child(title),
                )
                .child(
                    div()
                        .type_size(TYPE_TITLE)
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(rush.text)
                        .child(value),
                )
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .tabular_nums()
                        .text_color(rush.text_muted)
                        .child(sub),
                )
        }))
        .into_any_element()
}

fn render_token_breakdown(metrics: &TraceMetrics, rush: &RushTheme) -> AnyElement {
    let rows = vec![
        crate::theme::kv_row("Prompt tokens", compact(metrics.prompt_tokens), rush)
            .into_any_element(),
        crate::theme::kv_row(
            "Completion tokens",
            compact(metrics.completion_tokens),
            rush,
        )
        .into_any_element(),
        crate::theme::kv_row(
            "Cache read tokens",
            compact(metrics.cache_read_tokens),
            rush,
        )
        .into_any_element(),
        crate::theme::kv_row(
            "Cache write tokens",
            compact(metrics.cache_write_tokens),
            rush,
        )
        .into_any_element(),
        crate::theme::kv_row(
            "Tool calls",
            if metrics.tool_errors > 0 {
                format!(
                    "{} ({} errors)",
                    number(Some(metrics.tool_calls as f64)),
                    number(Some(metrics.tool_errors as f64))
                )
            } else {
                number(Some(metrics.tool_calls as f64))
            },
            rush,
        )
        .into_any_element(),
    ];
    settings_group(Some("Overview"), None, None, rows, rush).into_any_element()
}

fn render_by_bot(
    bots: &[BotMetrics],
    agents: &[AgentSummary],
    rush: &RushTheme,
    cx: &App,
) -> AnyElement {
    let mut sorted: Vec<&BotMetrics> = bots.iter().collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.total_tokens()));

    let rows: Vec<AnyElement> = sorted
        .into_iter()
        .map(|bot| {
            let agent = agents.iter().find(|a| a.matches_id(&bot.bot_id));
            let name = agent_display_name(&bot.bot_id, agents).to_owned();
            let avatar = render_bot_avatar(agent, &bot.bot_id, 24.0, cx);
            let mut detail = format!(
                "{} traces, {} LLM calls",
                number(Some(bot.traces as f64)),
                number(Some(bot.llm_calls as f64))
            );
            if let Some(hit) = bot.cache_hit_rate {
                detail.push_str(&format!(", {} cache hit", percent(Some(hit))));
            }
            h_flex()
                .w_full()
                .py_2p5()
                .gap_3()
                .items_center()
                .child(avatar)
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .type_size(TYPE_BODY)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .truncate()
                                .child(name),
                        )
                        .child(
                            div()
                                .type_size(TYPE_MICRO)
                                .tabular_nums()
                                .text_color(rush.text_muted)
                                .child(detail),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(rush.text)
                        .child(format!("{} tok", compact(bot.total_tokens()))),
                )
                .into_any_element()
        })
        .collect();

    settings_group(Some("By Bot"), None, None, rows, rush).into_any_element()
}

fn render_by_model(models: &[ModelMetrics], rush: &RushTheme) -> AnyElement {
    let mut sorted: Vec<&ModelMetrics> = models.iter().collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.total_tokens()));

    let rows: Vec<AnyElement> = sorted
        .into_iter()
        .map(|entry| {
            let title = if entry.provider.is_empty() {
                entry.model.clone()
            } else {
                format!("{} / {}", entry.provider, entry.model)
            };
            let mut detail = format!("{} calls", number(Some(entry.llm_calls as f64)));
            if let Some(hit) = entry.cache_hit_rate {
                detail.push_str(&format!(", {} cache hit", percent(Some(hit))));
            }
            if let Some(ms) = entry.avg_duration_ms {
                detail.push_str(&format!(", avg {}", duration(Some(ms))));
            }
            h_flex()
                .w_full()
                .py_2p5()
                .gap_3()
                .items_center()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .type_size(TYPE_BODY)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .type_size(TYPE_MICRO)
                                .tabular_nums()
                                .text_color(rush.text_muted)
                                .child(detail),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(rush.text)
                        .child(format!("{} tok", compact(entry.total_tokens()))),
                )
                .into_any_element()
        })
        .collect();

    settings_group(Some("By Model"), None, None, rows, rush).into_any_element()
}

fn render_by_kind(kinds: &[KindMetrics], rush: &RushTheme) -> AnyElement {
    let mut sorted: Vec<&KindMetrics> = kinds.iter().collect();
    sorted.sort_by_key(|a| std::cmp::Reverse(a.traces));

    let rows: Vec<AnyElement> = sorted
        .into_iter()
        .map(|entry| {
            let mut detail = format!("{} traces", number(Some(entry.traces as f64)));
            if entry.failed_traces > 0 {
                detail.push_str(&format!(
                    ", {} failed",
                    number(Some(entry.failed_traces as f64))
                ));
            }
            h_flex()
                .w_full()
                .py_2p5()
                .gap_3()
                .items_center()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .type_size(TYPE_BODY)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(label(&entry.kind)),
                        )
                        .child(
                            div()
                                .type_size(TYPE_MICRO)
                                .tabular_nums()
                                .text_color(rush.text_muted)
                                .child(detail),
                        ),
                )
                .when_some(entry.avg_duration_ms, |this, ms| {
                    this.child(
                        div()
                            .flex_shrink_0()
                            .type_size(TYPE_SECONDARY)
                            .tabular_nums()
                            .text_color(rush.text_muted)
                            .child(duration(Some(ms))),
                    )
                })
                .into_any_element()
        })
        .collect();

    settings_group(Some("By Activity"), None, None, rows, rush).into_any_element()
}
