//! The Developer-mode Usage tabs: loading each tab's request when it is shown, and
//! drawing Tools, Cache, Breakdown, Compare and Bottlenecks. Rules live in [`super::tools`]
//! and [`super::analysis`].

use std::future::Future;
use std::sync::Arc;

use gpui::{
    AnyElement, Bounds, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    PathBuilder, SharedString, StatefulInteractiveElement as _, Styled, canvas, div, point,
    prelude::FluentBuilder as _, px, relative, size,
};
use gpui_component::{
    Disableable, IconName, h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    tab::{Tab, TabBar},
    tooltip::Tooltip,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use super::analysis::{
    BREAKDOWN_EMPTY, BREAKDOWN_ZERO, BottlenecksResponse, CACHE_INTRO, CACHE_TRUNCATED,
    COMPARE_NONE, COMPARE_PROMPT, Change, CohortFilter, CompareResponse, Dimension, GroupBy,
    NO_VALUES, NOTHING_RANKED, PROMPT_PARTS, PromptCacheReport, UsageTab, bottlenecks_path,
    breakdown_note, cache_path, catalog_values, compare_path, compare_ready, compare_rows,
    conversation_title, group_label, group_part_tokens, groups_path, has_breakdown, prompt_totals,
    rollup_note,
};
use super::model::{
    LOAD_ERROR_TITLE, Overview, SERVER_NOT_READY, Slot, compact, duration, metrics_path, nice_max,
    number, percent, tz_offset_minutes,
};
use super::tools::{
    ACTIVITY_LOAD_ERROR, ACTIVITY_UNAVAILABLE, BubbleScale, EFFICIENCY_NOTE, MIN_CALLS,
    NO_ACTIVITY, NO_MATCH, NO_TIMING, OPTIMIZATION_UNAVAILABLE, OUTCOME_NAMES, QUALITY_NOTE,
    QUALITY_SERIES, ToolActivity, ToolGroup, activity_kpis, activity_label, activity_subtitle,
    bubble_card, bucket_covered, cell_available, cell_card, error_rate, filter_tools, heatmap_cell,
    heatmap_dates, intensity, no_calls_line, quality, quality_label, rate_tone, tool_options,
};
use super::{UsagePanel, grid, heading, legend, muted, series_color, x_axis};
use crate::client::ApiClient;
use crate::theme::TypeScale as _;
use crate::theme::{
    RADIUS_SM, RushTheme, TYPE_MICRO, action_icon, secondary_button, section_heading, segmented,
};

const BAR_HEIGHT: f32 = 180.0;
const AXIS_W: f32 = 44.0;

/// Recorded values per dimension (model, agent, purpose) for the Compare pickers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Catalog(pub [Vec<String>; 3]);

/// State of the Developer-mode tabs.
#[derive(Default)]
pub struct TabsState {
    pub tab: UsageTab,
    pub tool: String,
    pub tool_activity: Slot<ToolActivity>,
    pub group: ToolGroup,
    pub min_calls: f64,
    pub selected_tool: Option<String>,
    pub quality_hidden: [bool; 3],
    pub cache_conversation: String,
    pub cache: Slot<PromptCacheReport>,
    pub group_by: GroupBy,
    pub breakdown: Slot<CompareResponse>,
    pub catalog: Slot<Catalog>,
    pub a: CohortFilter,
    pub b: CohortFilter,
    pub compare: Slot<CompareResponse>,
    pub bottlenecks: Slot<BottlenecksResponse>,
}

impl TabsState {
    /// Marks every cached tab slot stale while preserving loaded figures until refreshed.
    pub fn mark_stale(&mut self) {
        self.tool_activity.stale = true;
        self.cache.stale = true;
        self.breakdown.stale = true;
        self.catalog.stale = true;
        self.compare.stale = true;
        self.bottlenecks.stale = true;
    }

    /// `capture_ui` fixture keys: `tab`, `tool`, `toolActivity`, `cache`, `breakdown`,
    /// `groupBy`, `catalog` (`[[models],[agents],[purposes]]`), `a`/`b`, `compare`,
    /// `bottlenecks`, and `tabError` for the shown tab.
    #[cfg(feature = "visual-snapshot")]
    pub fn apply_snapshot(&mut self, f: &serde_json::Value) {
        fn put<T: serde::de::DeserializeOwned>(
            f: &serde_json::Value,
            key: &str,
            slot: &mut Slot<T>,
        ) {
            slot.data = f
                .get(key)
                .and_then(|v| serde_json::from_value(v.clone()).ok());
        }
        let text = |k: &str| {
            f.get(k)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned()
        };
        self.tab = UsageTab::ALL
            .into_iter()
            .find(|t| t.label() == text("tab"))
            .unwrap_or_default();
        self.tool = text("tool");
        self.group_by = GroupBy::ALL
            .into_iter()
            .find(|g| g.as_str() == text("groupBy"))
            .unwrap_or_default();
        put(f, "toolActivity", &mut self.tool_activity);
        put(f, "cache", &mut self.cache);
        put(f, "breakdown", &mut self.breakdown);
        put(f, "compare", &mut self.compare);
        put(f, "bottlenecks", &mut self.bottlenecks);
        self.catalog.data = f
            .get("catalog")
            .and_then(|v| serde_json::from_value::<[Vec<String>; 3]>(v.clone()).ok())
            .map(Catalog);
        for (key, side) in [("a", &mut self.a), ("b", &mut self.b)] {
            if let Some(o) = f.get(key) {
                for d in Dimension::ALL {
                    if let Some(v) = o.get(d.as_str()).and_then(|v| v.as_str()) {
                        side.set(d, v.to_owned());
                    }
                }
            }
        }
        if let Some(err) = f.get("tabError").and_then(|v| v.as_str()) {
            let err = Some(err.to_owned());
            match self.tab {
                UsageTab::Tools => self.tool_activity.error = err,
                UsageTab::Cache => self.cache.error = err,
                UsageTab::Breakdown => self.breakdown.error = err,
                UsageTab::Compare => self.compare.error = err,
                UsageTab::Bottlenecks => self.bottlenecks.error = err,
                UsageTab::Overview => {}
            }
        }
    }
}

fn tz() -> i32 {
    tz_offset_minutes(chrono::Local::now().offset().local_minus_utc())
}

impl UsagePanel {
    /// Loads the shown tab's request when it is not loaded for this range yet (or always,
    /// with `force`, after Refresh or a range change).
    pub(super) fn ensure_tab(&mut self, force: bool, cx: &mut Context<Self>) {
        let tab = self.shown_tab(cx);
        let Some(from) = self.load.data.as_ref().map(|d| d.since.clone()) else {
            return;
        };
        let range = self.range;
        match tab {
            UsageTab::Overview => {}
            UsageTab::Tools => {
                if !self.tabs.tool.is_empty() {
                    let path = format!(
                        "{}&toolName={}",
                        metrics_path(range, tz()),
                        ApiClient::path_segment(&self.tabs.tool)
                    );
                    self.fetch(
                        path.clone(),
                        force,
                        |p| &mut p.tabs.tool_activity,
                        cx,
                        move |api| async move {
                            api.get::<Overview>(&path)
                                .await
                                .map(|o| o.tool_activity.unwrap_or_default())
                                .map_err(|e| e.message)
                        },
                    );
                }
            }
            UsageTab::Cache => {
                let path = cache_path(range, tz(), &self.tabs.cache_conversation);
                self.fetch(
                    path.clone(),
                    force,
                    |p| &mut p.tabs.cache,
                    cx,
                    move |api| async move { api.get(&path).await.map_err(|e| e.message) },
                );
            }
            UsageTab::Breakdown => {
                let path = groups_path(&from, self.tabs.group_by.as_str());
                self.fetch(
                    path.clone(),
                    force,
                    |p| &mut p.tabs.breakdown,
                    cx,
                    move |api| async move { api.get(&path).await.map_err(|e| e.message) },
                );
            }
            UsageTab::Compare => {
                let key = format!("catalog:{from}");
                let paths = Dimension::ALL.map(|d| groups_path(&from, d.as_str()));
                self.fetch(
                    key,
                    force,
                    |p| &mut p.tabs.catalog,
                    cx,
                    move |api| async move {
                        let mut out: [Vec<String>; 3] = Default::default();
                        for (slot, path) in out.iter_mut().zip(paths) {
                            let r: CompareResponse = api.get(&path).await.map_err(|e| e.message)?;
                            *slot = catalog_values(&r.groups.unwrap_or_default());
                        }
                        Ok(Catalog(out))
                    },
                );
                if compare_ready(&self.tabs.a, &self.tabs.b) {
                    let path = compare_path(&from, &self.tabs.a, &self.tabs.b);
                    self.fetch(
                        path.clone(),
                        force,
                        |p| &mut p.tabs.compare,
                        cx,
                        move |api| async move { api.get(&path).await.map_err(|e| e.message) },
                    );
                }
            }
            UsageTab::Bottlenecks => {
                let path = bottlenecks_path(&from);
                self.fetch(
                    path.clone(),
                    force,
                    |p| &mut p.tabs.bottlenecks,
                    cx,
                    move |api| async move { api.get(&path).await.map_err(|e| e.message) },
                );
            }
        }
    }

    pub(super) fn fetch<T, F, Fut>(
        &mut self,
        key: String,
        force: bool,
        slot: fn(&mut UsagePanel) -> &mut Slot<T>,
        cx: &mut Context<Self>,
        request: F,
    ) where
        T: Send + 'static,
        F: FnOnce(Arc<ApiClient>) -> Fut,
        Fut: Future<Output = Result<T, String>> + Send + 'static,
    {
        #[cfg(feature = "visual-snapshot")]
        if super::snapshot::current().is_some() {
            return;
        }
        let s = slot(self);
        if !s.needs(&key, force) {
            return;
        }
        let state = self.app_state.read(cx);
        let Some(api) = state.api.clone().filter(|_| state.server_status.is_ready()) else {
            slot(self).error = Some(SERVER_NOT_READY.to_owned());
            cx.notify();
            return;
        };
        let rt = state.runtime().clone();
        let s = slot(self);
        if s.key != key {
            // Another request (filter, range): its old answer must not show under it.
            s.data = None;
            s.error = None;
        }
        s.key = key;
        let sent = s.start();
        let fut = request(api);
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt.spawn(async move {
            let _ = tx.send(fut.await);
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err("The request stopped before it answered.".to_owned()));
            let _ = this.update(cx, |panel, cx| {
                slot(panel).finish(sent, result);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn shown_tab(&self, cx: &gpui::App) -> UsageTab {
        super::analysis::visible_tab(self.tabs.tab, self.app_state.read(cx).developer_mode)
    }

    pub(super) fn set_tab(&mut self, tab: UsageTab, cx: &mut Context<Self>) {
        self.tabs.tab = tab;
        self.ensure_tab(false, cx);
        cx.notify();
    }

    pub(super) fn tab_bar(&self, tab: UsageTab, cx: &mut Context<Self>) -> TabBar {
        let tabs = UsageTab::ALL;
        TabBar::new("metrics-tabs")
            .underline()
            .children(tabs.map(|item| Tab::new().label(item.label())))
            .selected_index(
                tabs.iter()
                    .position(|item| *item == tab)
                    .unwrap_or_default(),
            )
            .on_click(cx.listener(|this, &index, _, cx| this.set_tab(UsageTab::ALL[index], cx)))
    }

    pub(super) fn render_tab(
        &mut self,
        tab: UsageTab,
        data: &Overview,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match tab {
            UsageTab::Overview => div().into_any_element(),
            UsageTab::Tools => self.render_tools(data, rush, cx),
            UsageTab::Cache => self.render_cache(rush, cx),
            UsageTab::Breakdown => self.render_breakdown(rush, cx),
            UsageTab::Compare => self.render_compare(rush, cx),
            UsageTab::Bottlenecks => self.render_bottlenecks(rush, cx),
        }
    }

    /// Loading, or the error with Try again; `None` once there is data to draw.
    fn slot_status<T>(
        &self,
        slot: &Slot<T>,
        id: &'static str,
        loading: &'static str,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if slot.data.is_some() && slot.error.is_none() {
            return None;
        }
        Some(match &slot.error {
            Some(err) => crate::theme::section_error(
                &format!("{LOAD_ERROR_TITLE}. {}", crate::theme::plain_reason(err)),
                crate::theme::retry_button(id)
                    .disabled(slot.loading)
                    .on_click(cx.listener(|this, _, _, cx| this.ensure_tab(true, cx))),
                rush,
            )
            .into_any_element(),
            None => crate::theme::loading_line(loading, rush).into_any_element(),
        })
    }

    // ---------- Tools ----------

    fn render_tools(
        &mut self,
        data: &Overview,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let entity = cx.entity();
        let tool = self.tabs.tool.clone();
        let base = data.tool_activity.clone().unwrap_or_default();
        let options = tool_options(&base.tools, &tool);
        let picker = secondary_button("metrics-tool-picker")
            .label(if tool.is_empty() {
                "All tools".to_owned()
            } else {
                tool.clone()
            })
            .icon(IconName::ChevronDown)
            .dropdown_menu({
                let entity = entity.clone();
                let tool = tool.clone();
                move |menu, _, _| {
                    std::iter::once(String::new()).chain(options.clone()).fold(
                        menu.min_w(px(200.0)).max_h(px(320.0)).scrollable(true),
                        |menu, name| {
                            let entity = entity.clone();
                            let shown = if name.is_empty() {
                                "All tools".to_owned()
                            } else {
                                name.clone()
                            };
                            menu.item(PopupMenuItem::new(shown).checked(name == tool).on_click(
                                move |_, _, cx| {
                                    let name = name.clone();
                                    entity.update(cx, |p, cx| {
                                        p.tabs.tool = name;
                                        p.ensure_tab(false, cx);
                                        cx.notify();
                                    })
                                },
                            ))
                        },
                    )
                }
            });

        let activity: Result<Option<ToolActivity>, AnyElement> = if tool.is_empty() {
            Ok(data.tool_activity.clone())
        } else if let Some(err) = self.tabs.tool_activity.error.clone() {
            Err(crate::theme::section_error(
                &format!("{ACTIVITY_LOAD_ERROR} {}", crate::theme::plain_reason(&err)),
                crate::theme::retry_button("metrics-tool-retry")
                    .on_click(cx.listener(|this, _, _, cx| this.ensure_tab(true, cx))),
                rush,
            )
            .into_any_element())
        } else if self.tabs.tool_activity.data.is_none() {
            Err(crate::theme::loading_line("Loading tool activity…", rush).into_any_element())
        } else {
            Ok(self.tabs.tool_activity.data.clone())
        };

        let section_a = v_flex()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(heading("Tool call activity", rush))
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(muted("Tool", rush))
                            .child(picker),
                    ),
            )
            .child(muted(activity_subtitle(tz()), rush))
            .child(match activity {
                Err(status) => status,
                Ok(None) => muted(ACTIVITY_UNAVAILABLE, rush),
                Ok(Some(a)) => self.activity_body(&a, &tool, rush),
            });

        v_flex()
            .gap_8()
            .child(section_a)
            .child(self.optimization(data, rush, cx))
            .into_any_element()
    }

    fn activity_body(&self, a: &ToolActivity, tool: &str, rush: &RushTheme) -> AnyElement {
        let range = self.range;
        let tz = tz();
        let kpis = activity_kpis(a);
        let calls: f64 = a.timeline.iter().map(|b| b.counts.total()).sum();
        // Succeeded, failed, blocked, running.
        let colors = [
            rush.success,
            rush.danger,
            rush.series.amber,
            rush.series.indigo,
        ];
        let labels: Vec<String> = a
            .timeline
            .iter()
            .map(|b| activity_label(&b.bucket, range))
            .collect();
        let stacks: Vec<Option<Vec<f64>>> = a
            .timeline
            .iter()
            .map(|b| {
                bucket_covered(&b.bucket, range, a.first_recorded_at.as_deref(), tz)
                    .then(|| b.counts.values().to_vec())
            })
            .collect();
        let cards: Vec<String> = a
            .timeline
            .iter()
            .zip(&labels)
            .zip(&stacks)
            .map(|((b, l), s)| {
                let mut lines = vec![l.clone()];
                for (name, v) in OUTCOME_NAMES.iter().zip(b.counts.values()) {
                    lines.push(format!(
                        "{name} {}",
                        if s.is_some() {
                            number(Some(v))
                        } else {
                            "—".to_owned()
                        }
                    ));
                }
                lines.join("\n")
            })
            .collect();
        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .gap_6()
                    .children(kpis.into_iter().map(|(value, name)| {
                        v_flex()
                            .flex_1()
                            .child(div().type_size(px(18.0)).text_color(rush.text).child(value))
                            .child(muted(name, rush))
                    })),
            )
            .when(calls == 0.0, |this| {
                this.child(muted(no_calls_line(tool), rush))
            })
            .child(heading("Calls over time", rush))
            .child(stacked_bars(
                "metrics-tool-calls",
                &labels,
                &stacks,
                &colors,
                &OUTCOME_NAMES,
                &cards,
                rush,
            ))
            .child(heading("Activity by day and hour", rush))
            .child(heatmap(a, tz, rush))
            .into_any_element()
    }

    fn optimization(
        &self,
        data: &Overview,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(opt) = data.tool_optimization.clone() else {
            return muted(OPTIMIZATION_UNAVAILABLE, rush);
        };
        let entity = cx.entity();
        let group = self.tabs.group;
        let min = self.tabs.min_calls.max(1.0);
        let filtered = filter_tools(&opt.tools, group, min);
        let group_menu = secondary_button("metrics-tool-group")
            .label(group.label())
            .icon(IconName::ChevronDown)
            .dropdown_menu({
                let entity = entity.clone();
                move |menu, _, _| {
                    ToolGroup::ALL
                        .iter()
                        .fold(menu.min_w(px(220.0)), |menu, g| {
                            let (entity, g) = (entity.clone(), *g);
                            menu.item(PopupMenuItem::new(g.label()).checked(g == group).on_click(
                                move |_, _, cx| {
                                    entity.update(cx, |p, cx| {
                                        p.tabs.group = g;
                                        p.tabs.selected_tool = None;
                                        cx.notify();
                                    })
                                },
                            ))
                        })
                }
            });
        let min_menu = secondary_button("metrics-tool-min")
            .label(
                MIN_CALLS
                    .iter()
                    .find(|(v, _)| *v == min)
                    .map_or("Min. 1 call", |(_, l)| *l),
            )
            .icon(IconName::ChevronDown)
            .dropdown_menu({
                let entity = entity.clone();
                move |menu, _, _| {
                    MIN_CALLS
                        .iter()
                        .fold(menu.min_w(px(160.0)), |menu, (v, l)| {
                            let (entity, v) = (entity.clone(), *v);
                            menu.item(PopupMenuItem::new(*l).checked(v == min).on_click(
                                move |_, _, cx| {
                                    entity.update(cx, |p, cx| {
                                        p.tabs.min_calls = v;
                                        p.tabs.selected_tool = None;
                                        cx.notify();
                                    })
                                },
                            ))
                        })
                }
            });

        // Quality buckets: the activity timeline's keys, else the overview's.
        let buckets: Vec<String> = data
            .tool_activity
            .as_ref()
            .map(|a| a.timeline.iter().map(|b| b.bucket.clone()).collect())
            .filter(|v: &Vec<String>| !v.is_empty())
            .unwrap_or_else(|| data.timeline.iter().map(|b| b.bucket.clone()).collect());
        let (rates, assessed) = quality(&filtered, &buckets);
        let hidden = self.tabs.quality_hidden;
        let qcolors = [rush.series.indigo, rush.series.green, rush.series.pink];
        let series: Vec<(Vec<Option<f64>>, Hsla)> = (0..3)
            .filter(|i| !hidden[*i])
            .map(|i| (rates.iter().map(|r| r[i]).collect(), qcolors[i]))
            .collect();
        let qlabels: Vec<String> = buckets.iter().map(|b| quality_label(b)).collect();
        let qcards: Vec<String> = rates
            .iter()
            .zip(&qlabels)
            .map(|(r, l)| {
                let mut lines = vec![l.clone()];
                for (i, name) in QUALITY_SERIES.iter().enumerate() {
                    lines.push(format!(
                        "{name} {}",
                        r[i].map_or("—".to_owned(), |v| format!("{}%", number(Some(v))))
                    ));
                }
                lines.join("\n")
            })
            .collect();
        let toggles = h_flex()
            .gap_2()
            .children(QUALITY_SERIES.iter().enumerate().map(|(i, name)| {
                let on = !hidden[i];
                div()
                    .id(SharedString::from(format!("metrics-quality-{i}")))
                    .flex()
                    .gap_1p5()
                    .items_center()
                    .px_2()
                    .py_0p5()
                    .rounded(RADIUS_SM)
                    .bg(rush.item)
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(8.0))
                            .rounded(crate::theme::RADIUS_MARK)
                            .bg(if on { qcolors[i] } else { rush.fill }),
                    )
                    .child(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(if on {
                                rush.text_muted
                            } else {
                                rush.text_subtle
                            })
                            .child(*name),
                    )
                    .on_click(cx.listener(move |p, _, _, cx| {
                        p.tabs.quality_hidden[i] = !p.tabs.quality_hidden[i];
                        cx.notify();
                    }))
            }));
        let quality_chart =
            if series.is_empty() || series.iter().all(|(v, _)| v.iter().all(Option::is_none)) {
                div()
                    .h(px(BAR_HEIGHT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(muted(NO_ACTIVITY, rush))
                    .into_any_element()
            } else {
                lines_chart(
                    "metrics-quality",
                    &qlabels,
                    series,
                    100.0,
                    |v| format!("{}%", compact(v)),
                    &qcards,
                    rush,
                )
            };

        v_flex()
            .gap_4()
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(group_menu)
                    .child(min_menu)
                    .child(muted(
                        format!(
                            "{}/{} tools",
                            number(Some(filtered.len() as f64)),
                            number(Some(opt.tools.len() as f64))
                        ),
                        rush,
                    )),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(heading("Execution efficiency", rush))
                    .child(muted(EFFICIENCY_NOTE, rush))
                    .child(self.bubbles(&opt.tools, &filtered, rush, cx)),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(heading("Quality over time", rush))
                    .child(muted(QUALITY_NOTE, rush))
                    .child(muted(assessed, rush))
                    .child(toggles)
                    .child(quality_chart),
            )
            .into_any_element()
    }

    fn bubbles(
        &self,
        all: &[super::tools::OptimizationTool],
        filtered: &[&super::tools::OptimizationTool],
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if filtered.is_empty() {
            return muted(NO_MATCH, rush);
        }
        let timed: Vec<&&super::tools::OptimizationTool> = filtered
            .iter()
            .filter(|t| t.p95_duration_ms.is_some())
            .collect();
        if timed.is_empty() {
            return muted(NO_TIMING, rush);
        }
        let scale = BubbleScale::new(all);
        let selected = self.tabs.selected_tool.clone();
        let tone = |t: &super::tools::OptimizationTool| match rate_tone(error_rate(t)) {
            0 => rush.text_muted,
            5 => rush.danger,
            3 => rush.series.amber,
            _ => rush.series.mist,
        };
        let dots = timed.iter().enumerate().map(|(i, t)| {
            let r = scale.radius(t.total_duration_ms);
            let name = t.name.clone();
            let card = bubble_card(t);
            let is_selected = selected.as_deref() == Some(t.name.as_str());
            div()
                .id(SharedString::from(format!("metrics-bubble-{i}")))
                .absolute()
                .left(relative(scale.x(t.calls)))
                .top(relative(1.0 - scale.y(t.p95_duration_ms.unwrap_or(0.0))))
                .ml(px(-r))
                .mt(px(-r))
                .size(px(r * 2.0))
                .rounded_full()
                .bg(tone(t).opacity(0.8))
                .when(is_selected, |this| this.border_2().border_color(rush.text))
                .cursor_pointer()
                .tooltip(move |window, cx| Tooltip::new(card.clone()).build(window, cx))
                .on_click(cx.listener(move |p, _, _, cx| {
                    p.tabs.selected_tool = Some(name.clone());
                    cx.notify();
                }))
        });
        let x_ticks = scale.x_ticks();
        let y_max = scale.y_max_s;
        let sel = selected.as_ref().and_then(|s| {
            filtered.iter().find(|t| &t.name == s).map(|t| {
                let metrics = [
                    format!("{} calls", number(Some(t.calls))),
                    format!(
                        "{} failed ({})",
                        number(Some(t.counts.failed)),
                        percent(error_rate(t))
                    ),
                    format!("p95 {}", duration(t.p95_duration_ms)),
                    format!("total {}", duration(t.total_duration_ms)),
                    format!(
                        "{}/{} timed",
                        number(Some(t.timed_calls)),
                        number(Some(t.calls))
                    ),
                ];
                h_flex()
                    .flex_wrap()
                    .items_center()
                    .gap_x_3()
                    .gap_y_1()
                    .child(
                        div()
                            .type_size(crate::theme::TYPE_SECONDARY)
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(t.name.clone()),
                    )
                    .when_some(crate::theme::meta_row(metrics, rush), |el, meta| {
                        el.child(meta)
                    })
                    .into_any_element()
            })
        });
        v_flex()
            .gap_1()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        v_flex()
                            .w(px(AXIS_W))
                            .h(px(BAR_HEIGHT))
                            .justify_between()
                            .items_end()
                            .children(
                                [y_max, y_max / 2.0, 0.0]
                                    .map(|v| muted(format!("{} s", number(Some(v))), rush)),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h(px(BAR_HEIGHT))
                            .child(grid(rush))
                            .children(dots),
                    ),
            )
            .child(div().relative().ml(px(AXIS_W + 8.0)).h(px(16.0)).children(
                x_ticks.into_iter().map(|t| {
                    div()
                        .absolute()
                        .left(relative(scale.x(t)))
                        .whitespace_nowrap()
                        .child(muted(compact(Some(t)), rush))
                }),
            ))
            .when_some(
                crate::theme::meta_row(["Calls (log scale)", "p95 (seconds)"], rush),
                |this, meta| this.child(meta),
            )
            .child(legend(
                &[
                    ("<5% failed", rush.series.mist),
                    ("5–<20%", rush.series.amber),
                    ("≥20%", rush.danger),
                ],
                rush,
            ))
            .when_some(sel, |this, el| this.child(el))
            .into_any_element()
    }

    // ---------- Cache ----------

    fn render_cache(&mut self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let status = self.slot_status(
            &self.tabs.cache,
            "metrics-cache-retry",
            "Loading prompt cache…",
            rush,
            cx,
        );
        let report = self.tabs.cache.data.clone();
        let picker = report
            .as_ref()
            .filter(|r| !r.conversations.is_empty())
            .map(|r| {
                let chosen = r.selected_conversation_id.clone().unwrap_or_default();
                let title = r
                    .conversations
                    .iter()
                    .find(|c| c.id == chosen)
                    .map(conversation_title)
                    .unwrap_or_else(|| "Select conversation".to_owned());
                let list = r.conversations.clone();
                secondary_button("metrics-cache-conversation")
                    .label(title)
                    .icon(IconName::ChevronDown)
                    .dropdown_menu(move |menu, _, _| {
                        list.iter().fold(
                            menu.min_w(px(240.0)).max_h(px(320.0)).scrollable(true),
                            |menu, c| {
                                let (entity, id) = (entity.clone(), c.id.clone());
                                menu.item(
                                    PopupMenuItem::new(conversation_title(c))
                                        .checked(c.id == chosen)
                                        .on_click(move |_, _, cx| {
                                            let id = id.clone();
                                            entity.update(cx, |p, cx| {
                                                p.tabs.cache_conversation = id;
                                                p.ensure_tab(false, cx);
                                            })
                                        }),
                                )
                            },
                        )
                    })
            });
        let body = match (status, report) {
            (Some(s), _) => s,
            (None, Some(r)) => {
                // Call numbers, not quantities: no thousands separator.
                let labels: Vec<String> = r
                    .points
                    .iter()
                    .map(|p| format!("{}", p.call_index as i64))
                    .collect();
                let total: Vec<Option<f64>> = r.points.iter().map(|p| p.prompt_tokens).collect();
                let uncached: Vec<Option<f64>> =
                    r.points.iter().map(|p| p.uncached_tokens).collect();
                let top = nice_max(total.iter().flatten().cloned().fold(0.0, f64::max));
                let cards: Vec<String> = r
                    .points
                    .iter()
                    .map(|p| {
                        format!(
                            "Call {}, {}\nTotal input {}\nInput not read from cache {}",
                            number(Some(p.call_index)),
                            p.model,
                            number(p.prompt_tokens),
                            number(p.uncached_tokens)
                        )
                    })
                    .collect();
                v_flex()
                    .gap_2()
                    .child(legend(
                        &[
                            ("Total input", rush.text_muted),
                            ("Input not read from cache", rush.series.slate),
                        ],
                        rush,
                    ))
                    .child(muted(
                        format!("{} cache hit", percent(r.summary.hit_rate)),
                        rush,
                    ))
                    .child(if r.points.is_empty() {
                        div()
                            .h(px(BAR_HEIGHT))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(muted(NO_ACTIVITY, rush))
                            .into_any_element()
                    } else {
                        lines_chart(
                            "metrics-cache",
                            &labels,
                            vec![(total, rush.text_muted), (uncached, rush.series.slate)],
                            top,
                            compact,
                            &cards,
                            rush,
                        )
                    })
                    .child(muted("Model call in the selected period", rush))
                    .when_some(r.last_call_line(), |this, l| this.child(muted(l, rush)))
                    .child(muted(r.summary_line(), rush))
                    .when(r.truncated, |this| this.child(muted(CACHE_TRUNCATED, rush)))
                    .into_any_element()
            }
            (None, None) => div().into_any_element(),
        };
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(heading("Prompt cache effectiveness", rush))
                    .children(picker),
            )
            .child(muted(CACHE_INTRO, rush))
            .child(body)
            .into_any_element()
    }

    // ---------- Breakdown ----------

    fn render_breakdown(&mut self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity();
        let by = self.tabs.group_by;
        let control = segmented(
            "metrics-group-by",
            &GroupBy::ALL.map(|g| (g, g.title())),
            by,
            rush,
            move |next, _, cx| {
                entity.update(cx, |p, cx| {
                    p.tabs.group_by = next;
                    p.ensure_tab(false, cx);
                })
            },
        );
        let status = self.slot_status(
            &self.tabs.breakdown,
            "metrics-breakdown-retry",
            "Loading breakdown…",
            rush,
            cx,
        );
        let groups = self
            .tabs
            .breakdown
            .data
            .as_ref()
            .and_then(|r| r.groups.clone())
            .unwrap_or_default();
        let body =
            if let Some(s) = status {
                s
            } else if !has_breakdown(&groups) {
                muted(BREAKDOWN_EMPTY, rush)
            } else {
                let totals = prompt_totals(&groups);
                let all: f64 = totals.iter().sum();
                // Use one order for the legend, segments, tooltip and totals.
                let mut ranked: Vec<_> = PROMPT_PARTS.iter().copied().zip(totals).collect();
                ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
                let colors: Vec<Hsla> = ranked
                    .iter()
                    .map(|((_, _, c), _)| series_color(rush, *c))
                    .collect();
                let names: Vec<&str> = ranked.iter().map(|((_, l, _), _)| *l).collect();
                let labels: Vec<String> = groups
                    .iter()
                    .map(|g| group_label(g.key.as_deref(), by))
                    .collect();
                let stacks: Vec<Option<Vec<f64>>> = groups
                    .iter()
                    .map(|g| {
                        Some(
                            ranked
                                .iter()
                                .map(|((k, _, _), _)| group_part_tokens(g, k))
                                .collect(),
                        )
                    })
                    .collect();
                let cards: Vec<String> = groups
                    .iter()
                    .zip(&labels)
                    .map(|(g, l)| {
                        let mut lines = vec![l.clone()];
                        for &((k, name, _), _) in &ranked {
                            lines
                                .push(format!("{name} {}", compact(Some(group_part_tokens(g, k)))));
                        }
                        lines.join("\n")
                    })
                    .collect();
                let chart = if all > 0.0 {
                    stacked_bars(
                        "metrics-breakdown",
                        &labels,
                        &stacks,
                        &colors,
                        &names,
                        &cards,
                        rush,
                    )
                } else {
                    muted(BREAKDOWN_ZERO, rush)
                };
                v_flex()
                    .gap_4()
                    .when(all > 0.0, |el| {
                        let ((_, name, _), top) = ranked[0];
                        el.child(crate::theme::section_heading(div()).child(format!(
                            "{name}, {} of prompt tokens",
                            percent(Some(top / all))
                        )))
                    })
                    .child(chart)
                    .child(v_flex().gap_1().child(heading("Totals", rush)).children(
                        ranked.iter().map(|((_, name, c), t)| {
                            h_flex()
                                .pt_1()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .size(px(8.0))
                                        .rounded(crate::theme::RADIUS_MARK)
                                        .bg(series_color(rush, *c)),
                                )
                                .child(div().flex_1().child(muted(*name, rush)))
                                .child(
                                    div()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text)
                                        .child(compact(Some(*t))),
                                )
                                .child(
                                    div()
                                        .w(px(48.0))
                                        .text_right()
                                        .child(muted(percent((all > 0.0).then(|| t / all)), rush)),
                                )
                        }),
                    ))
                    .child(muted(breakdown_note(by), rush))
                    .into_any_element()
            };
        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(heading("Prompt breakdown", rush))
                    .child(control),
            )
            .child(body)
            .into_any_element()
    }

    // ---------- Compare ----------

    fn cohort_picker(&self, side: usize, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let filter = if side == 0 {
            self.tabs.a.clone()
        } else {
            self.tabs.b.clone()
        };
        let catalog = self.tabs.catalog.data.clone();
        let loaded = catalog.is_some();
        let failed = self.tabs.catalog.error.is_some();
        let entity = cx.entity();
        v_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .child(heading(
                if side == 0 { "Cohort A" } else { "Cohort B" },
                rush,
            ))
            .children(Dimension::ALL.iter().enumerate().map(|(di, d)| {
                let d = *d;
                let value = filter.get(d).to_owned();
                let mut choices = catalog
                    .as_ref()
                    .map(|c| c.0[di].clone())
                    .unwrap_or_default();
                if !value.is_empty() && !choices.contains(&value) {
                    choices.push(value.clone());
                }
                let empty = choices.is_empty();
                let shown = match (value.is_empty(), empty) {
                    (false, _) => d.value_label(&value),
                    (true, false) => "Any".to_owned(),
                    (true, true) if loaded => "None".to_owned(),
                    (true, true) if failed => "Unavailable".to_owned(),
                    (true, true) => "Loading…".to_owned(),
                };
                let entity = entity.clone();
                let menu = secondary_button(SharedString::from(format!(
                    "metrics-cohort-{side}-{}",
                    d.as_str()
                )))
                .label(shown)
                .icon(IconName::ChevronDown)
                .disabled(empty)
                .dropdown_menu(move |menu, _, _| {
                    std::iter::once(String::new()).chain(choices.clone()).fold(
                        menu.min_w(px(200.0)).max_h(px(320.0)).scrollable(true),
                        |menu, choice| {
                            let entity = entity.clone();
                            let text = if choice.is_empty() {
                                "Any".to_owned()
                            } else {
                                d.value_label(&choice)
                            };
                            menu.item(PopupMenuItem::new(text).checked(choice == value).on_click(
                                move |_, _, cx| {
                                    let choice = choice.clone();
                                    entity.update(cx, |p, cx| {
                                        let f = if side == 0 {
                                            &mut p.tabs.a
                                        } else {
                                            &mut p.tabs.b
                                        };
                                        f.set(d, choice);
                                        p.ensure_tab(false, cx);
                                        cx.notify();
                                    })
                                },
                            ))
                        },
                    )
                });
                // One line per dimension in both cohorts, so rows stay aligned; why a picker is
                // empty is said once under both cohorts.
                h_flex()
                    .justify_between()
                    .items_center()
                    .child(muted(d.title(), rush))
                    .child(menu)
            }))
            .into_any_element()
    }

    fn render_compare(&mut self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let catalog_error = self.tabs.catalog.error.is_some().then(|| {
            h_flex()
                .justify_between()
                .items_center()
                .child(muted(
                    "Recorded filter values could not be loaded. Retry to choose values.",
                    rush,
                ))
                .child(
                    secondary_button("metrics-catalog-retry")
                        .label("Retry options")
                        .on_click(cx.listener(|this, _, _, cx| this.ensure_tab(true, cx))),
                )
                .into_any_element()
        });
        let pickers = h_flex()
            .gap_8()
            .items_start()
            .child(self.cohort_picker(0, rush, cx))
            .child(self.cohort_picker(1, rush, cx));
        let missing: Vec<&str> = match &self.tabs.catalog.data {
            Some(c) => Dimension::ALL
                .iter()
                .zip(&c.0)
                .filter(|(_, v)| v.is_empty())
                .map(|(d, _)| d.title())
                .collect(),
            None => Vec::new(),
        };
        let missing_note = (!missing.is_empty())
            .then(|| muted(format!("{}: {NO_VALUES}", missing.join(", ")), rush));
        let body = if !compare_ready(&self.tabs.a, &self.tabs.b) {
            muted(COMPARE_PROMPT, rush)
        } else if let Some(s) = self.slot_status(
            &self.tabs.compare,
            "metrics-compare-retry",
            "Loading comparison…",
            rush,
            cx,
        ) {
            s
        } else {
            let r = self.tabs.compare.data.clone().unwrap_or_default();
            match (&r.a, &r.b, &r.delta) {
                (Some(a), Some(b), Some(d)) => {
                    let rows = compare_rows(&a.figures, &b.figures, d);
                    let cell = |text: String, color: Hsla| {
                        div()
                            .w(relative(0.2))
                            .text_right()
                            .type_size(TYPE_MICRO)
                            .text_color(color)
                            .child(text)
                    };
                    v_flex()
                        .gap_0p5()
                        .child(
                            h_flex()
                                .pb_1()
                                .border_b_1()
                                .border_color(rush.hair)
                                .child(div().w(relative(0.4)).child(muted("Figure", rush)))
                                .child(cell("A".into(), rush.text_muted))
                                .child(cell("B".into(), rush.text_muted))
                                .child(cell("B − A".into(), rush.text_muted)),
                        )
                        .children(rows.into_iter().map(|row| {
                            let tone = match row.change {
                                Change::Better => rush.success,
                                Change::Worse => rush.danger,
                                Change::Neutral => rush.text,
                            };
                            h_flex()
                                .py_1()
                                .child(
                                    div()
                                        .w(relative(0.4))
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text)
                                        .child(row.label),
                                )
                                .child(cell(row.a, rush.text))
                                .child(cell(row.b, rush.text))
                                .child(cell(row.delta, tone))
                        }))
                        .when_some(rollup_note(r.rolled_up_through.as_deref()), |this, n| {
                            this.child(muted(n, rush))
                        })
                        .into_any_element()
                }
                _ => muted(COMPARE_NONE, rush),
            }
        };
        v_flex()
            .gap_4()
            .children(catalog_error)
            .child(v_flex().gap_2().child(pickers).children(missing_note))
            .child(body)
            .into_any_element()
    }

    // ---------- Bottlenecks ----------

    fn render_bottlenecks(&mut self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        if let Some(s) = self.slot_status(
            &self.tabs.bottlenecks,
            "metrics-bottlenecks-retry",
            "Loading bottlenecks…",
            rush,
            cx,
        ) {
            return s;
        }
        let data = self.tabs.bottlenecks.data.clone().unwrap_or_default();
        let sections = data.sections();
        let empty = sections.iter().all(|section| section.rows.is_empty());
        v_flex()
            .gap_6()
            .when(empty, |this| this.child(muted(NOTHING_RANKED, rush)))
            .children(
                sections
                    .into_iter()
                    .filter(|s| !s.rows.is_empty() || s.note.is_some())
                    .map(|s| {
                        v_flex()
                            .gap_1()
                            .child(heading(s.title, rush))
                            .when_some(s.note, |this, n| this.child(muted(n, rush)))
                            .when(!empty && s.rows.is_empty(), |this| {
                                this.child(muted(NOTHING_RANKED, rush))
                            })
                            .children(s.rows.into_iter().enumerate().map(|(i, (title, detail))| {
                                let trace = s.traces.get(i).cloned().flatten();
                                h_flex()
                                    .py_2()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                section_heading(div())
                                                    .text_color(rush.text)
                                                    .child(title),
                                            )
                                            .child(muted(detail, rush)),
                                    )
                                    .when_some(trace, |this, id| {
                                        let app_state = self.app_state.clone();
                                        this.child(
                                            action_icon(
                                                SharedString::from(format!(
                                                    "metrics-trace-{}-{i}",
                                                    s.title
                                                )),
                                                KitIcon::Search,
                                                "Open trace",
                                            )
                                            .on_click(
                                                move |_, window, cx| {
                                                    crate::views::chat::dev::open_trace(
                                                        app_state.clone(),
                                                        id.clone(),
                                                        window,
                                                        cx,
                                                    )
                                                },
                                            ),
                                        )
                                    })
                            }))
                    }),
            )
            .into_any_element()
    }
}

// ---------- Shared charts ----------

fn y_axis_labels(top: f64, format: impl Fn(Option<f64>) -> String, rush: &RushTheme) -> AnyElement {
    v_flex()
        .w(px(AXIS_W))
        .h(px(BAR_HEIGHT))
        .flex_shrink_0()
        .justify_between()
        .items_end()
        .children([top, top / 2.0, 0.0].map(|v| muted(format(Some(v)), rush)))
        .into_any_element()
}

fn frame(
    axis: AnyElement,
    body: impl IntoElement,
    labels: &[String],
    rush: &RushTheme,
) -> AnyElement {
    v_flex()
        .gap_1()
        .child(
            h_flex().gap_2().items_start().child(axis).child(
                div()
                    .relative()
                    .flex_1()
                    .h(px(BAR_HEIGHT))
                    .child(grid(rush))
                    .child(body),
            ),
        )
        .child(div().pl(px(AXIS_W + 8.0)).child(x_axis(labels, rush)))
        .into_any_element()
}

/// Stacked bars with a value axis and a hover card per column; `None` leaves a gap.
fn stacked_bars(
    id: &str,
    labels: &[String],
    stacks: &[Option<Vec<f64>>],
    colors: &[Hsla],
    names: &[&str],
    cards: &[String],
    rush: &RushTheme,
) -> AnyElement {
    let top = nice_max(
        stacks
            .iter()
            .flatten()
            .map(|s| s.iter().sum::<f64>())
            .fold(0.0, f64::max),
    );
    let items: Vec<(&str, Hsla)> = names.iter().copied().zip(colors.iter().copied()).collect();
    let columns = h_flex()
        .absolute()
        .size_full()
        .items_end()
        .gap(px(2.0))
        .children(stacks.iter().enumerate().map(|(i, stack)| {
            let card = cards.get(i).cloned().unwrap_or_default();
            let total: f64 = stack.as_ref().map_or(0.0, |s| s.iter().sum());
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .flex_1()
                .h_full()
                .flex()
                .flex_col()
                .justify_end()
                .tooltip(move |window, cx| Tooltip::new(card.clone()).build(window, cx))
                .when(total > 0.0, |this| {
                    let stack = stack.clone().unwrap_or_default();
                    this.child(
                        v_flex()
                            .w_full()
                            .h(relative((total / top) as f32))
                            .children(
                                stack
                                    .into_iter()
                                    .enumerate()
                                    .rev()
                                    .filter(|(_, v)| *v > 0.0)
                                    .map(|(k, v)| {
                                        div()
                                            .w_full()
                                            .h(relative((v / total) as f32))
                                            .bg(colors[k % colors.len()])
                                    }),
                            ),
                    )
                })
        }));
    v_flex()
        .gap_1p5()
        .child(legend(&items, rush))
        .child(frame(
            y_axis_labels(top, compact, rush),
            columns,
            labels,
            rush,
        ))
        .into_any_element()
}

/// Lines (broken where a value is missing) over a fixed top, with hover cards per point.
fn lines_chart(
    id: &str,
    labels: &[String],
    series: Vec<(Vec<Option<f64>>, Hsla)>,
    top: f64,
    format: impl Fn(Option<f64>) -> String,
    cards: &[String],
    rush: &RushTheme,
) -> AnyElement {
    let count = labels.len().max(1);
    let top = top.max(f64::MIN_POSITIVE);
    let lines = canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            let at = |i: usize, v: f64| {
                point(
                    bounds.origin.x + px((i as f32 + 0.5) / count as f32 * w),
                    bounds.origin.y + px(h - (v / top).clamp(0.0, 1.0) as f32 * h),
                )
            };
            for (values, color) in &series {
                let mut path: Option<PathBuilder> = None;
                let mut flush = |path: &mut Option<PathBuilder>| {
                    if let Some(b) = path.take()
                        && let Ok(built) = b.build()
                    {
                        window.paint_path(built, *color);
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
                for (i, v) in values.iter().enumerate() {
                    if let Some(v) = v {
                        let c = at(i, *v);
                        window.paint_quad(
                            gpui::fill(
                                Bounds::new(
                                    point(c.x - px(2.0), c.y - px(2.0)),
                                    size(px(4.0), px(4.0)),
                                ),
                                *color,
                            )
                            .corner_radii(px(2.0)),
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
        .children((0..count).map(|i| {
            let card = cards.get(i).cloned().unwrap_or_default();
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .flex_1()
                .h_full()
                .tooltip(move |window, cx| Tooltip::new(card.clone()).build(window, cx))
        }));
    frame(
        y_axis_labels(top, format, rush),
        div().absolute().size_full().child(lines).child(hovers),
        labels,
        rush,
    )
}

/// Days × 24 hours; cells outside recording read "No coverage", empty cells stay blank.
fn heatmap(a: &ToolActivity, tz: i32, rush: &RushTheme) -> AnyElement {
    let dates = heatmap_dates(a);
    let max = dates
        .iter()
        .flat_map(|d| (0..24).map(move |h| (d.clone(), h)))
        .map(|(d, h)| heatmap_cell(a, &d, h).total())
        .fold(1.0, f64::max);
    let cell_w = px(16.0);
    let header = h_flex()
        .gap(px(2.0))
        .child(div().w(px(48.0)).child(muted("Date", rush)))
        .children((0..24u32).map(|h| {
            div()
                .w(cell_w)
                .whitespace_nowrap()
                .when([0, 6, 12, 18, 23].contains(&h), |this| {
                    this.child(muted(format!("{h:02}"), rush))
                })
        }));
    let rows = dates.iter().map(|date| {
        h_flex()
            .gap(px(2.0))
            .child(
                div()
                    .w(px(48.0))
                    .child(muted(date.get(5..).unwrap_or(date).to_owned(), rush)),
            )
            .children((0..24u32).map(|h| {
                let counts = heatmap_cell(a, date, h);
                let available = cell_available(a, date, h, tz);
                let total = counts.total();
                let card = cell_card(date, h, &counts, available);
                div()
                    .id(SharedString::from(format!("metrics-heat-{date}-{h}")))
                    .w(cell_w)
                    .h(px(14.0))
                    .rounded(crate::theme::RADIUS_MARK)
                    .map(|this| {
                        if !available {
                            this.bg(rush.fill).opacity(0.5)
                        } else if total == 0.0 {
                            this.border_1().border_color(rush.hair)
                        } else {
                            this.bg(rush.series.mist.opacity(intensity(total, max)))
                        }
                    })
                    .tooltip(move |window, cx| Tooltip::new(card.clone()).build(window, cx))
            }))
    });
    let swatch = |bg: Option<Hsla>, border: bool| {
        div()
            .size(px(10.0))
            .rounded(crate::theme::RADIUS_MARK)
            .when_some(bg, |this, c| this.bg(c))
            .when(border, |this| this.border_1().border_color(rush.hair))
    };
    v_flex()
        .gap(px(2.0))
        .child(header)
        .children(rows)
        .child(
            h_flex()
                .pt_2()
                .gap_1p5()
                .items_center()
                .child(swatch(Some(rush.fill.opacity(0.5)), false))
                .child(muted("No coverage", rush))
                .child(swatch(None, true))
                .child(muted("0 calls", rush))
                .child(muted("Less", rush))
                .children(
                    [0.25_f32, 0.5, 0.75, 1.0]
                        .map(|o| swatch(Some(rush.series.mist.opacity(o)), false)),
                )
                .child(muted("More", rush)),
        )
        .into_any_element()
}
