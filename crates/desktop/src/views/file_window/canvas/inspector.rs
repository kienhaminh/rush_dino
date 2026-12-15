//! Native properties for the selected canvas element.
use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    h_flex,
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName;

use super::FileWindow;
use crate::models::canvas::edit::{self, Property};
use crate::models::canvas::{FrameContent, FrameKind, frame_key};
use crate::models::spaces::FileKind;
use crate::theme::TypeScale as _;
use crate::theme::{
    RushTheme, TYPE_MICRO, TYPE_SECONDARY, action_icon, field_control_sm, secondary_button,
    section_heading,
};

const LABELS: [&str; 7] = ["Name", "X", "Y", "Width", "Height", "Fill", "Text"];

fn property(index: usize) -> Property {
    match index {
        0 => Property::Name,
        1 => Property::X,
        2 => Property::Y,
        3 => Property::Width,
        4 => Property::Height,
        5 => Property::Fill,
        _ => Property::Text,
    }
}

pub(in super::super) struct Inspector {
    inputs: Vec<Entity<InputState>>,
    _subscriptions: Vec<Subscription>,
    target: Option<(String, String)>,
    source: Option<String>,
    baseline: Vec<String>,
    available: Vec<bool>,
    error: Option<String>,
}

impl Inspector {
    pub(in super::super) fn new(
        kind: FileKind,
        window: &mut Window,
        cx: &mut Context<FileWindow>,
    ) -> Self {
        let mut inputs = Vec::new();
        let mut subscriptions = Vec::new();
        for index in 0..if kind == FileKind::Canvas {
            LABELS.len()
        } else {
            0
        } {
            let input = cx.new(|cx| InputState::new(window, cx));
            subscriptions.push(cx.subscribe_in(
                &input,
                window,
                move |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::PressEnter { .. } => this.commit_inspector(index, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ));
            inputs.push(input);
        }
        Self {
            inputs,
            _subscriptions: subscriptions,
            target: None,
            source: None,
            baseline: vec![String::new(); 7],
            available: vec![false; 7],
            error: None,
        }
    }

    fn dirty(&self, cx: &gpui::App) -> bool {
        self.inputs
            .iter()
            .zip(&self.baseline)
            .any(|(input, value)| input.read(cx).value().as_ref() != value)
    }
}

impl FileWindow {
    pub(super) fn editing_canvas_field(&self, cx: &gpui::App) -> bool {
        self.canvas_editor.pending_selection.is_none()
            && self.canvas_editor.panel == super::Panel::Properties
            && self
                .canvas_editor
                .open
                .unwrap_or(!self.canvas_editor.narrow)
            && self.inspector.target.as_ref().is_some_and(|(path, id)| {
                self.canvas.selected_frame.as_ref() == Some(path)
                    && self.canvas.selected_layer.as_ref() == Some(id)
                    && self.inspector.dirty(cx)
            })
    }

    fn inspector_selection(&self) -> Option<(String, Option<String>, FrameKind, String, String)> {
        let path = self.canvas.selected_frame.as_ref()?;
        let frame = self
            .canvas
            .page()?
            .frames
            .iter()
            .find(|f| &f.path == path)?;
        let FrameContent::Ready { content, .. } = self.canvas.frames.get(&frame_key(frame))? else {
            return None;
        };
        Some((
            path.clone(),
            self.canvas.selected_layer.clone(),
            frame.kind,
            self.canvas
                .selection_label()
                .unwrap_or_else(|| frame.name.clone()),
            content.clone(),
        ))
    }

    fn commit_inspector(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((path, Some(layer), FrameKind::Svg, _, source)) = self.inspector_selection()
        else {
            return;
        };
        if self.inspector.target.as_ref() != Some(&(path, layer))
            || self.inspector.source.as_ref() != Some(&source)
        {
            self.inspector.error =
                Some("The selection or file changed. Reload the properties before saving.".into());
            cx.notify();
            return;
        }
        if !self.inspector.available[index] {
            return;
        }
        let value = self.inspector.inputs[index].read(cx).value().to_string();
        match self.apply_canvas_property(property(index), &value, cx) {
            Ok(()) => {
                self.inspector.baseline[index] = value;
                self.inspector.source = self.inspector_selection().map(|selection| selection.4);
                self.inspector.error = None;
            }
            Err(error) => self.inspector.error = Some(error),
        }
        cx.notify();
    }

    pub(in super::super) fn render_canvas_inspector(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selection = self.inspector_selection();
        // A refreshed frame may temporarily be loading. Keep any draft intact until its
        // new source is available so that a poll cannot silently discard typing.
        if selection.is_none() && self.canvas.selected_frame.is_some() {
            let unavailable = self
                .canvas
                .page()
                .and_then(|page| {
                    page.frames
                        .iter()
                        .find(|frame| self.canvas.selected_frame.as_ref() == Some(&frame.path))
                })
                .is_some_and(|frame| {
                    frame.bytes > crate::models::canvas::MAX_FRAME_BYTES
                        || matches!(
                            self.canvas.frames.get(&frame_key(frame)),
                            Some(FrameContent::Failed)
                        )
                });
            let status = if unavailable {
                "Properties unavailable for this frame."
            } else {
                "Loading properties…"
            };
            return v_flex()
                .size_full()
                .p_3()
                .gap_3()
                .child(
                    section_heading(div())
                        .text_color(rush.text)
                        .child("Properties"),
                )
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child(status),
                )
                .into_any_element();
        }
        let target = selection.as_ref().and_then(|(path, layer, kind, _, _)| {
            if *kind == FrameKind::Svg {
                layer.as_ref().map(|id| (path.clone(), id.clone()))
            } else {
                None
            }
        });
        let changed_target = self.inspector.target != target;
        let changed_source = selection
            .as_ref()
            .is_some_and(|(_, _, _, _, source)| self.inspector.source.as_ref() != Some(source));
        if changed_target || (changed_source && !self.inspector.dirty(cx)) {
            self.inspector.target = target.clone();
            self.inspector.source = selection.as_ref().map(|s| s.4.clone());
            self.inspector.error = None;
            self.inspector.available.fill(false);
            let mut values = vec![String::new(); 7];
            if let (Some((_, layer)), Some((_, _, _, _, source))) = (&target, &selection)
                && let Ok(editable) = edit::inspect(source, layer)
            {
                values[0] = editable.name;
                let number = |value: Option<f64>| value.map(|v| v.to_string()).unwrap_or_default();
                values[1] = number(editable.x);
                values[2] = number(editable.y);
                values[3] = number(editable.width);
                values[4] = number(editable.height);
                values[5] = editable.fill.clone().unwrap_or_default();
                values[6] = editable.text.clone().unwrap_or_default();
                self.inspector.available = vec![
                    true,
                    editable.geometry_editable,
                    editable.geometry_editable,
                    editable.geometry_editable && editable.width.is_some(),
                    editable.geometry_editable && editable.height.is_some(),
                    editable.geometry_editable,
                    editable.text.is_some(),
                ];
            }
            self.inspector.baseline = values.clone();
            for (input, value) in self.inspector.inputs.iter().zip(values) {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
        }
        let mut panel = v_flex()
            .id("canvas-inspector")
            .size_full()
            .overflow_y_scrollbar()
            .p_3()
            .gap_3()
            .child(
                section_heading(div())
                    .text_color(rush.text)
                    .child("Properties"),
            );
        match selection {
            None => {
                panel = panel.child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text_muted)
                        .child("Select a frame or layer."),
                );
            }
            Some((_, layer, kind, name, _)) => {
                if layer.is_none()
                    || kind == FrameKind::Html
                    || !self.inspector.available.iter().any(|v| *v)
                {
                    let summary = if layer.is_none() {
                        self.canvas
                            .page()
                            .and_then(|page| {
                                page.frames.iter().find(|frame| {
                                    self.canvas.selected_frame.as_ref() == Some(&frame.path)
                                })
                            })
                            .and_then(|frame| self.canvas.parsed(frame))
                            .map(|parsed| {
                                let format = if kind == FrameKind::Svg {
                                    "SVG"
                                } else {
                                    "HTML"
                                };
                                format!("{format} · {} × {}", parsed.size.width, parsed.size.height)
                            })
                            .unwrap_or_default()
                    } else {
                        "Edit this layer in Team.".into()
                    };
                    panel = panel
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .text_color(rush.text)
                                .child(name),
                        )
                        .child(
                            div()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .child(summary),
                        );
                } else {
                    if changed_source && self.inspector.dirty(cx) {
                        panel = panel
                            .child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.danger)
                                    .child("This file changed while you were editing."),
                            )
                            .child(
                                secondary_button("reload-canvas-properties")
                                    .label("Reload properties")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.inspector.target = None;
                                        cx.notify();
                                    })),
                            );
                    }
                    for (index, label) in LABELS.into_iter().enumerate() {
                        if !self.inspector.available[index] {
                            continue;
                        }
                        let value = self.inspector.inputs[index].read(cx).value();
                        let modified = value.as_ref() != self.inspector.baseline[index];
                        let swatch = (property(index) == Property::Fill)
                            .then(|| gpui::Rgba::try_from(value.as_ref()).ok())
                            .flatten();
                        let input = field_control_sm(Input::new(&self.inspector.inputs[index]))
                            .aria_label(label)
                            .when(modified, |input| {
                                input.suffix(
                                    action_icon(
                                        format!("canvas-property-{index}"),
                                        IconName::Check,
                                        format!("Apply {}", label.to_lowercase()),
                                    )
                                    .size(px(18.0))
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| this.commit_inspector(index, cx),
                                    )),
                                )
                            });
                        panel = panel.child(
                            h_flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    h_flex()
                                        .w(px(48.0))
                                        .gap_1()
                                        .flex_shrink_0()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_muted)
                                        .child(label)
                                        .when_some(swatch, |row, color| {
                                            row.child(
                                                div()
                                                    .size(px(12.0))
                                                    .rounded(crate::theme::RADIUS_SM)
                                                    .border_1()
                                                    .border_color(rush.hair)
                                                    .bg(color),
                                            )
                                        }),
                                )
                                .child(div().flex_1().min_w_0().child(input)),
                        );
                    }
                }
            }
        }
        if let Some(error) = self.inspector.error.clone() {
            panel = panel.child(
                div()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.danger)
                    .child(error),
            );
        }
        panel.into_any_element()
    }
}
