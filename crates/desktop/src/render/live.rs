//! Native GPUI renderer for compiled `rushdino-jsx` programs.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClipboardItem, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderOnce, SharedString, Styled as _, Subscription, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable as _, h_flex,
    input::{Input, InputEvent, InputState},
    slider::{SliderEvent, SliderState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use rushdino_jsx::{ButtonStyle, UiAction, UiNode, UiProgram, UiState, UiTone, UiValue};

use crate::platform::fonts::mono_font;
use crate::theme::{
    RADIUS_LG, RushTheme, TYPE_BODY, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, TYPE_TITLE,
    TagTone, TypeScale as _, callout, data_table, field_control, ghost_button, primary_button,
    secondary_button, segmented_labeled, share_bar, slider, table_columns, tag, toggle,
};

use super::chart::{ChartProps, render_chart};

/// Callback invoked when a UI handler calls `send(prompt)`.
pub(crate) type UiSendHandler = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Renders a live Intelligent UI block (`rushdino-jsx`) directly onto native GPUI components.
pub(crate) fn render_ui_block(
    element_id: SharedString,
    source: String,
    closed: bool,
    rush: RushTheme,
    on_send: Option<UiSendHandler>,
) -> AnyElement {
    UiBlockView {
        element_id,
        source,
        closed,
        rush,
        on_send,
    }
    .into_any_element()
}

#[derive(Clone)]
struct CachedProgram {
    source: String,
    closed: bool,
    program: Rc<UiProgram>,
}

struct ControlSub {
    _sub: Subscription,
}

#[derive(IntoElement)]
struct UiBlockView {
    element_id: SharedString,
    source: String,
    closed: bool,
    rush: RushTheme,
    on_send: Option<UiSendHandler>,
}

impl RenderOnce for UiBlockView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = self.rush;
        let program_cache = window.use_keyed_state(
            (gpui::ElementId::from(self.element_id.clone()), "ui-program"),
            cx,
            |_, _| CachedProgram {
                source: self.source.clone(),
                closed: self.closed,
                program: Rc::new(UiProgram::compile(&self.source, !self.closed)),
            },
        );
        let needs_recompile = {
            let cached = program_cache.read(cx);
            cached.source != self.source || cached.closed != self.closed
        };
        if needs_recompile {
            program_cache.update(cx, |cached, _| {
                cached.source = self.source.clone();
                cached.closed = self.closed;
                cached.program = Rc::new(UiProgram::compile(&self.source, !self.closed));
            });
        }
        let program = program_cache.read(cx).program.clone();

        let state_entity = window.use_keyed_state(
            (gpui::ElementId::from(self.element_id.clone()), "ui-state"),
            cx,
            |_, _| UiState::default(),
        );

        let rendered = state_entity.update(cx, |state, _| program.render(state));

        if rendered.nodes.is_empty() && !self.closed {
            return div()
                .id(SharedString::from(format!("{}-streaming", self.element_id)))
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child("Building interactive view…")
                .into_any_element();
        }

        let ctx = RenderCtx {
            prefix: self.element_id,
            program,
            state: state_entity,
            rush,
            on_send: self.on_send,
        };

        let mut col = v_flex().w_full().min_w_0().gap_2();
        for (ix, node) in rendered.nodes.iter().enumerate() {
            col = col.child(render_node(node, &format!("n{ix}"), &ctx, window, cx));
        }
        col.into_any_element()
    }
}

#[derive(Clone)]
struct RenderCtx {
    prefix: SharedString,
    program: Rc<UiProgram>,
    state: Entity<UiState>,
    rush: RushTheme,
    on_send: Option<UiSendHandler>,
}

impl RenderCtx {
    fn id(&self, path: &str) -> SharedString {
        SharedString::from(format!("{}-{path}", self.prefix))
    }

    fn dispatch(&self, handler_id: usize, arg: UiValue, window: &mut Window, cx: &mut App) {
        let outcome = self.state.update(cx, |state, cx| {
            let out = self.program.dispatch(state, handler_id, arg);
            if out.changed {
                cx.notify();
            }
            out
        });
        for action in outcome.actions {
            match action {
                UiAction::Send(text) => {
                    if let Some(send) = &self.on_send {
                        send(text, window, cx);
                    } else {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                UiAction::Copy(text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                UiAction::Open(href) => {
                    crate::views::links::open_message_link(&href, cx);
                }
            }
        }
    }
}

fn render_node(
    node: &UiNode,
    path: &str,
    ctx: &RenderCtx,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let rush = &ctx.rush;
    match node {
        UiNode::Stack { gap, children } => {
            let mut col = v_flex().w_full().min_w_0();
            col = match gap {
                Some(g) => col.gap(px(g.clamp(0.0, 32.0))),
                None => col.gap_2(),
            };
            for (ix, child) in children.iter().enumerate() {
                col = col.child(render_node(child, &format!("{path}-{ix}"), ctx, window, cx));
            }
            col.into_any_element()
        }
        UiNode::Row { gap, children } => {
            let mut row = h_flex().w_full().min_w_0().flex_wrap().items_center();
            row = match gap {
                Some(g) => row.gap(px(g.clamp(0.0, 32.0))),
                None => row.gap_2(),
            };
            for (ix, child) in children.iter().enumerate() {
                row = row.child(render_node(child, &format!("{path}-{ix}"), ctx, window, cx));
            }
            row.into_any_element()
        }
        UiNode::Grid {
            columns,
            gap,
            children,
        } => {
            let cols = (*columns).clamp(1, 6);
            let spacing = px(gap.unwrap_or(8.0).clamp(0.0, 32.0));
            let mut outer = v_flex().w_full().min_w_0().gap(spacing);
            for (row_ix, chunk) in children.chunks(cols).enumerate() {
                let mut row = h_flex().w_full().min_w_0().items_start().gap(spacing);
                for (col_ix, child) in chunk.iter().enumerate() {
                    let child_path = format!("{path}-g{row_ix}-{col_ix}");
                    row = row.child(div().flex_1().min_w_0().child(render_node(
                        child,
                        &child_path,
                        ctx,
                        window,
                        cx,
                    )));
                }
                for _ in chunk.len()..cols {
                    row = row.child(div().flex_1().min_w_0());
                }
                outer = outer.child(row);
            }
            outer.into_any_element()
        }
        UiNode::Card {
            title,
            subtitle,
            children,
            ..
        } => {
            let mut card = v_flex()
                .w_full()
                .min_w_0()
                .p_3()
                .gap_2()
                .rounded(RADIUS_LG)
                .bg(rush.inset());
            if let Some(title) = title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                card = card.child(
                    v_flex()
                        .gap_0p5()
                        .child(
                            div()
                                .type_size(TYPE_BODY)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rush.text)
                                .child(title.to_owned()),
                        )
                        .when_some(
                            subtitle.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                            |col, sub| {
                                col.child(
                                    div()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_muted)
                                        .child(sub.to_owned()),
                                )
                            },
                        ),
                );
            }
            for (ix, child) in children.iter().enumerate() {
                card = card.child(render_node(child, &format!("{path}-{ix}"), ctx, window, cx));
            }
            card.into_any_element()
        }
        UiNode::Divider => div().w_full().h_px().bg(rush.hair).into_any_element(),
        UiNode::Heading { text, level } => {
            let scale = match level {
                1 => TYPE_HEADLINE,
                2 => TYPE_TITLE,
                _ => TYPE_BODY,
            };
            div()
                .w_full()
                .min_w_0()
                .type_size(scale)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rush.text)
                .child(text.clone())
                .into_any_element()
        }
        UiNode::Text { text, muted, mono } => {
            let el = div()
                .min_w_0()
                .prose_size(TYPE_BODY)
                .text_color(if *muted { rush.text_muted } else { rush.text })
                .when(*mono, |d| d.font(mono_font(FontWeight::NORMAL)))
                .child(text.clone());
            el.into_any_element()
        }
        UiNode::Metric {
            label,
            value,
            delta,
            tone,
        } => {
            let value_color = tone_ink(*tone, rush);
            v_flex()
                .min_w_0()
                .p_3()
                .gap_1()
                .rounded(RADIUS_LG)
                .bg(rush.inset())
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .truncate()
                        .child(label.clone()),
                )
                .child(
                    h_flex()
                        .items_center()
                        .gap_2()
                        .flex_wrap()
                        .child(
                            div()
                                .type_size(TYPE_TITLE)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(value_color)
                                .child(value.clone()),
                        )
                        .when_some(
                            delta.as_deref().map(str::trim).filter(|d| !d.is_empty()),
                            |row, d| row.child(tag(d.to_owned(), to_tag_tone(*tone), rush)),
                        ),
                )
                .into_any_element()
        }
        UiNode::Badge { label, tone } => {
            tag(label.clone(), to_tag_tone(*tone), rush).into_any_element()
        }
        UiNode::Callout { title, text, tone } => {
            let icon = match tone {
                UiTone::Danger => KitIcon::CircleAlert,
                UiTone::Attention => KitIcon::TriangleAlert,
                UiTone::Success => KitIcon::CircleCheck,
                _ => KitIcon::Info,
            };
            callout(
                icon,
                to_tag_tone(*tone),
                title
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(|t| SharedString::from(t.to_owned())),
                div()
                    .prose_size(TYPE_SECONDARY)
                    .text_color(rush.text)
                    .child(text.clone()),
                rush,
            )
            .into_any_element()
        }
        UiNode::Progress {
            label,
            value,
            max,
            tone,
        } => {
            let share = (*value / (*max).max(1e-6)).clamp(0.0, 1.0) as f32;
            let pct = (share * 100.0).round() as i64;
            let color = match tone {
                UiTone::Success => rush.success,
                UiTone::Attention => rush.attention,
                UiTone::Danger => rush.danger,
                UiTone::Muted => rush.text_muted,
                _ => rush.accent,
            };
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(label.clone().unwrap_or_default()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child(format!("{pct}%")),
                        ),
                )
                .child(share_bar(share, color, rush))
                .into_any_element()
        }
        UiNode::Tabs {
            active,
            on_change,
            items,
        } => {
            if items.is_empty() {
                return div().into_any_element();
            }
            let local_tab = window.use_keyed_state(
                (gpui::ElementId::from(ctx.id(path)), "local-tab"),
                cx,
                |_, _| *active,
            );
            let current = if on_change.is_some() {
                (*active).min(items.len() - 1)
            } else {
                (*local_tab.read(cx)).min(items.len() - 1)
            };
            let options: Vec<(usize, SharedString)> = items
                .iter()
                .enumerate()
                .map(|(ix, item)| (ix, SharedString::from(item.label.clone())))
                .collect();
            let handler = *on_change;
            let ctx_cb = ctx.clone();
            let bar = segmented_labeled(
                ctx.id(path),
                options,
                current,
                rush,
                move |ix, window, cx| {
                    if let Some(h) = handler {
                        ctx_cb.dispatch(h, UiValue::Number(ix as f64), window, cx);
                    } else {
                        local_tab.update(cx, |slot, cx| {
                            *slot = ix;
                            cx.notify();
                        });
                    }
                },
            );
            let mut pane = v_flex().w_full().min_w_0().gap_2();
            for (ix, child) in items[current].children.iter().enumerate() {
                pane = pane.child(render_node(
                    child,
                    &format!("{path}-t{current}-{ix}"),
                    ctx,
                    window,
                    cx,
                ));
            }
            v_flex()
                .w_full()
                .min_w_0()
                .gap_2()
                .child(bar)
                .child(pane)
                .into_any_element()
        }
        UiNode::Table { columns, rows } => {
            let cols = table_columns(columns, rows);
            let header: Vec<AnyElement> = columns
                .iter()
                .map(|c| div().child(c.clone()).into_any_element())
                .collect();
            let body: Vec<Vec<AnyElement>> = rows
                .iter()
                .map(|row| {
                    (0..columns.len())
                        .map(|ix| {
                            div()
                                .child(row.get(ix).cloned().unwrap_or_default())
                                .into_any_element()
                        })
                        .collect()
                })
                .collect();
            data_table(ctx.id(path), &cols, header, body, rush).into_any_element()
        }
        UiNode::Chart {
            kind,
            title,
            labels,
            series,
            prefix,
            unit,
        } => render_chart(
            ctx.id(path),
            ChartProps {
                kind: *kind,
                title: title.as_deref(),
                labels,
                series,
                prefix: prefix.as_deref(),
                unit: unit.as_deref(),
            },
            rush,
        ),
        UiNode::Button {
            label,
            style,
            disabled,
            on_click,
        } => {
            let id = ctx.id(path);
            let btn = match style {
                ButtonStyle::Primary => primary_button(id),
                ButtonStyle::Secondary => secondary_button(id),
                ButtonStyle::Ghost => ghost_button(id),
            }
            .label(label.clone())
            .disabled(*disabled || on_click.is_none());

            let ctx_cb = ctx.clone();
            if let Some(handler) = *on_click {
                btn.on_click(move |_, window, cx| {
                    ctx_cb.dispatch(handler, UiValue::Null, window, cx);
                })
                .into_any_element()
            } else {
                btn.into_any_element()
            }
        }
        UiNode::Slider {
            label,
            value,
            min,
            max,
            step,
            prefix,
            unit,
            on_change,
        } => {
            let step_val = step.unwrap_or(1.0) as f32;
            let slider_id = ctx.id(path);
            let slider_state = window.use_keyed_state(
                (gpui::ElementId::from(slider_id.clone()), "slider"),
                cx,
                |_, _| {
                    SliderState::new()
                        .min(*min as f32)
                        .max(*max as f32)
                        .step(step_val)
                        .default_value(*value as f32)
                },
            );
            let current_in_control = f64::from(slider_state.read(cx).value().end());
            if (current_in_control - *value).abs() > 1e-3 {
                slider_state.update(cx, |s, cx| {
                    s.set_value(*value as f32, window, cx);
                });
            }
            if let Some(handler) = *on_change {
                let ctx_cb = ctx.clone();
                let watched = slider_state.clone();
                let _ = window.use_keyed_state(
                    (
                        gpui::ElementId::from(slider_id.clone()),
                        format!("slider-sub-{handler}"),
                    ),
                    cx,
                    |window, cx| {
                        let sub = cx.subscribe_in(
                            &watched,
                            window,
                            move |_, _, event: &SliderEvent, window, cx| {
                                if let SliderEvent::Change(val) = event {
                                    ctx_cb.dispatch(
                                        handler,
                                        UiValue::Number(f64::from(val.end())),
                                        window,
                                        cx,
                                    );
                                }
                            },
                        );
                        ControlSub { _sub: sub }
                    },
                );
            }
            let title = label.clone().unwrap_or_else(|| "Value".to_owned());
            let formatted = format!(
                "{}{}{}",
                prefix.as_deref().unwrap_or_default(),
                UiValue::Number(*value).display_text(),
                unit.as_deref().unwrap_or_default()
            );
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(title.clone()),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child(formatted),
                        ),
                )
                .child(slider(title, &slider_state, rush))
                .into_any_element()
        }
        UiNode::Toggle {
            label,
            description,
            checked,
            on_change,
        } => {
            let ctx_cb = ctx.clone();
            let mut sw = toggle(ctx.id(path), rush)
                .checked(*checked)
                .accessibility_label(label.clone());
            if let Some(handler) = *on_change {
                sw = sw.on_change(move |next, window, cx| {
                    ctx_cb.dispatch(handler, UiValue::Bool(*next), window, cx);
                });
            }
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
                                .text_color(rush.text)
                                .child(label.clone()),
                        )
                        .when_some(
                            description
                                .as_deref()
                                .map(str::trim)
                                .filter(|d| !d.is_empty()),
                            |col, desc| {
                                col.child(
                                    div()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_muted)
                                        .child(desc.to_owned()),
                                )
                            },
                        ),
                )
                .child(sw)
                .into_any_element()
        }
        UiNode::Segmented {
            label,
            options,
            value,
            on_change,
        } => {
            if options.is_empty() {
                return div().into_any_element();
            }
            let selected = options.iter().position(|o| o == value).unwrap_or(0);
            let pairs: Vec<(usize, SharedString)> = options
                .iter()
                .enumerate()
                .map(|(ix, opt)| (ix, SharedString::from(opt.clone())))
                .collect();
            let opts_owned = options.clone();
            let handler = *on_change;
            let ctx_cb = ctx.clone();
            let control = segmented_labeled(
                ctx.id(path),
                pairs,
                selected,
                rush,
                move |ix, window, cx| {
                    if let (Some(h), Some(choice)) = (handler, opts_owned.get(ix)) {
                        ctx_cb.dispatch(h, UiValue::String(choice.clone()), window, cx);
                    }
                },
            );
            v_flex()
                .w_full()
                .gap_1()
                .when_some(
                    label.as_deref().map(str::trim).filter(|l| !l.is_empty()),
                    |col, l| {
                        col.child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child(l.to_owned()),
                        )
                    },
                )
                .child(control)
                .into_any_element()
        }
        UiNode::Input {
            label,
            placeholder,
            value,
            on_change,
        } => {
            let input_id = ctx.id(path);
            let placeholder_str = placeholder.clone().unwrap_or_default();
            let initial_val = value.clone();
            let input_state = window.use_keyed_state(
                (gpui::ElementId::from(input_id.clone()), "input"),
                cx,
                |window, cx| {
                    let mut st = InputState::new(window, cx);
                    if !placeholder_str.is_empty() {
                        st = st.placeholder(placeholder_str);
                    }
                    if !initial_val.is_empty() {
                        st.set_value(initial_val, window, cx);
                    }
                    st
                },
            );
            if let Some(handler) = *on_change {
                let ctx_cb = ctx.clone();
                let watched = input_state.clone();
                let _ = window.use_keyed_state(
                    (
                        gpui::ElementId::from(input_id.clone()),
                        format!("input-sub-{handler}"),
                    ),
                    cx,
                    |window, cx| {
                        let sub = cx.subscribe_in(
                            &watched,
                            window,
                            move |_, state, event: &InputEvent, window, cx| {
                                if matches!(event, InputEvent::Change) {
                                    let text = state.read(cx).value().to_string();
                                    ctx_cb.dispatch(handler, UiValue::String(text), window, cx);
                                }
                            },
                        );
                        ControlSub { _sub: sub }
                    },
                );
            }
            v_flex()
                .w_full()
                .gap_1()
                .when_some(
                    label.as_deref().map(str::trim).filter(|l| !l.is_empty()),
                    |col, l| {
                        col.child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child(l.to_owned()),
                        )
                    },
                )
                .child(field_control(Input::new(&input_state), rush))
                .into_any_element()
        }
    }
}

fn to_tag_tone(tone: UiTone) -> TagTone {
    match tone {
        UiTone::Neutral | UiTone::Muted => TagTone::Neutral,
        UiTone::Accent => TagTone::Accent,
        UiTone::Success => TagTone::Success,
        UiTone::Attention => TagTone::Attention,
        UiTone::Danger => TagTone::Danger,
    }
}

fn tone_ink(tone: UiTone, rush: &RushTheme) -> gpui::Hsla {
    match tone {
        UiTone::Accent => rush.accent_text,
        UiTone::Success => rush.success,
        UiTone::Attention => rush.attention,
        UiTone::Danger => rush.danger,
        UiTone::Muted => rush.text_muted,
        UiTone::Neutral => rush.text,
    }
}
