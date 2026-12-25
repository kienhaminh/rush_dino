//! Menus. On a Mac they are the system's own: its glass, its keys and VoiceOver, and room past the
//! window's edge. Elsewhere, and where a test or a capture has to see them, the library draws them.

use std::panic::Location;
use std::rc::Rc;

use gpui::{
    Anchor, App, ClickEvent, Context, ElementId, Hsla, InteractiveElement, IntoElement,
    ParentElement, Pixels, RenderOnce, SharedString, Styled, Window, div, prelude::FluentBuilder,
};
use gpui_component::{
    Icon, IconNamed, h_flex,
    menu::{ContextMenuExt, PopupMenu, PopupMenuItem},
};

use super::{ActiveRushTheme as _, ICON_MD, TYPE_MICRO, ThemeButton, TypeScale as _, swatch};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub(super) use mac::picture;

type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type OnOpenChange = Rc<dyn Fn(&bool, &mut Window, &mut App)>;
type Build = Rc<dyn Fn(Menu, &mut Window, &mut App) -> Menu>;

/// From now on the menus are the system's own, where it has them. The app asks for it as it
/// starts; tests and captures do not, for a system menu holds them up until somebody answers it.
pub fn use_system_menus(cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.set_global(mac::System);
    #[cfg(not(target_os = "macos"))]
    let _ = cx;
}

/// One line that can be chosen.
#[derive(Clone)]
pub struct MenuItem {
    label: SharedString,
    icon: Option<SharedString>,
    swatch: Option<Hsla>,
    keys: &'static str,
    checked: bool,
    disabled: bool,
    destructive: bool,
    on_click: Option<OnClick>,
}

impl MenuItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            swatch: None,
            keys: "",
            checked: false,
            disabled: false,
            destructive: false,
            on_click: None,
        }
    }

    /// For the most common actions only. The items of one group have one each, or none do.
    pub fn icon(mut self, icon: impl IconNamed) -> Self {
        self.icon = Some(icon.path());
        self
    }

    /// A color of the user's work, where an icon would stand.
    pub fn swatch(mut self, color: Hsla) -> Self {
        self.swatch = Some(color);
        self
    }

    /// The keys that do the same, such as `⇧⌘N`. Not on a right-click menu of a Mac, which is a
    /// shortcut already.
    pub fn keys(mut self, keys: &'static str) -> Self {
        self.keys = keys;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// It destroys something: red where the app draws the menu. A Mac's menus have no color for it.
    pub fn destructive(mut self) -> Self {
        self.destructive = true;
        self
    }

    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(on_click));
        self
    }

    fn drawn(self) -> PopupMenuItem {
        let Self {
            label,
            icon,
            swatch: color,
            keys,
            checked,
            disabled,
            destructive,
            on_click,
        } = self;
        // The popup's own icon stands where check marks do, a step left of one drawn here.
        let plain = icon.is_none() && color.is_none() && keys.is_empty() && !destructive;
        let item = if plain {
            PopupMenuItem::new(label)
        } else {
            PopupMenuItem::element(move |_, cx| {
                let rush = *cx.rush_theme();
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .when(destructive, |line| line.text_color(rush.danger))
                    .children(icon.clone().map(|path| {
                        let color = if destructive { rush.danger } else { rush.icon };
                        Icon::empty().path(path).size(ICON_MD).text_color(color)
                    }))
                    .children(color.map(|color| swatch(color, &rush)))
                    .child(
                        div()
                            .debug_selector(|| format!("name-{label}"))
                            .flex_1()
                            .child(label.clone()),
                    )
                    .when(!keys.is_empty(), |line| {
                        line.child(
                            div()
                                .debug_selector(|| format!("keys-{keys}"))
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_subtle)
                                .child(keys),
                        )
                    })
            })
        };
        let item = item.checked(checked).disabled(disabled);
        match on_click {
            Some(on_click) => item.on_click(move |event, window, cx| on_click(event, window, cx)),
            None => item,
        }
    }
}

#[derive(Clone)]
enum Line {
    Separator,
    Heading(SharedString),
    Item(MenuItem),
    Menu(SharedString, Menu),
}

/// What a menu offers, whoever shows it.
#[derive(Clone, Default)]
pub struct Menu {
    lines: Vec<Line>,
    min_width: Option<Pixels>,
    scrolls_past: Option<Pixels>,
}

impl FluentBuilder for Menu {}

impl Menu {
    pub fn item(mut self, item: MenuItem) -> Self {
        self.lines.push(Line::Item(item));
        self
    }

    pub fn items(self, items: impl IntoIterator<Item = MenuItem>) -> Self {
        items.into_iter().fold(self, Self::item)
    }

    /// Between two groups. One that would come first or twice in a row is left out, and so is one
    /// that ends the menu.
    pub fn separator(mut self) -> Self {
        self.lines.push(Line::Separator);
        self
    }

    /// Names the group under it.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.lines.push(Line::Heading(label.into()));
        self
    }

    pub fn submenu(mut self, label: impl Into<SharedString>, menu: Menu) -> Self {
        self.lines.push(Line::Menu(label.into(), menu));
        self
    }

    /// The least a drawn menu is wide. The system measures its own.
    pub fn min_w(mut self, width: Pixels) -> Self {
        self.min_width = Some(width);
        self
    }

    /// A list as long as the user's work is: drawn, it scrolls past this height, and cannot have
    /// submenus. The system's scroll by themselves.
    pub fn scrolls_past(mut self, height: Pixels) -> Self {
        self.scrolls_past = Some(height);
        self
    }

    pub fn is_empty(&self) -> bool {
        !self
            .lines
            .iter()
            .any(|line| matches!(line, Line::Item(_) | Line::Menu(..)))
    }

    /// The lines without the separators that part nothing.
    fn tidy(self) -> impl Iterator<Item = Line> {
        let mut waiting = false;
        let mut begun = false;
        self.lines
            .into_iter()
            .flat_map(move |line| {
                if matches!(line, Line::Separator) {
                    waiting = begun;
                    return [None, None];
                }
                begun = true;
                let parted = std::mem::take(&mut waiting).then_some(Line::Separator);
                [parted, Some(line)]
            })
            .flatten()
    }

    fn draw(self, popup: PopupMenu, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
        let popup = popup
            .when_some(self.min_width, |popup, width| popup.min_w(width))
            .when_some(self.scrolls_past, |popup, height| {
                popup.max_h(height).scrollable(true)
            });
        self.tidy().fold(popup, |popup, line| match line {
            Line::Separator => popup.separator(),
            Line::Heading(label) => popup.label(label),
            Line::Item(item) => popup.item(item.drawn()),
            Line::Menu(label, menu) => {
                popup.submenu(label, window, cx, move |popup, window, cx| {
                    menu.clone().draw(popup, window, cx)
                })
            }
        })
    }
}

/// A button that opens a menu.
pub trait DropdownMenu: Sized {
    /// The menu opens under the button, from its leading edge.
    fn dropdown_menu(
        self,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> MenuButton {
        self.dropdown_menu_with_anchor(Anchor::TopLeft, build)
    }

    /// `TopRight` is for a button at the end of a row: the menu ends where the button does.
    fn dropdown_menu_with_anchor(
        self,
        anchor: Anchor,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> MenuButton;
}

impl DropdownMenu for ThemeButton {
    fn dropdown_menu_with_anchor(
        self,
        anchor: Anchor,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> MenuButton {
        MenuButton {
            button: self,
            anchor,
            build: Rc::new(build),
            on_open_change: None,
        }
    }
}

#[derive(IntoElement)]
pub struct MenuButton {
    button: ThemeButton,
    anchor: Anchor,
    build: Build,
    on_open_change: Option<OnOpenChange>,
}

impl MenuButton {
    /// Told as the menu opens and closes, with whether it is open now.
    pub fn on_open_change(
        mut self,
        on_open_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open_change = Some(Rc::new(on_open_change));
        self
    }
}

impl RenderOnce for MenuButton {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        #[cfg(target_os = "macos")]
        if _cx.has_global::<mac::System>() {
            return mac::button(self, _window, _cx);
        }
        let Self {
            button,
            anchor,
            build,
            on_open_change,
        } = self;
        gpui_component::menu::DropdownMenu::dropdown_menu_with_anchor(
            button,
            anchor,
            move |popup, window, cx| build(Menu::default(), window, cx).draw(popup, window, cx),
        )
        .when_some(on_open_change, |menu, told| {
            menu.on_open_change(move |open, window, cx| told(open, window, cx))
        })
        .into_any_element()
    }
}

/// Something with a menu of its own on right-click.
pub trait ContextMenu: InteractiveElement + ParentElement + Styled + IntoElement + 'static {
    #[track_caller]
    fn context_menu(
        self,
        build: impl Fn(Menu, &mut Window, &mut App) -> Menu + 'static,
    ) -> WithContextMenu<Self> {
        WithContextMenu {
            element: self,
            build: Rc::new(build),
            asked_from: Location::caller(),
        }
    }
}

impl<E: InteractiveElement + ParentElement + Styled + IntoElement + 'static> ContextMenu for E {}

#[derive(IntoElement)]
pub struct WithContextMenu<E: InteractiveElement + ParentElement + Styled + IntoElement + 'static> {
    element: E,
    build: Build,
    asked_from: &'static Location<'static>,
}

impl<E: InteractiveElement + ParentElement + Styled + IntoElement + 'static> RenderOnce
    for WithContextMenu<E>
{
    fn render(self, _: &mut Window, _cx: &mut App) -> impl IntoElement {
        let Self {
            mut element,
            build,
            asked_from,
        } = self;
        #[cfg(target_os = "macos")]
        if _cx.has_global::<mac::System>() {
            return mac::on_right_click(element, build).into_any_element();
        }
        element
            .interactivity()
            .element_id
            .get_or_insert(ElementId::CodeLocation(*asked_from));
        ContextMenuExt::context_menu(element, move |popup, window, cx| {
            build(Menu::default(), window, cx).draw(popup, window, cx)
        })
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(menu: Menu) -> Vec<String> {
        menu.tidy()
            .map(|line| match line {
                Line::Separator => "-".into(),
                Line::Heading(label) => format!("# {label}"),
                Line::Item(item) => item.label.to_string(),
                Line::Menu(label, _) => format!("{label} >"),
            })
            .collect()
    }

    // Failure case: a message with nothing to copy opens a menu that begins with a line, because
    // the group before the line is empty there.
    #[test]
    fn a_separator_stands_only_between_two_groups() {
        let menu = Menu::default()
            .separator()
            .item(MenuItem::new("Copy"))
            .separator()
            .separator()
            .label("Table")
            .item(MenuItem::new("Save"))
            .separator();
        assert_eq!(read(menu), ["Copy", "-", "# Table", "Save"]);
    }

    #[test]
    fn a_menu_with_nothing_to_choose_is_empty() {
        assert!(Menu::default().label("File Type").separator().is_empty());
        assert!(!Menu::default().item(MenuItem::new("Copy")).is_empty());
    }

    // Failure case: the keys follow each label, so they start at a different place on every line,
    // or an item with keys stands further in than its neighbour without them.
    #[cfg(feature = "visual-snapshot")]
    #[gpui::test]
    fn the_names_and_keys_of_a_menu_stand_in_columns(cx: &mut gpui::TestAppContext) {
        use gpui::px;
        use gpui_kit_assets::IconName as KitIcon;
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            let menu = PopupMenu::build(window, cx, |popup, window, cx| {
                Menu::default()
                    .min_w(px(200.0))
                    .item(MenuItem::new("Folder").icon(KitIcon::Folder).keys("⌘X"))
                    .item(MenuItem::new("Table").icon(KitIcon::Table))
                    .item(
                        MenuItem::new("Copy Files Here…")
                            .icon(KitIcon::Folder)
                            .keys("⌘O"),
                    )
                    .draw(popup, window, cx)
            });
            gpui_component::Root::new(menu, window, cx)
        });
        cx.run_until_parked();
        let [cut, copy] = ["keys-⌘X", "keys-⌘O"].map(|keys| cx.debug_bounds(keys).unwrap());
        assert_eq!(cut.right(), copy.right());
        assert!(cut.left() > px(140.0));
        let [folder, table] =
            ["name-Folder", "name-Table"].map(|name| cx.debug_bounds(name).unwrap());
        assert_eq!(folder.left(), table.left());
    }
}
