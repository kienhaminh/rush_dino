//! The design the frames share, in the panel: its colors, text styles and other values while
//! nothing is picked, and what a picked element can take from it.
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, Hsla, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    color_picker::{ColorPickerEvent, ColorPickerState},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenu, PopupMenuItem},
    v_flex,
};
use gpui_kit_assets::IconName;
use serde_json::json;

use super::fields::{panel_row, parsed_color};
use super::{FilePage, Panel, piece_id};
use crate::models::canvas::FrameKind;
use crate::models::canvas::board::{Field, Info};
use crate::models::canvas::shared::{self, Class, Sheet, Token, resolved, token_of};
use crate::models::spaces::file_name;
use crate::theme::TypeScale as _;
use crate::theme::{
    DISCLOSURE_INSET, RushTheme, TYPE_MICRO, action_icon, color_select, color_text, disclosure_row,
    field_control, secondary_button, section_heading, section_label, select_button,
    select_button_led, swatch,
};

const ASK_FOR_STYLES: &str = "Give the frames of this canvas one design: put their colors, fonts \
and sizes in a stylesheet as CSS variables, text styles and controls in it as classes, and parts \
that repeat, such as a nav bar, in a script as components. Link both from every frame, and keep \
how the frames look.";

/// What a text style shows of itself.
const TEXT_PROPERTIES: [(&str, &str); 4] = [
    ("Size", "font-size"),
    ("Weight", "font-weight"),
    ("Line", "line-height"),
    ("Color", "color"),
];
/// The menu of colors scrolls beyond this.
const MENU_HEIGHT: f32 = 320.0;

/// A value of a shared stylesheet that the panel has a control for.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Place {
    file: String,
    part: Part,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Part {
    Token(String),
    Class(String, &'static str),
}

impl Part {
    fn name(&self) -> String {
        match self {
            Self::Token(name) => format!("--{name}"),
            Self::Class(class, property) => format!(".{class} {property}"),
        }
    }
}

#[derive(Clone)]
enum Control {
    Line(Entity<InputState>),
    Color(Entity<ColorPickerState>),
}

/// The controls of the shared values, made when first shown.
#[derive(Default)]
pub(super) struct SharedFields {
    controls: HashMap<Place, Control>,
    /// What each was last given, so what the user wrote since is known.
    shown: HashMap<Place, String>,
    /// The text style that is open, with its file.
    open: Option<(String, String)>,
    _subscriptions: Vec<Subscription>,
}

/// A shared color, as a menu offers it.
#[derive(Clone)]
pub(super) struct NamedColor {
    name: String,
    color: Hsla,
}

type Pick = Rc<dyn Fn(String, &mut App)>;

/// The colors among shared values, those whose names say another one too.
pub(super) fn named_colors(tokens: &[Token]) -> Vec<NamedColor> {
    tokens
        .iter()
        .filter_map(|token| {
            let color = shared::color(resolved(&token.value, tokens))?;
            Some(NamedColor {
                name: token.name.clone(),
                color: parsed_color(&color)?,
            })
        })
        .collect()
}

/// Which element or elements a change goes to.
#[derive(Default, Clone, PartialEq, Eq)]
pub(super) enum Reach {
    #[default]
    This,
    /// Everything that wears the class.
    Class(String),
}

/// A number for a value that had a unit gets the same unit.
fn with_unit(written: &str, before: &str, property: Option<&str>) -> String {
    let written = written.trim();
    if written.parse::<f64>().is_err() || written == "0" {
        return written.to_owned();
    }
    let unit = before.trim_start_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '-'));
    let has_unit = unit.len() < before.len()
        && !unit.is_empty()
        && unit.chars().all(|c| c.is_ascii_alphabetic() || c == '%');
    match (has_unit, property) {
        (true, _) => format!("{written}{unit}"),
        (false, Some("font-size")) => format!("{written}px"),
        _ => written.to_owned(),
    }
}

/// A color control. With shared colors to choose from it offers them by name, and shows the name
/// while the color is one of them.
#[allow(clippy::too_many_arguments)]
pub(super) fn color_control(
    id: String,
    label: &str,
    state: &Entity<ColorPickerState>,
    own: &[Hsla],
    named: &[NamedColor],
    chosen: Option<&str>,
    rush: &RushTheme,
    pick: Pick,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let select = color_select(state, own.to_vec(), label.to_owned(), rush, window, cx);
    if named.is_empty() && chosen.is_none() {
        return select.into_any_element();
    }
    let menu = {
        let (named, rush) = (named.to_vec(), *rush);
        let chosen = chosen.map(str::to_owned);
        let custom = state.read(cx).value().map(color_text);
        move |menu: PopupMenu, _: &mut Window, _: &mut Context<PopupMenu>| {
            let menu = menu
                .min_w(px(180.0))
                .max_h(px(MENU_HEIGHT))
                .scrollable(true);
            let menu = named.iter().fold(menu, |menu, one| {
                let (color, name) = (one.color, SharedString::from(one.name.clone()));
                let value = format!("var(--{name})");
                let pick = pick.clone();
                let checked = chosen.as_deref() == Some(name.as_ref());
                menu.item(
                    PopupMenuItem::element(move |_, _| {
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(swatch(color, &rush))
                            .child(name.clone())
                    })
                    .checked(checked)
                    .on_click(move |_, _, cx| pick(value.clone(), cx)),
                )
            });
            let Some(custom) = custom.clone().filter(|_| chosen.is_some()) else {
                return menu;
            };
            let pick = pick.clone();
            menu.separator().item(
                PopupMenuItem::new("A color of its own")
                    .on_click(move |_, _, cx| pick(custom.clone(), cx)),
            )
        }
    };
    if let Some(name) = chosen {
        let color = named.iter().find(|one| one.name == name);
        let lead = color.map(|one| swatch(one.color, rush).into_any_element());
        return select_button_led(id, lead, name.to_owned(), rush)
            .w_full()
            .accessibility_label(format!("{label}: {name}"))
            .dropdown_menu(menu)
            .into_any_element();
    }
    h_flex()
        .gap_1()
        .child(div().flex_1().min_w_0().child(select))
        .child(action_icon(id, IconName::SwatchBook, "Shared colors").dropdown_menu(menu))
        .into_any_element()
}

impl FilePage {
    // ---- While nothing is picked ----

    fn shared_control(
        &mut self,
        place: &Place,
        color: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Control {
        let fields = &mut self.fields.shared;
        match fields.controls.get(place) {
            Some(control @ Control::Color(_)) if color => return control.clone(),
            Some(control @ Control::Line(_)) if !color => return control.clone(),
            _ => {}
        }
        fields.shown.remove(place);
        let at = place.clone();
        let (control, subscription) = if color {
            let state = cx.new(|cx| ColorPickerState::new(window, cx));
            let subscription = cx.subscribe(&state, move |this, _, event, cx| {
                let ColorPickerEvent::Change(color) = event;
                let written = color.map(color_text).unwrap_or_default();
                this.commit_shared_field(&at, written, cx);
            });
            (Control::Color(state), subscription)
        } else {
            let state = cx.new(|cx| InputState::new(window, cx));
            let subscription = cx.subscribe(&state, move |this, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let written = state.read(cx).value().to_string();
                    this.commit_shared_field(&at, written, cx);
                }
            });
            (Control::Line(state), subscription)
        };
        let fields = &mut self.fields.shared;
        fields._subscriptions.push(subscription);
        fields.controls.insert(place.clone(), control.clone());
        control
    }

    /// The control with the value the file has now, unless the user is writing in it.
    fn filled_control(
        &mut self,
        place: &Place,
        value: &str,
        color: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Control {
        let control = self.shared_control(place, color, window, cx);
        if self.fields.shared.shown.get(place).map(String::as_str) == Some(value) {
            return control;
        }
        match &control {
            Control::Line(state) => {
                if state.focus_handle(cx).is_focused(window)
                    && self.fields.shared.shown.contains_key(place)
                {
                    return control;
                }
                let value = SharedString::from(value.to_owned());
                state.update(cx, |state, cx| state.set_value(value, window, cx));
            }
            Control::Color(state) => {
                let color = parsed_color(value);
                state.update(cx, |state, cx| match color {
                    Some(color) => state.set_value(color, window, cx),
                    None => state.clear_value(window, cx),
                });
            }
        }
        let shown = &mut self.fields.shared.shown;
        shown.insert(place.clone(), value.to_owned());
        control
    }

    fn commit_shared_field(&mut self, place: &Place, written: String, cx: &mut Context<Self>) {
        let shown = self.fields.shared.shown.get(place);
        if shown == Some(&written) {
            return;
        }
        let before = shown.cloned().unwrap_or_default();
        let result = match &place.part {
            Part::Token(name) => {
                let value = with_unit(&written, &before, None);
                let change = |css: &str| shared::set_token(css, name, &value);
                self.change_shared(&place.file, &place.part.name(), change, cx)
            }
            Part::Class(class, property) => {
                let value = with_unit(&written, &before, Some(property));
                let changes = [((*property).to_owned(), (!value.is_empty()).then_some(value))];
                let change = |css: &str| shared::set_class(css, class, &changes);
                self.change_shared(&place.file, &place.part.name(), change, cx)
            }
        };
        match result {
            Ok(step) => {
                self.canvas_editor
                    .history
                    .record(step.into_iter().collect());
                self.fields.shared.shown.insert(place.clone(), written);
                self.fields.error = None;
            }
            Err(error) => {
                // The field shows again what the file holds.
                self.fields.shared.shown.remove(place);
                self.fields.error = Some(error);
            }
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn shared_row(
        &mut self,
        place: Place,
        label: &str,
        value: &str,
        tokens: &[Token],
        rush: &RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let color = shared::color(resolved(value, tokens));
        let is_color = color.is_some() || matches!(place.part, Part::Class(_, "color"));
        let shown = color.unwrap_or_else(|| if is_color { "" } else { value }.to_owned());
        let control = self.filled_control(&place, &shown, is_color, window, cx);
        let element = match control {
            Control::Line(state) => field_control(Input::new(&state))
                .aria_label(label.to_owned())
                .into_any_element(),
            Control::Color(state) => {
                let page = cx.entity().downgrade();
                let own = match &place.part {
                    Part::Token(name) => Some(name.clone()),
                    Part::Class(..) => None,
                };
                // A color is not named after itself.
                let mut named = named_colors(tokens);
                named.retain(|one| Some(&one.name) != own.as_ref());
                // Whoever names colors after others picks among them; a plain one is just picked.
                let chosen = token_of(value).map(str::to_owned);
                if chosen.is_none() && own.is_some() {
                    named.clear();
                }
                let id = format!("canvas-shared-{}-{}", place.file, place.part.name());
                let pick = Rc::new(move |value: String, cx: &mut App| {
                    let _ = page.update(cx, |this, cx| {
                        this.fields.shared.shown.remove(&place);
                        this.commit_shared_field(&place, value, cx);
                    });
                });
                color_control(
                    id,
                    label,
                    &state,
                    &[],
                    &named,
                    chosen.as_deref(),
                    rush,
                    pick,
                    window,
                    cx,
                )
            }
        };
        panel_row(label.to_owned(), element, rush)
    }

    /// The panel while nothing is picked: what the frames share, or how to begin.
    pub(super) fn render_shared_styles(
        &mut self,
        rush: &RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let sheets: Vec<(String, Sheet)> = self
            .shown_sheets()
            .into_iter()
            .map(|(path, sheet)| (path.to_owned(), sheet.clone()))
            .collect();
        let muted = |text: &'static str| {
            div()
                .type_size(TYPE_MICRO)
                .text_color(rush.text_muted)
                .child(text)
        };
        let heading = |text: &'static str| {
            section_heading(div())
                .text_color(rush.text)
                .child(text)
                .into_any_element()
        };
        if sheets.is_empty() {
            let mut out = vec![
                heading("Properties"),
                muted(if self.is_deck() {
                    "Pick something on the slide to change it."
                } else {
                    "Pick a frame to change it, or an element in it."
                })
                .into_any_element(),
            ];
            let placed = self.canvas.placed();
            if placed.iter().any(|one| one.frame.kind == FrameKind::Html) {
                out.push(self.render_no_styles(rush, cx));
            }
            return out;
        }
        let mut out = vec![heading("Shared styles")];
        out.push(
            muted(if self.is_deck() {
                "A change here shows on every slide that uses it."
            } else {
                "A change here shows in every frame that uses it."
            })
            .into_any_element(),
        );
        let tokens: Vec<Token> = sheets.iter().flat_map(|(_, s)| s.tokens.clone()).collect();
        for (ix, (file, sheet)) in sheets.iter().enumerate() {
            out.extend(self.render_sheet(ix, file, sheet, &tokens, rush, window, cx));
        }
        out
    }

    /// The frames share nothing: what that would bring, and a way to have it.
    fn render_no_styles(&self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap_2()
            .items_start()
            .child(section_label("Shared styles", rush))
            .child(
                div()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .child(self.said(
                        "With the colors and text styles of these frames in one file, a change \
                         to it shows in every frame.",
                    )),
            )
            .child(
                secondary_button("canvas-ask-styles")
                    .label("Ask the team to set it up")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.team.update(cx, |team, cx| {
                            team.suggest(ASK_FOR_STYLES.to_owned(), window, cx);
                        });
                        this.canvas_editor.panel = Panel::Team;
                        this.canvas_editor.open = Some(true);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_sheet(
        &mut self,
        ix: usize,
        file: &str,
        sheet: &Sheet,
        tokens: &[Token],
        rush: &RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let place = |part: Part| Place {
            file: file.to_owned(),
            part,
        };
        let (mut colors, mut others) = (Vec::new(), Vec::new());
        for token in &sheet.tokens {
            let at = place(Part::Token(token.name.clone()));
            let color = shared::color(resolved(&token.value, tokens)).is_some();
            let row = self.shared_row(at, &token.name, &token.value, tokens, rush, window, cx);
            if color { &mut colors } else { &mut others }.push(row);
        }
        let mut styles = Vec::new();
        for (at, class) in sheet.classes.iter().enumerate() {
            if class.is_text_style() {
                styles.push(self.render_text_style(at, file, class, tokens, rush, window, cx));
            }
        }
        let group = |name: &'static str, rows: Vec<AnyElement>| {
            (!rows.is_empty()).then(|| {
                v_flex()
                    .gap_2()
                    .child(section_label(name, rush))
                    .children(rows)
                    .into_any_element()
            })
        };
        let opened = file.to_owned();
        let head = h_flex()
            .justify_between()
            .items_center()
            .gap_2()
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text_muted)
                    .child(file_name(file).to_owned()),
            )
            .child(
                action_icon(
                    piece_id("canvas-open-sheet", ix),
                    IconName::ExternalLink,
                    "Open the file",
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let space = this.space_id.clone();
                    this.app_state
                        .update(cx, |state, cx| state.open_file(&space, &opened, cx));
                })),
            )
            .into_any_element();
        std::iter::once(head)
            .chain(group("Colors", colors))
            .chain(group("Text styles", styles))
            .chain(group("Other values", others))
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_text_style(
        &mut self,
        ix: usize,
        file: &str,
        class: &Class,
        tokens: &[Token],
        rush: &RushTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = (file.to_owned(), class.name.clone());
        let open = self.fields.shared.open.as_ref() == Some(&key);
        let said = |property| class.value(property);
        let summary = [said("font-size"), said("font-weight")]
            .into_iter()
            .flatten()
            .map(|value| resolved(&value, tokens).to_owned())
            .collect::<Vec<_>>()
            .join(", ");
        let rows: Vec<_> = if open {
            TEXT_PROPERTIES
                .into_iter()
                .map(|(label, property)| {
                    let place = Place {
                        file: file.to_owned(),
                        part: Part::Class(class.name.clone(), property),
                    };
                    let value = class.value(property).unwrap_or_default();
                    self.shared_row(place, label, &value, tokens, rush, window, cx)
                })
                .collect()
        } else {
            Vec::new()
        };
        v_flex()
            .gap_2()
            .child(
                disclosure_row(
                    format!("canvas-text-style-{file}-{ix}"),
                    class.name.clone(),
                    div().truncate().child(summary),
                    open,
                    rush,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.fields.shared.open = (!open).then(|| key.clone());
                    cx.notify();
                })),
            )
            .when(open, |this| {
                this.child(v_flex().gap_2().pl(DISCLOSURE_INSET).children(rows))
            })
            .into_any_element()
    }

    // ---- While an element is picked ----

    /// Which elements a change goes to: the picked one, or all that wear one of its shared
    /// classes.
    pub(super) fn render_reach(
        &self,
        info: &Info,
        classes: &[String],
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        // The component it is in, or else the script that draws it.
        let script = self.canvas_editor.shared.script_of(info.node);
        let part = script.map(|(file, _)| match &info.part {
            Some(part) => format!("A part of {part}, so every {part} changes with it."),
            None => format!("{} draws it, wherever it shows.", file_name(file)),
        });
        if classes.is_empty() && part.is_none() {
            return None;
        }
        let every = |class: &str| format!("Every .{class}");
        let one = if part.is_some() {
            "This part"
        } else {
            "This one"
        };
        let chosen = self.fields.reach.clone();
        let label = match &chosen {
            Reach::This => one.to_owned(),
            Reach::Class(class) => every(class),
        };
        let said = match (&chosen, &part) {
            (Reach::Class(_), _) => {
                Some("Changes the shared style, so every frame shows it.".into())
            }
            (Reach::This, Some(part)) => Some(part.clone()),
            _ => None,
        };
        let page = cx.entity().downgrade();
        let options: Vec<_> = std::iter::once((one.to_owned(), Reach::This))
            .chain(
                classes
                    .iter()
                    .map(|class| (every(class), Reach::Class(class.clone()))),
            )
            .collect();
        let choice = select_button("canvas-reach", label, rush)
            .w_full()
            .accessibility_label("What changes")
            .dropdown_menu(move |menu, _, _| {
                options
                    .iter()
                    .fold(menu.min_w(px(160.0)), |menu, (name, reach)| {
                        let (page, reach) = (page.clone(), reach.clone());
                        let checked = reach == chosen;
                        menu.item(PopupMenuItem::new(name.clone()).checked(checked).on_click(
                            move |_, _, cx| {
                                let _ = page.update(cx, |this, cx| {
                                    this.fields.reach = reach.clone();
                                    this.fields.error = None;
                                    cx.notify();
                                });
                            },
                        ))
                    })
            });
        Some(
            v_flex()
                .gap_2()
                .when(!classes.is_empty(), |this| {
                    this.child(panel_row(
                        "Change".to_owned(),
                        choice.into_any_element(),
                        rush,
                    ))
                })
                .children(said.map(|said: String| {
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(said)
                }))
                .into_any_element(),
        )
    }

    /// The text styles the picked text can wear.
    pub(super) fn render_text_styles(
        &self,
        info: &Info,
        styles: &[Class],
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if styles.is_empty() || info.svg || Field::FontSize.value(info).is_none() {
            return None;
        }
        let worn = styles
            .iter()
            .rev()
            .find(|style| info.classes.contains(&style.name))
            .map(|style| style.name.clone());
        let page = cx.entity().downgrade();
        let names: Vec<_> = styles.iter().map(|style| style.name.clone()).collect();
        let label = worn.clone().unwrap_or_else(|| "None".to_owned());
        let choice = select_button("canvas-text-style", label, rush)
            .w_full()
            .accessibility_label("Text style")
            .dropdown_menu(move |menu, _, _| {
                let menu = menu
                    .min_w(px(160.0))
                    .max_h(px(MENU_HEIGHT))
                    .scrollable(true);
                let none = std::iter::once(None);
                none.chain(names.iter().cloned().map(Some))
                    .fold(menu, |menu, name| {
                        let page = page.clone();
                        let shown = name.clone().unwrap_or_else(|| "None".to_owned());
                        menu.item(PopupMenuItem::new(shown).checked(name == worn).on_click(
                            move |_, _, cx| {
                                let _ = page.update(cx, |this, cx| {
                                    this.wear_text_style(name.as_deref(), cx);
                                });
                            },
                        ))
                    })
            });
        Some(panel_row(
            "Style".to_owned(),
            choice.into_any_element(),
            rush,
        ))
    }

    /// Has the frame give the picked text another style, which then tells what changed.
    pub(super) fn wear_text_style(&mut self, name: Option<&str>, cx: &mut Context<Self>) {
        let Some((path, info)) = self.live.element() else {
            return;
        };
        let (path, node) = (path.to_owned(), info.node);
        let styles = self.text_styles_of(&path);
        let mut clear: Vec<&str> = Vec::new();
        for (property, _) in styles
            .iter()
            .filter(|style| Some(style.name.as_str()) == name)
            .flat_map(|style| &style.style)
        {
            match property.as_str() {
                "font" => clear.extend(["font-size", "font-weight", "line-height", "font-family"]),
                property => clear.push(property),
            }
        }
        let among: Vec<_> = styles.iter().map(|style| style.name.as_str()).collect();
        let wear = json!({ "style": name, "among": among, "clear": clear });
        self.live
            .tell("set", &json!({ "path": path, "node": node, "wear": wear }));
        cx.notify();
    }

    pub(super) fn text_styles_of(&self, frame: &str) -> Vec<Class> {
        let Some(frame) = self.canvas_frame(frame) else {
            return Vec::new();
        };
        let mut styles: Vec<Class> = Vec::new();
        for class in self.sheets_of(frame).iter().flat_map(|(_, s)| &s.classes) {
            if class.is_text_style() && !styles.iter().any(|one| one.name == class.name) {
                styles.push(class.clone());
            }
        }
        styles
    }

    /// The picked element's classes that a shared stylesheet says something of.
    pub(super) fn shared_classes(&self, frame: &str, info: &Info) -> Vec<String> {
        let Some(frame) = self.canvas_frame(frame) else {
            return Vec::new();
        };
        let sheets = self.sheets_of(frame);
        info.classes
            .iter()
            .filter(|name| sheets.iter().any(|(_, sheet)| sheet.class(name).is_some()))
            .cloned()
            .collect()
    }
}

#[cfg(feature = "visual-snapshot")]
impl FilePage {
    /// Fills a field of the shared styles, as leaving it does: `--accent`, or `.title font-size`.
    pub(in super::super) fn commit_shared_named(
        &mut self,
        name: &str,
        written: &str,
        cx: &mut Context<Self>,
    ) {
        let place = self.shown_sheets().iter().find_map(|(file, sheet)| {
            let part = match name.split_once(' ') {
                Some((class, property)) => {
                    let known = TEXT_PROPERTIES.iter().find(|(_, one)| *one == property)?;
                    let class = sheet.class(class.strip_prefix('.')?)?;
                    Part::Class(class.name.clone(), known.1)
                }
                None => {
                    let token = name.strip_prefix("--")?;
                    sheet.tokens.iter().find(|one| one.name == token)?;
                    Part::Token(token.to_owned())
                }
            };
            Some(Place {
                file: (*file).to_owned(),
                part,
            })
        });
        let place = place.expect("a shared value");
        self.commit_shared_field(&place, written.to_owned(), cx);
        // Nobody wrote in the field itself, so it has yet to show this.
        self.fields.shared.shown.remove(&place);
    }

    /// Has changes go to everything that wears `class`, or to the picked element alone.
    #[cfg(test)]
    pub(in super::super) fn reach_for(&mut self, class: Option<&str>) {
        self.fields.reach = match class {
            Some(class) => Reach::Class(class.to_owned()),
            None => Reach::This,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_keeps_the_unit_the_value_had() {
        let write = |written, before| with_unit(written, before, None);
        assert_eq!(write("8", "12px"), "8px");
        assert_eq!(write(" 1.5 ", "1.25rem"), "1.5rem");
        assert_eq!(write("0", "12px"), "0");
        assert_eq!(write("600", "700"), "600");
        assert_eq!(write("2em", "12px"), "2em");
        assert_eq!(write("3", "0 1px 2px #000"), "3");
        assert_eq!(with_unit("20", "var(--size)", Some("font-size")), "20px");
    }

    #[test]
    fn shared_colors_are_offered_by_name() {
        let sheet = Sheet::read(
            ":root { --ink: #111827; --text: var(--ink); --gap: 8px; --odd: oklch(0.6 0.2 20) }",
        );
        let names: Vec<_> = named_colors(&sheet.tokens)
            .into_iter()
            .map(|one| (one.name, color_text(one.color)))
            .collect();
        assert_eq!(
            names,
            [
                ("ink".to_owned(), "#111827".to_owned()),
                ("text".to_owned(), "#111827".to_owned())
            ]
        );
    }
}
