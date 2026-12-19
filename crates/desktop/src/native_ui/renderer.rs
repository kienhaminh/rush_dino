use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_component::{
    Icon, h_flex,
    input::{Input, InputEvent, InputState},
    slider::{Slider, SliderEvent, SliderState, SliderValue},
    switch::Switch,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use serde_json::Value;

use super::charts::NativeChart;
use super::diagram::{DiagramInput, NativeDiagram};
use super::expr::{UNREADABLE, eval_number, eval_template, format_value};
use super::spec::{
    ButtonStyle, DeltaTone, StateVal, TextStyle, UiNode, UiSpec, UiTone, tone_palette,
};
use crate::theme::TypeScale as _;
use crate::theme::{
    ICON_SM, RADIUS_LG, RADIUS_MARK, RADIUS_MD, RADIUS_PILL, RADIUS_SM, RushTheme,
    SmoothHoverExt as _, TYPE_BODY, TYPE_EYEBROW, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE,
    ghost_button, primary_button, secondary_button,
};

pub type ActionHandler = Rc<dyn Fn(String, &mut Window, &mut App)>;

struct WidgetRuntimeState {
    values: BTreeMap<String, StateVal>,
    active_tabs: HashMap<String, usize>,
    open_accordions: HashMap<String, bool>,
    table_sorts: HashMap<String, (usize, bool)>,
    table_queries: HashMap<String, String>,
    table_inputs: HashMap<String, Entity<InputState>>,
    sliders: HashMap<String, Entity<SliderState>>,
    _subs: Vec<Subscription>,
}

impl WidgetRuntimeState {
    fn from_spec(spec: &UiSpec, window: &mut Window, cx: &mut gpui::Context<Self>) -> Self {
        let mut this = Self {
            values: spec.state.clone(),
            active_tabs: HashMap::new(),
            open_accordions: HashMap::new(),
            table_sorts: HashMap::new(),
            table_queries: HashMap::new(),
            table_inputs: HashMap::new(),
            sliders: HashMap::new(),
            _subs: Vec::new(),
        };
        let root = spec.root_nodes();
        this.seed_controls(&root, "r", window, cx);
        this
    }

    fn seed_controls(
        &mut self,
        nodes: &[UiNode],
        prefix: &str,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        for (idx, node) in nodes.iter().enumerate() {
            let path = format!("{prefix}-{idx}");
            match node {
                UiNode::Stack { children, .. }
                | UiNode::Row { children, .. }
                | UiNode::Grid { children, .. }
                | UiNode::Card { children, .. } => {
                    self.seed_controls(children, &path, window, cx);
                }
                UiNode::Tabs { active, tabs } => {
                    let max_idx = tabs.len().saturating_sub(1);
                    self.active_tabs
                        .insert(path.clone(), active.unwrap_or(0).min(max_idx));
                    for (t_idx, tab) in tabs.iter().enumerate() {
                        self.seed_controls(&tab.children, &format!("{path}-t{t_idx}"), window, cx);
                    }
                }
                UiNode::Accordion { items } => {
                    for (a_idx, item) in items.iter().enumerate() {
                        self.open_accordions
                            .insert(format!("{path}-a{a_idx}"), item.open);
                        self.seed_controls(&item.children, &format!("{path}-a{a_idx}"), window, cx);
                    }
                }
                UiNode::Segmented {
                    state_key, options, ..
                } => {
                    if !self.values.contains_key(state_key)
                        && let Some(first) = options.first()
                    {
                        self.values
                            .insert(state_key.clone(), StateVal::String(first.clone()));
                    }
                }
                UiNode::Toggle { state_key, .. } => {
                    self.values
                        .entry(state_key.clone())
                        .or_insert(StateVal::Bool(false));
                }
                UiNode::Slider {
                    state_key,
                    min,
                    max,
                    step,
                    ..
                } => {
                    let initial = self
                        .values
                        .entry(state_key.clone())
                        .or_insert_with(|| StateVal::Number(*min))
                        .as_f64()
                        .clamp(*min, *max);
                    if !self.sliders.contains_key(state_key) {
                        let s_min = *min as f32;
                        let s_max = *max as f32;
                        let s_step = step.unwrap_or(1.0).max(0.001) as f32;
                        let slider_entity = cx.new(|_| {
                            SliderState::new()
                                .min(s_min)
                                .max(s_max)
                                .step(s_step)
                                .default_value(initial as f32)
                        });
                        let key = state_key.clone();
                        let sub = cx.subscribe(&slider_entity, move |this, _, event, cx| {
                            if let SliderEvent::Change(val) = event {
                                let num = match val {
                                    SliderValue::Single(v) => f64::from(*v),
                                    SliderValue::Range(_, end) => f64::from(*end),
                                };
                                this.values.insert(key.clone(), StateVal::Number(num));
                                cx.notify();
                            }
                        });
                        self._subs.push(sub);
                        self.sliders.insert(state_key.clone(), slider_entity);
                    }
                }
                UiNode::Table { searchable, .. }
                    if *searchable && !self.table_inputs.contains_key(&path) =>
                {
                    let input =
                        cx.new(|cx| InputState::new(window, cx).placeholder("Filter rows..."));
                    let key = path.clone();
                    let sub = cx.subscribe(&input, move |this, entity, event, cx| {
                        if matches!(event, InputEvent::Change) {
                            let q = entity.read(cx).value().to_string();
                            this.table_queries.insert(key.clone(), q);
                            cx.notify();
                        }
                    });
                    self._subs.push(sub);
                    self.table_inputs.insert(path, input);
                }
                _ => {}
            }
        }
    }
}

#[derive(IntoElement)]
pub struct NativeUiWidget {
    id: SharedString,
    spec: UiSpec,
    rush: RushTheme,
    reset_nonce: u64,
    on_action: ActionHandler,
}

impl NativeUiWidget {
    pub fn new(
        id: SharedString,
        spec: UiSpec,
        rush: RushTheme,
        reset_nonce: u64,
        on_action: ActionHandler,
    ) -> Self {
        Self {
            id,
            spec,
            rush,
            reset_nonce,
            on_action,
        }
    }
}

impl RenderOnce for NativeUiWidget {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state_entity = window.use_keyed_state(
            (
                ElementId::from(SharedString::from(format!(
                    "{}-r{}",
                    self.id, self.reset_nonce
                ))),
                "native-widget-state",
            ),
            cx,
            |window, cx| WidgetRuntimeState::from_spec(&self.spec, window, cx),
        );

        let snapshot = state_entity.read(cx);
        let ctx = RenderCtx {
            root_id: &self.id,
            rush: self.rush,
            state_entity: &state_entity,
            values: &snapshot.values,
            active_tabs: &snapshot.active_tabs,
            open_accordions: &snapshot.open_accordions,
            table_sorts: &snapshot.table_sorts,
            table_queries: &snapshot.table_queries,
            table_inputs: &snapshot.table_inputs,
            sliders: &snapshot.sliders,
            on_action: &self.on_action,
        };

        let root_nodes = self.spec.root_nodes();
        v_flex().w_full().gap_3().children(
            root_nodes
                .iter()
                .enumerate()
                .map(|(idx, node)| render_node(node, &format!("r-{idx}"), &ctx)),
        )
    }
}

struct RenderCtx<'a> {
    root_id: &'a SharedString,
    rush: RushTheme,
    state_entity: &'a Entity<WidgetRuntimeState>,
    values: &'a BTreeMap<String, StateVal>,
    active_tabs: &'a HashMap<String, usize>,
    open_accordions: &'a HashMap<String, bool>,
    table_sorts: &'a HashMap<String, (usize, bool)>,
    table_queries: &'a HashMap<String, String>,
    table_inputs: &'a HashMap<String, Entity<InputState>>,
    sliders: &'a HashMap<String, Entity<SliderState>>,
    on_action: &'a ActionHandler,
}

fn render_node(node: &UiNode, path: &str, ctx: &RenderCtx<'_>) -> AnyElement {
    let rush = ctx.rush;
    match node {
        UiNode::Stack { gap, children } => {
            let mut col = v_flex().w_full();
            col = col.gap(px(gap.unwrap_or(10.0).clamp(2.0, 28.0)));
            col.children(
                children
                    .iter()
                    .enumerate()
                    .map(|(i, c)| render_node(c, &format!("{path}-{i}"), ctx)),
            )
            .into_any_element()
        }
        UiNode::Row { gap, children } => {
            let mut row = h_flex().w_full().flex_wrap().items_center();
            row = row.gap(px(gap.unwrap_or(8.0).clamp(2.0, 24.0)));
            row.children(
                children
                    .iter()
                    .enumerate()
                    .map(|(i, c)| render_node(c, &format!("{path}-{i}"), ctx)),
            )
            .into_any_element()
        }
        UiNode::Grid {
            columns,
            gap,
            children,
        } => {
            let cols = columns.unwrap_or(2).clamp(1, 4);
            let gap_px = px(gap.unwrap_or(10.0).clamp(4.0, 24.0));
            let mut rows = Vec::new();
            for (r_idx, chunk) in children.chunks(cols).enumerate() {
                let mut row = h_flex().w_full().items_stretch().gap(gap_px);
                for (c_idx, child) in chunk.iter().enumerate() {
                    let flat_idx = r_idx * cols + c_idx;
                    row = row.child(div().flex_1().min_w_0().child(render_node(
                        child,
                        &format!("{path}-{flat_idx}"),
                        ctx,
                    )));
                }
                for _ in chunk.len()..cols {
                    row = row.child(div().flex_1().min_w_0());
                }
                rows.push(row);
            }
            v_flex()
                .w_full()
                .gap(gap_px)
                .children(rows)
                .into_any_element()
        }
        UiNode::Card {
            title,
            subtitle,
            tone,
            children,
        } => {
            let pal = tone_palette(*tone, rush);
            v_flex()
                .w_full()
                .p_3()
                .gap_2()
                .rounded(RADIUS_LG)
                .bg(pal.fill)
                .border_1()
                .border_color(pal.border)
                .when(title.is_some() || subtitle.is_some(), |card| {
                    card.child(
                        v_flex()
                            .gap_0p5()
                            .when_some(title.as_ref(), |col, t| {
                                col.child(
                                    div()
                                        .type_size(TYPE_SECONDARY)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rush.text)
                                        .child(eval_template(t, ctx.values)),
                                )
                            })
                            .when_some(subtitle.as_ref(), |col, sub| {
                                col.child(
                                    div()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_muted)
                                        .child(eval_template(sub, ctx.values)),
                                )
                            }),
                    )
                })
                .children(
                    children
                        .iter()
                        .enumerate()
                        .map(|(i, c)| render_node(c, &format!("{path}-{i}"), ctx)),
                )
                .into_any_element()
        }
        UiNode::Callout { title, text, tone } => {
            let eff_tone = if *tone == UiTone::Neutral {
                UiTone::Accent
            } else {
                *tone
            };
            let pal = tone_palette(eff_tone, rush);
            v_flex()
                .w_full()
                .px_3()
                .py_2p5()
                .gap_1()
                .rounded(RADIUS_MD)
                .bg(pal.fill)
                .border_1()
                .border_color(pal.border)
                .border_l_2()
                .when_some(title.as_ref(), |col, t| {
                    col.child(
                        div()
                            .type_size(TYPE_SECONDARY)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.fg)
                            .child(eval_template(t, ctx.values)),
                    )
                })
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child(eval_template(text, ctx.values)),
                )
                .into_any_element()
        }
        UiNode::Divider => div().w_full().h(px(1.0)).bg(rush.hair).into_any_element(),
        // A part the spec got wrong: the rest of the widget still draws.
        UiNode::Unavailable => div()
            .w_full()
            .type_size(TYPE_MICRO)
            .text_color(rush.text_muted)
            .child("Part of this view couldn't be shown.")
            .into_any_element(),
        UiNode::Text { text, style } => {
            let rendered = eval_template(text, ctx.values);
            let mut d = div().child(rendered);
            d = match style {
                TextStyle::Kicker => d
                    .type_size(TYPE_EYEBROW)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text_muted),
                TextStyle::Title => d
                    .type_size(TYPE_SECONDARY)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rush.text),
                TextStyle::Body => d.type_size(TYPE_BODY).text_color(rush.text),
                TextStyle::Muted => d.type_size(TYPE_MICRO).text_color(rush.text_muted),
                TextStyle::Mono => d
                    .font(crate::fonts::mono_font(FontWeight::NORMAL))
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text),
            };
            d.into_any_element()
        }
        UiNode::Kpi {
            label,
            value,
            expr,
            format,
            prefix,
            unit,
            delta,
            delta_tone,
        } => {
            // A value the expression cannot give shows as a dash, never as a made-up 0.
            let formatted = expr
                .as_deref()
                .and_then(|e| eval_number(e, ctx.values))
                .or(*value)
                .map_or_else(
                    || UNREADABLE.to_owned(),
                    |num| format_value(num, format.as_deref(), prefix.as_deref(), unit.as_deref()),
                );
            let delta_color = match delta_tone {
                DeltaTone::Up => rush.success_fill,
                DeltaTone::Down => rush.danger,
                DeltaTone::Flat => rush.text_muted,
            };
            v_flex()
                .w_full()
                .p_3()
                .gap_1()
                .rounded(RADIUS_MD)
                .bg(rush.canvas)
                .border_1()
                .border_color(rush.border)
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rush.text_muted)
                        .child(eval_template(label, ctx.values)),
                )
                .child(
                    div()
                        .type_size(TYPE_TITLE)
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(rush.text)
                        .child(formatted),
                )
                .when_some(delta.as_ref(), |col, d| {
                    col.child(
                        div()
                            .type_size(TYPE_MICRO)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(delta_color)
                            .child(eval_template(d, ctx.values)),
                    )
                })
                .into_any_element()
        }
        UiNode::Badge { label, tone } => {
            let pal = tone_palette(*tone, rush);
            div()
                .px_2p5()
                .py_0p5()
                .rounded(RADIUS_PILL)
                .bg(pal.fill)
                .border_1()
                .border_color(pal.border)
                .type_size(TYPE_MICRO)
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.fg)
                .child(eval_template(label, ctx.values))
                .into_any_element()
        }
        UiNode::Progress {
            label,
            value,
            expr,
            max,
            tone,
        } => {
            let val = expr
                .as_deref()
                .and_then(|e| eval_number(e, ctx.values))
                .or(*value)
                .unwrap_or(0.0);
            let max_v = max.unwrap_or(100.0).max(1e-6);
            let pct = (val / max_v).clamp(0.0, 1.0) as f32;
            let bar_color = match tone {
                UiTone::Success => rush.success_fill,
                UiTone::Attention => rush.attention_fill,
                UiTone::Danger => rush.danger,
                UiTone::Muted => rush.text_muted,
                UiTone::Neutral | UiTone::Accent => rush.accent,
            };
            v_flex()
                .w_full()
                .gap_1()
                .when_some(label.as_ref(), |col, lbl| {
                    col.child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child(eval_template(lbl, ctx.values)),
                            )
                            .child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(format!("{:.0}%", pct * 100.0)),
                            ),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .h(px(7.0))
                        .rounded(RADIUS_PILL)
                        .bg(rush.sunken)
                        .border_1()
                        .border_color(rush.border)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(relative(pct.max(0.01)))
                                .rounded(RADIUS_MARK)
                                .bg(bar_color),
                        ),
                )
                .into_any_element()
        }
        UiNode::Tabs { tabs, .. } => {
            if tabs.is_empty() {
                return div().into_any_element();
            }
            let active = ctx
                .active_tabs
                .get(path)
                .copied()
                .unwrap_or(0)
                .min(tabs.len() - 1);
            let bar = h_flex()
                .flex_wrap()
                .gap_1()
                .p_0p5()
                .rounded(RADIUS_MD)
                .bg(rush.sunken)
                .border_1()
                .border_color(rush.border)
                .children(tabs.iter().enumerate().map(|(t_idx, tab)| {
                    let selected = t_idx == active;
                    let se = ctx.state_entity.clone();
                    let key = path.to_owned();
                    div()
                        .id(SharedString::from(format!(
                            "{}-{path}-tab-{t_idx}",
                            ctx.root_id
                        )))
                        .px_2p5()
                        .py_1()
                        .rounded(RADIUS_SM)
                        .cursor_pointer()
                        .smooth()
                        .when(selected, |d| {
                            d.bg(rush.surface).shadow(rush.shadow_control())
                        })
                        .when(!selected, |d| d.hover_bg(rush.fill))
                        .type_size(TYPE_MICRO)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if selected { rush.text } else { rush.text_muted })
                        .child(tab.label.clone())
                        .on_click(move |_, _, cx| {
                            se.update(cx, |s, cx| {
                                s.active_tabs.insert(key.clone(), t_idx);
                                cx.notify();
                            });
                        })
                }));

            let active_children = &tabs[active].children;
            v_flex()
                .w_full()
                .gap_2p5()
                .child(div().flex().child(bar))
                .children(
                    active_children
                        .iter()
                        .enumerate()
                        .map(|(i, c)| render_node(c, &format!("{path}-t{active}-{i}"), ctx)),
                )
                .into_any_element()
        }
        UiNode::Segmented {
            state_key,
            label,
            options,
        } => {
            let current = ctx
                .values
                .get(state_key)
                .map(StateVal::display_string)
                .or_else(|| options.first().cloned())
                .unwrap_or_default();
            let bar = h_flex()
                .flex_wrap()
                .gap_0p5()
                .p_0p5()
                .rounded(RADIUS_MD)
                .bg(rush.sunken)
                .border_1()
                .border_color(rush.border)
                .children(options.iter().enumerate().map(|(o_idx, opt)| {
                    let selected = *opt == current;
                    let se = ctx.state_entity.clone();
                    let sk = state_key.clone();
                    let val = opt.clone();
                    div()
                        .id(SharedString::from(format!(
                            "{}-{path}-seg-{o_idx}",
                            ctx.root_id
                        )))
                        .px_2p5()
                        .py_1()
                        .rounded(RADIUS_SM)
                        .cursor_pointer()
                        .smooth()
                        .when(selected, |d| d.bg(rush.accent))
                        .when(!selected, |d| d.hover_bg(rush.fill))
                        .type_size(TYPE_MICRO)
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if selected {
                            rush.on_accent
                        } else {
                            rush.text_muted
                        })
                        .child(opt.clone())
                        .on_click(move |_, _, cx| {
                            se.update(cx, |s, cx| {
                                s.values.insert(sk.clone(), StateVal::String(val.clone()));
                                cx.notify();
                            });
                        })
                }));
            v_flex()
                .gap_1()
                .when_some(label.as_ref(), |col, lbl| {
                    col.child(
                        div()
                            .type_size(TYPE_MICRO)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text)
                            .child(lbl.clone()),
                    )
                })
                .child(div().flex().child(bar))
                .into_any_element()
        }
        UiNode::Slider {
            state_key,
            label,
            prefix,
            unit,
            ..
        } => {
            let current = ctx.values.get(state_key).map_or(0.0, StateVal::as_f64);
            let display_val =
                format_value(current, Some("number"), prefix.as_deref(), unit.as_deref());
            v_flex()
                .w_full()
                .gap_1p5()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(label.clone().unwrap_or_else(|| state_key.clone())),
                        )
                        .child(
                            div()
                                .px_2()
                                .py_0p5()
                                .rounded(RADIUS_SM)
                                .bg(rush.sunken)
                                .border_1()
                                .border_color(rush.border)
                                .font(crate::fonts::mono_font(FontWeight::MEDIUM))
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(display_val),
                        ),
                )
                .when_some(ctx.sliders.get(state_key), |col, slider_state| {
                    col.child(Slider::new(slider_state))
                })
                .into_any_element()
        }
        UiNode::Toggle {
            state_key,
            label,
            description,
        } => {
            let checked = ctx.values.get(state_key).is_some_and(StateVal::as_bool);
            let se = ctx.state_entity.clone();
            let sk = state_key.clone();
            h_flex()
                .w_full()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rush.text)
                                .child(label.clone()),
                        )
                        .when_some(description.as_ref(), |col, desc| {
                            col.child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child(desc.clone()),
                            )
                        }),
                )
                .child(
                    Switch::new(SharedString::from(format!("{}-{path}-sw", ctx.root_id)))
                        .checked(checked)
                        .on_click(move |next, _, cx| {
                            let val = *next;
                            se.update(cx, |s, cx| {
                                s.values.insert(sk.clone(), StateVal::Bool(val));
                                cx.notify();
                            });
                        }),
                )
                .into_any_element()
        }
        UiNode::Accordion { items } => v_flex()
            .w_full()
            .rounded(RADIUS_MD)
            .bg(rush.canvas)
            .border_1()
            .border_color(rush.border)
            .overflow_hidden()
            .children(items.iter().enumerate().map(|(a_idx, item)| {
                let key = format!("{path}-a{a_idx}");
                let is_open = ctx.open_accordions.get(&key).copied().unwrap_or(item.open);
                let se = ctx.state_entity.clone();
                let key_click = key.clone();
                v_flex()
                    .w_full()
                    .when(a_idx > 0, |d| d.border_t_1().border_color(rush.hair))
                    .child(
                        h_flex()
                            .id(SharedString::from(format!(
                                "{}-{path}-acc-{a_idx}",
                                ctx.root_id
                            )))
                            .w_full()
                            .px_3()
                            .py_2()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .cursor_pointer()
                            .smooth()
                            .hover_bg(rush.fill)
                            .on_click(move |_, _, cx| {
                                se.update(cx, |s, cx| {
                                    let next = !s
                                        .open_accordions
                                        .get(&key_click)
                                        .copied()
                                        .unwrap_or(false);
                                    s.open_accordions.insert(key_click.clone(), next);
                                    cx.notify();
                                });
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .type_size(TYPE_SECONDARY)
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rush.text)
                                    .child(item.title.clone()),
                            )
                            .child(
                                Icon::new(if is_open {
                                    KitIcon::ChevronDown
                                } else {
                                    KitIcon::ChevronRight
                                })
                                .size(ICON_SM)
                                .text_color(rush.text_muted),
                            ),
                    )
                    .when(is_open, |d| {
                        d.child(v_flex().w_full().px_3().pb_3().gap_2().children(
                            item.children.iter().enumerate().map(|(c_idx, child)| {
                                render_node(child, &format!("{key}-{c_idx}"), ctx)
                            }),
                        ))
                    })
            }))
            .into_any_element(),
        UiNode::Table {
            columns,
            rows,
            searchable,
            sortable,
        } => {
            let query = ctx
                .table_queries
                .get(path)
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let sort = ctx.table_sorts.get(path).copied();

            let mut row_strings: Vec<Vec<String>> = rows
                .iter()
                .map(|r| -> Vec<String> {
                    (0..columns.len())
                        .map(|i| cell_to_string(r.get(i), ctx.values))
                        .collect()
                })
                .filter(|r| {
                    query.is_empty()
                        || r.iter()
                            .any(|cell| cell.to_ascii_lowercase().contains(&query))
                })
                .collect();

            if let Some((col_idx, asc)) = sort {
                row_strings.sort_by(|a, b| {
                    let va = a.get(col_idx).map(String::as_str).unwrap_or("");
                    let vb = b.get(col_idx).map(String::as_str).unwrap_or("");
                    let cmp = match (parse_sortable_num(va), parse_sortable_num(vb)) {
                        (Some(na), Some(nb)) => na.total_cmp(&nb),
                        _ => va.cmp(vb),
                    };
                    if asc { cmp } else { cmp.reverse() }
                });
            }

            let shown = row_strings.len();
            let total = rows.len();
            let count_text = if shown == total {
                format!("{total} rows")
            } else {
                format!("{shown} / {total} rows")
            };

            v_flex()
                .w_full()
                .gap_2()
                .when(*searchable, |col| {
                    col.child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .when_some(ctx.table_inputs.get(path), |row, input| {
                                row.child(div().w(px(220.0)).child(Input::new(input)))
                            })
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded(RADIUS_PILL)
                                    .bg(rush.sunken)
                                    .border_1()
                                    .border_color(rush.border)
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child(count_text),
                            ),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "{}-{path}-tbl-scroll",
                            ctx.root_id
                        )))
                        .w_full()
                        .rounded(RADIUS_MD)
                        .bg(rush.canvas)
                        .border_1()
                        .border_color(rush.border)
                        .overflow_hidden()
                        .overflow_x_scroll()
                        .restrict_scroll_to_axis()
                        .child(
                            v_flex()
                                .w_full()
                                .min_w(px((columns.len().max(1) as f32) * 110.0))
                                .child(
                                    h_flex()
                                        .w_full()
                                        .bg(rush.sunken)
                                        .border_b_1()
                                        .border_color(rush.border)
                                        .children(columns.iter().enumerate().map(
                                            |(c_idx, col_name)| {
                                                let indicator = match sort {
                                                    Some((idx, true)) if idx == c_idx => " ▲",
                                                    Some((idx, false)) if idx == c_idx => " ▼",
                                                    _ => "",
                                                };
                                                let se = ctx.state_entity.clone();
                                                let key = path.to_owned();
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "{}-{path}-th-{c_idx}",
                                                        ctx.root_id
                                                    )))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px_2p5()
                                                    .py_1p5()
                                                    .when(*sortable, |d| {
                                                        d.cursor_pointer()
                                                            .hover(|s| s.bg(rush.fill))
                                                            .on_click(move |_, _, cx| {
                                                                se.update(cx, |s, cx| {
                                                                    let next = match s
                                                                        .table_sorts
                                                                        .get(&key)
                                                                    {
                                                                        Some((idx, asc))
                                                                            if *idx == c_idx =>
                                                                        {
                                                                            (c_idx, !asc)
                                                                        }
                                                                        _ => (c_idx, true),
                                                                    };
                                                                    s.table_sorts
                                                                        .insert(key.clone(), next);
                                                                    cx.notify();
                                                                });
                                                            })
                                                    })
                                                    .truncate()
                                                    .type_size(TYPE_MICRO)
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rush.text_muted)
                                                    .child(format!("{col_name}{indicator}"))
                                            },
                                        )),
                                )
                                .children(row_strings.into_iter().enumerate().map(
                                    |(r_idx, row)| {
                                        h_flex()
                                            .w_full()
                                            .when(r_idx > 0, |r| {
                                                r.border_t_1().border_color(rush.hair)
                                            })
                                            .children(row.into_iter().map(|cell| {
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px_2p5()
                                                    .py_1p5()
                                                    .truncate()
                                                    .type_size(TYPE_MICRO)
                                                    .tabular_nums()
                                                    .text_color(rush.text)
                                                    .child(cell)
                                            }))
                                    },
                                )),
                        ),
                )
                .into_any_element()
        }
        UiNode::Button {
            label,
            action,
            style,
        } => {
            let lbl = eval_template(label, ctx.values);
            let act = eval_template(action, ctx.values);
            let btn_id = SharedString::from(format!("{}-{path}-btn", ctx.root_id));
            let on_act = ctx.on_action.clone();
            match style {
                ButtonStyle::Primary => primary_button(btn_id)
                    .label(lbl)
                    .on_click(move |_, window, cx| on_act(act.clone(), window, cx))
                    .into_any_element(),
                ButtonStyle::Secondary => secondary_button(btn_id)
                    .label(lbl)
                    .on_click(move |_, window, cx| on_act(act.clone(), window, cx))
                    .into_any_element(),
                ButtonStyle::Ghost => ghost_button(btn_id)
                    .label(lbl)
                    .on_click(move |_, window, cx| on_act(act.clone(), window, cx))
                    .into_any_element(),
            }
        }
        UiNode::Chart {
            kind,
            title,
            labels,
            series,
            prefix,
            unit,
            height,
        } => NativeChart::from_spec(
            SharedString::from(format!("{}-{path}-chart", ctx.root_id)),
            *kind,
            title.clone(),
            labels,
            series,
            prefix.clone(),
            unit.clone(),
            *height,
            ctx.values,
            rush,
        )
        .into_any_element(),
        UiNode::Diagram {
            title,
            source,
            graph,
        } => {
            let input = if let Some(g) = graph {
                DiagramInput::Json(g.clone())
            } else {
                DiagramInput::Mermaid(source.clone().unwrap_or_default())
            };
            NativeDiagram::new(
                SharedString::from(format!("{}-{path}-diag", ctx.root_id)),
                title.clone(),
                input,
                rush,
                Some(ctx.on_action.clone()),
                true,
            )
            .into_any_element()
        }
    }
}

fn cell_to_string(cell: Option<&Value>, state: &BTreeMap<String, StateVal>) -> String {
    match cell {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => eval_template(s, state),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(other) => other.to_string(),
    }
}

fn parse_sortable_num(s: &str) -> Option<f64> {
    let cleaned: String = s
        .chars()
        .filter(|c| !matches!(c, '$' | ',' | '%' | ' '))
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    cleaned.parse::<f64>().ok()
}
