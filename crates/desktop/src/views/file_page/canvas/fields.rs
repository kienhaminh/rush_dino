//! Properties of what is picked on the running board: a frame's place and size, several frames'
//! arrangement, or an element's fields. A field shows only where it means something.
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, Hsla,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Subscription, Window, div, px,
};
use gpui_component::{
    Disableable as _,
    color_picker::{ColorPickerEvent, ColorPickerState},
    h_flex,
    input::{Escape, Input, InputEvent, InputState, Textarea, TextareaState},
    scroll::ScrollableElement as _,
    v_flex,
};
use gpui_kit_assets::IconName;
use serde_json::json;

use super::super::export::Format;
use super::FilePage;
use super::deck::Notes;
use super::styles::{NamedColor, Reach, SharedFields, color_control, named_colors};
use crate::models::canvas::board::{Arrange, Field, Put};
use crate::models::canvas::{FrameContent, FrameKind, PlacedFrame, frame_key, index};
use crate::models::spaces::FileKind;
use crate::theme::TypeScale as _;
use crate::theme::menu::{DropdownMenu as _, MenuItem};
use crate::theme::{
    CONTROL_HEIGHT, RushTheme, TYPE_MICRO, TYPE_SECONDARY, action_icon, color_text, field_control,
    growing_field, secondary_button, section_heading, segmented_control, select_button,
};

const LABEL_WIDTH: f32 = 60.0;
/// Colors of the frame offered first in a color field.
const OWN_COLORS: usize = 9;

enum Control {
    Line(Entity<InputState>),
    Lines(Entity<TextareaState>),
    Color(Entity<ColorPickerState>),
    /// Chosen from a few values, so it holds nothing.
    Choice,
}

#[derive(Clone, PartialEq)]
struct Target {
    path: String,
    /// `None` is the frame itself.
    node: Option<usize>,
}

pub(in super::super) struct Fields {
    controls: Vec<(Field, Control)>,
    target: Option<Target>,
    /// What each control was last given, so what the user wrote since is known.
    shown: HashMap<Field, String>,
    /// Whether changes go to the picked element or to all that share its class.
    pub(super) reach: Reach,
    /// What the frames share, shown while nothing is picked.
    pub(super) shared: SharedFields,
    /// What the speaker says, on a deck.
    pub(super) notes: Option<Notes>,
    pub(super) error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Fields {
    pub(in super::super) fn new(
        kind: FileKind,
        window: &mut Window,
        cx: &mut Context<FilePage>,
    ) -> Self {
        let mut controls = Vec::new();
        let mut subscriptions = Vec::new();
        let wanted: &[Field] = if kind.holds_frames() {
            &Field::ALL
        } else {
            &[]
        };
        for &field in wanted {
            let control = if !field.choices().is_empty() {
                Control::Choice
            } else if field.is_color() {
                let state = cx.new(|cx| ColorPickerState::new(window, cx));
                subscriptions.push(cx.subscribe_in(
                    &state,
                    window,
                    move |this, _, event: &ColorPickerEvent, _, cx| {
                        let ColorPickerEvent::Change(color) = event;
                        let written = color.map(color_text).unwrap_or_default();
                        this.commit_field(field, written, cx);
                    },
                ));
                Control::Color(state)
            } else if field == Field::Text {
                let state = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 8));
                subscriptions.push(cx.subscribe_in(
                    &state,
                    window,
                    move |this, state, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Blur) {
                            let written = state.read(cx).value().to_string();
                            this.commit_field(field, written, cx);
                        }
                    },
                ));
                Control::Lines(state)
            } else {
                let state = cx.new(|cx| InputState::new(window, cx));
                subscriptions.push(cx.subscribe_in(
                    &state,
                    window,
                    move |this, state, event: &InputEvent, _, cx| {
                        if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                            let written = state.read(cx).value().to_string();
                            this.commit_field(field, written, cx);
                        }
                    },
                ));
                Control::Line(state)
            };
            controls.push((field, control));
        }
        Self {
            controls,
            target: None,
            shown: HashMap::new(),
            reach: Reach::default(),
            shared: SharedFields::default(),
            notes: Notes::new(kind, window, cx),
            error: None,
            _subscriptions: subscriptions,
        }
    }
}

/// The color control cuts what it shows down to whole steps, so each part is kept a little above.
pub(super) fn parsed_color(text: &str) -> Option<Hsla> {
    let color = gpui::Rgba::try_from(text).ok()?;
    let [r, g, b, a] =
        [color.r, color.g, color.b, color.a].map(|part| (part + 0.25 / 255.).min(1.));
    Some(gpui::Rgba { r, g, b, a }.into())
}

/// The colors a frame is made of, the most used first.
fn own_colors(source: &str) -> Vec<Hsla> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for (at, _) in source.match_indices('#').take(4000) {
        let digits = source[at + 1..]
            .bytes()
            .take_while(u8::is_ascii_hexdigit)
            .count();
        let color = match digits {
            6 => source[at..at + 7].to_ascii_lowercase(),
            3 => source[at + 1..at + 4]
                .chars()
                .fold("#".to_owned(), |hex, c| {
                    let c = c.to_ascii_lowercase();
                    format!("{hex}{c}{c}")
                }),
            _ => continue,
        };
        match counts.iter_mut().find(|(known, _)| *known == color) {
            Some((_, count)) => *count += 1,
            None => counts.push((color, 1)),
        }
    }
    counts.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
    counts
        .iter()
        .take(OWN_COLORS)
        .filter_map(|(color, _)| parsed_color(color))
        .collect()
}

/// Rows of the panel, in groups that belong together.
const GROUPS: [&[&[Field]]; 4] = [
    &[&[Field::X, Field::Y], &[Field::Width, Field::Height]],
    &[
        &[Field::Direction],
        &[Field::Align],
        &[Field::Gap],
        &[Field::Padding],
    ],
    &[
        &[Field::Fill],
        &[Field::Stroke],
        &[Field::Radius],
        &[Field::Opacity],
    ],
    &[
        &[Field::Text],
        &[Field::Color],
        &[Field::FontSize],
        &[Field::Weight],
    ],
];

impl FilePage {
    pub(super) fn commit_field(&mut self, field: Field, written: String, cx: &mut Context<Self>) {
        let Some(target) = self.fields.target.clone() else {
            return;
        };
        if self.fields.shown.get(&field) == Some(&written) {
            return;
        }
        let result = match target.node {
            Some(node) => {
                let info = self
                    .live
                    .element()
                    .filter(|(path, info)| *path == target.path && info.node == node)
                    .map(|(_, info)| info.clone());
                // Without the element there is nothing to write it on.
                let Some(info) = info else { return };
                let reach = self.fields.reach.clone();
                match (field.read(&written, &info), reach) {
                    (Ok(fields), Reach::Class(class)) if !field.is_own() => {
                        self.change_class(&target.path, node, &class, &declarations(&fields), cx)
                    }
                    (Ok(fields), _) => {
                        self.live.tell(
                            "set",
                            &json!({ "path": target.path, "node": node, "fields": fields }),
                        );
                        Ok(())
                    }
                    (Err(error), _) => Err(error),
                }
            }
            None => self.set_frame_field(&target.path, field, &written, cx),
        };
        match result {
            Ok(()) => {
                self.fields.shown.insert(field, written);
                self.fields.error = None;
            }
            Err(error) => self.fields.error = Some(error),
        }
        cx.notify();
    }

    fn set_frame_field(
        &mut self,
        path: &str,
        field: Field,
        written: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let placed = self.canvas.placed();
        let placed = placed
            .iter()
            .find(|placed| placed.frame.path == path)
            .ok_or("This frame is no longer in the canvas.")?;
        let number = written
            .trim()
            .trim_end_matches("px")
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|number| number.is_finite())
            .ok_or_else(|| format!("{} takes a number.", field.label()))?;
        let mut put = Put {
            path: path.to_owned(),
            x: placed.x,
            y: placed.y,
            w: placed.size.width,
            h: placed.size.height,
            sized: matches!(field, Field::Width | Field::Height),
        };
        match field {
            Field::X => put.x = number,
            Field::Y => put.y = number,
            Field::Width => put.w = number.clamp(index::SMALLEST_SIDE, index::LARGEST_SIDE),
            _ => put.h = number.clamp(index::SMALLEST_SIDE, index::LARGEST_SIDE),
        }
        self.put_frames(&[put], cx);
        Ok(())
    }

    /// What the panel has fields for, with their values now.
    fn field_values(&self, picked: &[PlacedFrame]) -> (Option<Target>, HashMap<Field, String>) {
        if let Some((path, info)) = self.live.element() {
            let values = Field::ALL
                .into_iter()
                .filter_map(|field| Some((field, field.value(info)?)))
                .collect();
            let target = Target {
                path: path.to_owned(),
                node: Some(info.node),
            };
            return (Some(target), values);
        }
        // A slide has no place, and the size of its deck.
        let [frame] = picked else {
            return (None, HashMap::new());
        };
        if self.is_deck() {
            return (None, HashMap::new());
        }
        let short = |value: f64| ((value * 10.0).round() / 10.0).to_string();
        let mut values = HashMap::from([(Field::X, short(frame.x)), (Field::Y, short(frame.y))]);
        // A drawing is as large as it says.
        if frame.frame.kind == FrameKind::Html {
            values.insert(Field::Width, short(frame.size.width));
            values.insert(Field::Height, short(frame.size.height));
        }
        let target = Target {
            path: frame.frame.path.clone(),
            node: None,
        };
        (Some(target), values)
    }

    /// Gives the controls the values of what is picked, but never takes what the user is
    /// writing.
    fn fill_fields(
        &mut self,
        target: Option<Target>,
        values: &HashMap<Field, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let other = self.fields.target != target;
        if other {
            self.fields.target = target;
            self.fields.shown.clear();
            self.fields.reach = Reach::This;
            self.fields.error = None;
        }
        for (field, control) in &self.fields.controls {
            let Some(value) = values.get(field) else {
                continue;
            };
            if self.fields.shown.get(field) == Some(value) {
                continue;
            }
            let shown = SharedString::from(value.clone());
            match control {
                Control::Line(state) => {
                    if !other && state.focus_handle(cx).is_focused(window) {
                        continue;
                    }
                    state.update(cx, |state, cx| state.set_value(shown, window, cx));
                }
                Control::Lines(state) => {
                    if !other && state.focus_handle(cx).is_focused(window) {
                        continue;
                    }
                    state.update(cx, |state, cx| state.set_value(shown, window, cx));
                }
                Control::Color(state) => {
                    let color = parsed_color(value);
                    state.update(cx, |state, cx| match color {
                        Some(color) => state.set_value(color, window, cx),
                        None => state.clear_value(window, cx),
                    });
                }
                Control::Choice => {}
            }
            self.fields.shown.insert(*field, value.clone());
        }
    }

    /// The panel while frames run.
    pub(super) fn render_fields(
        &mut self,
        rush: RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let picked = self.canvas.picked_frames();
        let (target, values) = self.field_values(&picked);
        self.fill_fields(target, &values, window, cx);
        let panel = v_flex()
            .id("canvas-fields")
            .size_full()
            .overflow_y_scrollbar()
            .p_3()
            .gap_4();
        let wrong = |error: &String| {
            div()
                .type_size(TYPE_MICRO)
                .text_color(rush.danger)
                .child(error.clone())
        };
        if picked.is_empty() || (self.is_deck() && self.live.element().is_none()) {
            let shared = self.render_shared_styles(&rush, window, cx);
            return panel
                .children(shared)
                .children(self.fields.error.as_ref().map(wrong))
                .into_any_element();
        }
        let name = self.canvas.selection_label().unwrap_or_default();
        let mut panel = panel.child(
            section_heading(div())
                .text_color(rush.text)
                .truncate()
                .child(name),
        );
        let versions = &self.canvas_editor.versions_of_frame;
        if let [frame] = picked.as_slice()
            && versions.earlier_text(&frame.frame.path).is_some()
        {
            return panel
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child("Restore this version to change it."),
                )
                .into_any_element();
        }
        let colors = self
            .live
            .element()
            .and_then(|(path, _)| self.canvas.frames.get(&frame_key(self.canvas_frame(path)?)))
            .map(|content| match content {
                FrameContent::Ready { content, .. } => own_colors(content),
                _ => Vec::new(),
            })
            .unwrap_or_default();
        let mut values = values;
        let mut offers = Offers {
            colors,
            ..Offers::default()
        };
        if let Some((path, info)) = self.live.element() {
            let (path, info) = (path.to_owned(), info.clone());
            let classes = self.shared_classes(&path, &info);
            if let Some(frame) = self.canvas_frame(&path) {
                offers.named = named_colors(&self.tokens_of(frame));
            }
            for field in Field::ALL {
                let name = field.name(&info).map(str::to_owned);
                offers.chosen.extend(name.map(|name| (field, name)));
            }
            panel = panel.children(self.render_reach(&info, &classes, &rush, cx));
            if self.fields.reach == Reach::This {
                let styles = self.text_styles_of(&path);
                offers.text_style = self.render_text_styles(&info, &styles, &rush, cx);
            } else {
                values.retain(|field, _| !field.is_own());
            }
        }
        for rows in GROUPS {
            let is_text = rows[0] == [Field::Text];
            let mut rows: Vec<_> = rows
                .iter()
                .filter_map(|row| self.render_row(row, &values, &offers, &rush, window, cx))
                .collect();
            if is_text && let Some(style) = offers.text_style.take() {
                rows.insert(rows.len().min(1), style);
            }
            if !rows.is_empty() {
                panel = panel.child(v_flex().gap_2().children(rows));
            }
        }
        panel = panel.children(self.fields.error.as_ref().map(wrong));
        if picked.len() > 1 {
            panel = panel.child(self.render_arrange(picked.len() > 2, cx));
        }
        if self.live.element().is_none() && picked.len() == 1 {
            panel = panel.child(
                h_flex().child(
                    secondary_button("canvas-export")
                        .icon(IconName::Image)
                        .label("Export as PNG")
                        .disabled(self.export.is_running())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.export(Format::Picture, cx);
                        })),
                ),
            );
        }
        panel.into_any_element()
    }

    fn render_row(
        &self,
        row: &[Field],
        values: &HashMap<Field, String>,
        offers: &Offers,
        rush: &RushTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let fields: Vec<_> = row
            .iter()
            .filter(|field| values.contains_key(field))
            .copied()
            .collect();
        let label = match fields.as_slice() {
            [] => return None,
            [Field::X | Field::Y, ..] => "Position",
            [Field::Width | Field::Height, ..] => "Size",
            [field, ..] => match field {
                Field::Color => "Color",
                Field::FontSize => "Font size",
                field => field.label(),
            },
        };
        let controls: Vec<_> = fields
            .iter()
            .filter_map(|field| {
                let (_, control) = self.fields.controls.iter().find(|(of, _)| of == field)?;
                Some(render_control(
                    *field,
                    control,
                    &values[field],
                    offers,
                    rush,
                    window,
                    cx,
                ))
            })
            .collect();
        let controls = h_flex().gap_2().children(
            controls
                .into_iter()
                .map(|control| div().flex_1().min_w_0().child(control)),
        );
        Some(
            div()
                // Leaves what was written unsaid.
                .on_action(cx.listener(|this, _: &Escape, window, cx| {
                    this.fields.shown.clear();
                    this.focus_board(window, cx);
                    cx.notify();
                }))
                .child(panel_row(
                    label.to_owned(),
                    controls.into_any_element(),
                    rush,
                ))
                .into_any_element(),
        )
    }

    fn render_arrange(&self, spread: bool, cx: &mut Context<Self>) -> AnyElement {
        let button = |id: &'static str, icon, label: &'static str, how: Arrange| {
            action_icon(id, icon, label)
                .on_click(cx.listener(move |this, _, _, cx| this.arrange_frames(how, cx)))
        };
        h_flex()
            .flex_wrap()
            .gap_1()
            .child(button(
                "canvas-align-left",
                IconName::AlignStartVertical,
                "Align left",
                Arrange::Left,
            ))
            .child(button(
                "canvas-align-center",
                IconName::AlignCenterVertical,
                "Align centers",
                Arrange::Center,
            ))
            .child(button(
                "canvas-align-right",
                IconName::AlignEndVertical,
                "Align right",
                Arrange::Right,
            ))
            .child(button(
                "canvas-align-top",
                IconName::AlignStartHorizontal,
                "Align top",
                Arrange::Top,
            ))
            .child(button(
                "canvas-align-middle",
                IconName::AlignCenterHorizontal,
                "Align middles",
                Arrange::Middle,
            ))
            .child(button(
                "canvas-align-bottom",
                IconName::AlignEndHorizontal,
                "Align bottom",
                Arrange::Bottom,
            ))
            .children(spread.then(|| {
                button(
                    "canvas-spread-across",
                    IconName::AlignHorizontalDistributeCenter,
                    "Even gaps across",
                    Arrange::Across,
                )
            }))
            .children(spread.then(|| {
                button(
                    "canvas-spread-down",
                    IconName::AlignVerticalDistributeCenter,
                    "Even gaps down",
                    Arrange::Down,
                )
            }))
            .into_any_element()
    }
}

/// A row of the panel: what it is about, then its control.
pub(super) fn panel_row(label: String, control: AnyElement, rush: &RushTheme) -> AnyElement {
    h_flex()
        .items_start()
        .gap_2()
        .child(
            h_flex()
                .w(px(LABEL_WIDTH))
                .h(CONTROL_HEIGHT)
                .flex_shrink_0()
                .items_center()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(div().min_w_0().truncate().child(label)),
        )
        .child(div().flex_1().min_w_0().child(control))
        .into_any_element()
}

/// What there is to choose from beside a field.
#[derive(Default)]
struct Offers {
    /// The colors the frame is made of.
    colors: Vec<Hsla>,
    /// The colors the frames share, and which of them each field is.
    named: Vec<NamedColor>,
    chosen: HashMap<Field, String>,
    text_style: Option<AnyElement>,
}

/// The CSS a frame would be asked for, as declarations.
fn declarations(fields: &serde_json::Value) -> Vec<(String, Option<String>)> {
    let fields = fields.as_object().into_iter().flatten();
    fields
        .map(|(name, value)| (name.clone(), value.as_str().map(str::to_owned)))
        .collect()
}

fn render_control(
    field: Field,
    control: &Control,
    value: &str,
    offers: &Offers,
    rush: &RushTheme,
    window: &Window,
    cx: &mut Context<FilePage>,
) -> AnyElement {
    match control {
        Control::Line(state) => {
            let input = field_control(Input::new(state), rush).aria_label(field.label());
            let pair = matches!(field, Field::X | Field::Y | Field::Width | Field::Height);
            if pair {
                let short = match field {
                    Field::Width => "W",
                    Field::Height => "H",
                    field => field.label(),
                };
                input
                    .prefix(
                        div()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(short),
                    )
                    .into_any_element()
            } else {
                input.into_any_element()
            }
        }
        Control::Lines(state) => growing_field(Textarea::new(state), rush)
            .aria_label(field.label())
            .into_any_element(),
        Control::Color(state) => {
            let page = cx.entity().downgrade();
            let pick = Rc::new(move |value: String, cx: &mut App| {
                let _ = page.update(cx, |this, cx| {
                    // Also the color it shows already, as a color of its own.
                    this.fields.shown.remove(&field);
                    this.commit_field(field, value, cx);
                });
            });
            color_control(
                format!("canvas-color-{}", field.label()),
                field.label(),
                state,
                &offers.colors,
                &offers.named,
                offers.chosen.get(&field).map(String::as_str),
                rush,
                pick,
                window,
                cx,
            )
        }
        Control::Choice => {
            let options: Vec<_> = field
                .choices()
                .iter()
                .map(|(value, name)| (*value, *name))
                .collect();
            let page = cx.entity().downgrade();
            let chosen = options.iter().find(|(known, _)| *known == value);
            // More of them than the panel has room for side by side.
            if options.len() > 3 {
                let name = chosen.map_or("", |(_, name)| *name);
                let value = value.to_owned();
                return select_button(format!("canvas-field-{}", field.label()), name, rush)
                    .w_full()
                    .accessibility_label(field.label())
                    .dropdown_menu(move |menu, _, _| {
                        let menu = menu.min_w(px(160.0));
                        options.iter().fold(menu, |menu, (choice, name)| {
                            let (page, choice) = (page.clone(), *choice);
                            let item = MenuItem::new(*name).checked(choice == value);
                            menu.item(item.on_click(move |_, _, cx| {
                                let _ = page.update(cx, |this, cx| {
                                    this.commit_field(field, choice.to_owned(), cx);
                                });
                            }))
                        })
                    })
                    .into_any_element();
            }
            let selected = chosen.map_or("", |(known, _)| *known);
            segmented_control(
                format!("canvas-field-{}", field.label()),
                &options,
                selected,
                rush,
                move |choice, _, cx: &mut App| {
                    let _ = page.update(cx, |this, cx| {
                        this.commit_field(field, choice.to_owned(), cx);
                    });
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_component::Colorize as _;

    use super::*;
    use crate::models::canvas::board::Info;

    #[test]
    fn own_colors_extracts_valid_hex_colors_sorted_by_frequency() {
        let source = "<p style='color:#FFF;background:#112233'>#1 #abcd</p><b style='color:#fff'>";
        let colors: Vec<_> = own_colors(source).into_iter().map(color_text).collect();
        assert_eq!(colors, ["#ffffff", "#112233"]);
    }

    #[test]
    fn parsed_color_round_trips_exact_hex_and_handles_empty_fill() {
        for text in ["#0a1b2c", "#ff001080", "#777777", "#5b5bd6", "#ffffff"] {
            let color = parsed_color(text).unwrap();
            assert_eq!(color_text(color), text);
            assert_eq!(color.to_hex().to_ascii_lowercase(), text, "in the control");
        }
        for part in 0..=255 {
            let text = format!("#{part:02x}{:02x}{:02x}", 255 - part, part / 2);
            let color = parsed_color(&text).unwrap();
            assert_eq!(color.to_hex().to_ascii_lowercase(), text, "in the control");
        }
        assert_eq!(parsed_color(""), None);
        let row = Info {
            node: 0,
            chain: Vec::new(),
            tag: "p".into(),
            bounds: [0.0; 4],
            text: None,
            svg: false,
            way: None,
            sizable: false,
            style: std::collections::BTreeMap::new(),
            names: std::collections::BTreeMap::new(),
            classes: Vec::new(),
            part: None,
        };
        assert_eq!(Field::Fill.value(&row).as_deref(), Some(""));
    }
}
