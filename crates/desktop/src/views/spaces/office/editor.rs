//! Shared page editor state and property rendering used by both Office and Build's Office page
//! tabs (docs/features/office.md, The editor; docs/features/spaces.md, Workspace tabs).

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    Anchor, AnyElement, App, AppContext as _, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _,
    Styled, Subscription, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, Sizable as _, h_flex,
    input::{Input, InputEvent, InputState, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::space_office::{
    Focus, Page, PagePatch, PageProperties, SAVE_DELAY_MS, STATUSES, parse_ship_date, parse_tags,
    status_label,
};
use crate::theme::{
    RADIUS_PILL, RushTheme, TYPE_MICRO, TYPE_SECONDARY, field_control, ghost_button,
};

pub(crate) struct PageEditorState {
    pub editing: Option<String>,
    pub title: Entity<InputState>,
    pub block_inputs: HashMap<String, Entity<TextareaState>>,
    pub cell_inputs: HashMap<String, Entity<InputState>>,
    pub input_subs: HashMap<String, Subscription>,
    pub tags_input: Option<Entity<InputState>>,
    pub ship_input: Entity<InputState>,
    pub ship_error: Option<&'static str>,
    pub pending_focus: Option<Focus>,
    pub save_generation: u64,
}

impl PageEditorState {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Untitled"));
        let ship_input = cx.new(|cx| InputState::new(window, cx).placeholder("YYYY-MM-DD"));
        Self {
            editing: None,
            title,
            block_inputs: HashMap::new(),
            cell_inputs: HashMap::new(),
            input_subs: HashMap::new(),
            tags_input: None,
            ship_input,
            ship_error: None,
            pending_focus: None,
            save_generation: 0,
        }
    }
}

pub(crate) trait PageEditorHost: Sized + 'static {
    fn editor(&self) -> &PageEditorState;
    fn editor_mut(&mut self) -> &mut PageEditorState;
    fn editor_shown_page(&self, cx: &App) -> Option<Page>;
    fn editor_slash(&self, cx: &App) -> Option<(String, usize)>;
    fn editor_set_slash(&mut self, slash: Option<(String, usize)>, cx: &mut Context<Self>);
    fn editor_take_slash(&mut self, cx: &mut Context<Self>) -> Option<(String, usize)> {
        let open = self.editor_slash(cx);
        if open.is_some() {
            self.editor_set_slash(None, cx);
        }
        open
    }
    fn editor_edit_if_changed(
        &mut self,
        make: impl FnOnce(&Page) -> Option<PagePatch>,
        cx: &mut Context<Self>,
    );
    fn editor_flush(&mut self, cx: &mut Context<Self>);
}

pub(crate) fn wire_editor_subscriptions<V: PageEditorHost>(
    host: &V,
    window: &mut Window,
    cx: &mut Context<V>,
) -> [Subscription; 2] {
    let title = host.editor().title.clone();
    let ship_input = host.editor().ship_input.clone();
    let title_sub = cx.subscribe_in(&title, window, |this, input, event: &InputEvent, _, cx| {
        if matches!(event, InputEvent::Change) {
            let text = input.read(cx).value().replace('\n', " ");
            this.editor_edit_if_changed(
                |page| {
                    (page.summary.title != text).then(|| PagePatch {
                        title: Some(text.clone()),
                        ..Default::default()
                    })
                },
                cx,
            );
        }
    });
    let ship_sub = cx.subscribe_in(&ship_input, window, |this, _, event: &InputEvent, _, cx| {
        match event {
            InputEvent::PressEnter { .. } | InputEvent::Blur => commit_ship_date(this, cx),
            _ => {}
        }
    });
    [title_sub, ship_sub]
}

pub(crate) fn schedule_editor_save<V: PageEditorHost>(host: &mut V, cx: &mut Context<V>) {
    host.editor_mut().save_generation += 1;
    let generation = host.editor().save_generation;
    cx.spawn(async move |this, cx| {
        cx.background_executor()
            .timer(Duration::from_millis(SAVE_DELAY_MS))
            .await;
        let _ = this.update(cx, |view, cx| {
            if view.editor().save_generation == generation {
                view.editor_flush(cx);
            }
        });
    })
    .detach();
}

pub(crate) fn sync_editor<V: PageEditorHost>(
    host: &mut V,
    page: &Page,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let id = page.summary.id.clone();
    if host.editor().editing.as_deref() != Some(id.as_str()) {
        let open_slash = host.editor_slash(cx);
        let drop_slash =
            open_slash.is_some_and(|(block, _)| !page.blocks.iter().any(|b| b.id == block));
        if drop_slash {
            host.editor_set_slash(None, cx);
        }
        let ed = host.editor_mut();
        ed.editing = Some(id);
        ed.block_inputs.clear();
        ed.cell_inputs.clear();
        ed.input_subs.clear();
        ed.tags_input = None;
        ed.ship_error = None;
        let title_input = ed.title.clone();
        let ship_input = ed.ship_input.clone();
        let title = page.summary.title.clone();
        let ship = page.properties.ship_date.clone().unwrap_or_default();
        title_input.update(cx, |t, cx| t.set_value(title, window, cx));
        ship_input.update(cx, |t, cx| t.set_value(ship, window, cx));
        return;
    }
    let pairs = {
        let ed = host.editor();
        [
            (ed.title.clone(), page.summary.title.clone()),
            (
                ed.ship_input.clone(),
                page.properties.ship_date.clone().unwrap_or_default(),
            ),
        ]
    };
    for (input, value) in pairs {
        if !input.read(cx).focus_handle(cx).is_focused(window) && input.read(cx).value() != value {
            input.update(cx, |t, cx| t.set_value(value, window, cx));
        }
    }
}

pub(crate) fn commit_ship_date<V: PageEditorHost>(host: &mut V, cx: &mut Context<V>) {
    let text = host.editor().ship_input.read(cx).value().to_string();
    match parse_ship_date(&text) {
        Ok(date) => {
            host.editor_mut().ship_error = None;
            host.editor_edit_if_changed(
                |page| {
                    (page.properties.ship_date != date).then(|| {
                        let mut properties = page.properties.clone();
                        properties.ship_date = date.clone();
                        PagePatch {
                            properties: Some(properties),
                            ..Default::default()
                        }
                    })
                },
                cx,
            );
        }
        Err(err) => host.editor_mut().ship_error = Some(err),
    }
    cx.notify();
}

pub(crate) fn render_properties<V: PageEditorHost>(
    host: &mut V,
    props: &PageProperties,
    team: &[(String, String)],
    rush: RushTheme,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let view = cx.entity().downgrade();
    let set = move |change: Box<dyn Fn(&mut PageProperties)>| {
        let view = view.clone();
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            let _ = view.update(cx, |v, cx| {
                v.editor_edit_if_changed(
                    |page| {
                        let mut next = page.properties.clone();
                        change(&mut next);
                        (next != page.properties).then(|| PagePatch {
                            properties: Some(next),
                            ..Default::default()
                        })
                    },
                    cx,
                )
            });
        }
    };

    let status = props.status.clone();
    let status_value = match status.as_deref() {
        Some(s) => chip(status_label(s), status_tone(s, rush)),
        None => muted_inline("Empty", rush),
    };
    let status_set = set.clone();
    let status_menu = picker("office-status", status_value).dropdown_menu_with_anchor(
        Anchor::TopLeft,
        move |menu, _, _| {
            let mut menu = menu.min_w(px(180.0)).item(
                PopupMenuItem::new("Empty")
                    .checked(status.is_none())
                    .on_click(status_set(Box::new(|p| p.status = None))),
            );
            for (id, label) in STATUSES {
                menu = menu.item(
                    PopupMenuItem::new(label)
                        .checked(status.as_deref() == Some(id))
                        .on_click(status_set(Box::new(move |p| p.status = Some(id.to_owned())))),
                );
            }
            menu
        },
    );

    let bot_menu = |key: &'static str,
                    value: Option<String>,
                    apply: fn(&mut PageProperties, Option<String>)| {
        let label = value.as_ref().map(|v| {
            team.iter()
                .find(|(id, _)| id == v)
                .map_or(v.clone(), |(_, n)| n.clone())
        });
        let shown = match &label {
            Some(name) => h_flex()
                .gap_1p5()
                .child(
                    div()
                        .size(px(18.0))
                        .rounded(RADIUS_PILL)
                        .bg(rush.fill)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.0))
                        .text_color(rush.text_muted)
                        .child(name.chars().next().unwrap_or('?').to_uppercase().to_string()),
                )
                .child(div().text_color(rush.text).child(name.clone()))
                .into_any_element(),
            None => muted_inline("Empty", rush),
        };
        let mut items: Vec<(Option<String>, String)> = vec![(None, "Empty".to_owned())];
        items.extend(team.iter().map(|(id, n)| (Some(id.clone()), n.clone())));
        if let Some(v) = &value
            && !team.iter().any(|(id, _)| id == v)
        {
            items.push((Some(v.clone()), v.clone()));
        }
        let set = set.clone();
        picker(key, shown).dropdown_menu_with_anchor(Anchor::TopLeft, move |mut menu, _, _| {
            menu = menu.min_w(px(200.0));
            for (id, name) in items.clone() {
                let checked = id == value;
                menu = menu.item(
                    PopupMenuItem::new(name)
                        .checked(checked)
                        .on_click(set(Box::new(move |p| apply(p, id.clone())))),
                );
            }
            menu
        })
    };
    let owner = bot_menu("office-owner", props.owner.clone(), |p, v| p.owner = v);
    let reviewer = bot_menu("office-reviewer", props.reviewer.clone(), |p, v| p.reviewer = v);

    let tags = props.tags.clone().unwrap_or_default();
    let tags_value = match &host.editor().tags_input {
        Some(input) => div().w_full().child(field_control(Input::new(input))).into_any_element(),
        None => {
            let joined = tags.join(", ");
            h_flex()
                .id("office-tags")
                .min_h(px(28.0))
                .px_1p5()
                .gap_1()
                .flex_wrap()
                .rounded(px(6.0))
                .cursor_pointer()
                .hover(|s| s.bg(rush.fill))
                .on_click(cx.listener(move |this, _, window, cx| {
                    edit_tags(this, joined.clone(), window, cx);
                }))
                .when(tags.is_empty(), |this| this.child(muted_inline("Empty", rush)))
                .children(tags.iter().enumerate().map(|(i, t)| {
                    chip(
                        t,
                        if i == 0 {
                            (rush.accent_surface, rush.accent_text)
                        } else {
                            (rush.fill, rush.text_muted)
                        },
                    )
                }))
                .into_any_element()
        }
    };

    let ed = host.editor();
    let ship = v_flex()
        .child(
            div()
                .w(px(160.0))
                .child(Input::new(&ed.ship_input).small().appearance(false)),
        )
        .when_some(ed.ship_error, |this, e| {
            this.child(div().text_size(TYPE_MICRO).text_color(rush.danger).child(e))
        });
    let _ = window;

    div()
        .grid()
        .grid_cols(1)
        .mb(px(14.0))
        .gap_0p5()
        .text_size(TYPE_SECONDARY)
        .child(property_row(
            KitIcon::CircleDot,
            "Status",
            status_menu.into_any_element(),
            rush,
        ))
        .child(property_row(
            KitIcon::UserRound,
            "Owner",
            owner.into_any_element(),
            rush,
        ))
        .child(property_row(
            KitIcon::UserRoundCheck,
            "Reviewer",
            reviewer.into_any_element(),
            rush,
        ))
        .child(property_row(KitIcon::Tag, "Tags", tags_value, rush))
        .child(property_row(
            KitIcon::CalendarDays,
            "Ship date",
            ship.into_any_element(),
            rush,
        ))
        .into_any_element()
}

fn edit_tags<V: PageEditorHost>(
    host: &mut V,
    joined: String,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let input = cx.new(|cx| InputState::new(window, cx).placeholder("Release, Web app"));
    input.update(cx, |i, cx| {
        i.set_value(joined, window, cx);
        i.focus(window, cx);
    });
    let sub = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| {
        if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
            && this.editor().tags_input.is_some()
        {
            let tags = parse_tags(&input.read(cx).value());
            this.editor_mut().tags_input = None;
            this.editor_edit_if_changed(
                |page| {
                    let next = (!tags.is_empty()).then(|| tags.clone());
                    (page.properties.tags.clone().filter(|t| !t.is_empty()) != next).then(|| {
                        let mut properties = page.properties.clone();
                        properties.tags = next.clone();
                        PagePatch {
                            properties: Some(properties),
                            ..Default::default()
                        }
                    })
                },
                cx,
            );
            cx.notify();
        }
    });
    let ed = host.editor_mut();
    ed.input_subs.insert("tags".to_owned(), sub);
    ed.tags_input = Some(input);
    cx.notify();
}

fn status_tone(status: &str, rush: RushTheme) -> (gpui::Hsla, gpui::Hsla) {
    match status {
        "in_progress" => (rush.accent_surface, rush.accent_text),
        "in_review" => (rush.attention_surface, rush.attention),
        "done" => (rush.success_fill, rush.success),
        _ => (rush.fill, rush.text_muted),
    }
}

fn chip(text: &str, (bg, fg): (gpui::Hsla, gpui::Hsla)) -> AnyElement {
    div()
        .px_1p5()
        .py_0p5()
        .rounded(px(4.0))
        .bg(bg)
        .text_size(TYPE_MICRO)
        .text_color(fg)
        .child(text.to_owned())
        .into_any_element()
}

fn muted_inline(text: &'static str, rush: RushTheme) -> AnyElement {
    div()
        .text_color(rush.text_subtle)
        .child(text)
        .into_any_element()
}

fn picker(id: &'static str, value: AnyElement) -> gpui_component::button::Button {
    ghost_button(id).small().child(value)
}

fn property_row(
    icon: KitIcon,
    label: &'static str,
    value: AnyElement,
    rush: RushTheme,
) -> AnyElement {
    h_flex()
        .min_h(px(28.0))
        .child(
            h_flex()
                .w(px(140.0))
                .flex_shrink_0()
                .px_1p5()
                .gap_2()
                .text_color(rush.text_subtle)
                .child(Icon::new(icon).size(px(15.0)).text_color(rush.icon))
                .child(label),
        )
        .child(h_flex().flex_1().min_w_0().child(value))
        .into_any_element()
}
