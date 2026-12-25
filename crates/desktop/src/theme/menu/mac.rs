//! The system's menus. AppKit follows the mouse and the keys in one before it gives back control,
//! so a menu opens on a turn of the run loop where gpui is not at work, and the app goes on
//! drawing meanwhile.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    Anchor, AnyElement, App, AssetSource, Bounds, ClickEvent, Element, ElementId, Global,
    GlobalElementId, Hsla, InspectorElementId, InteractiveElement, IntoElement, LayoutId,
    MouseButton, MouseDownEvent, MouseUpEvent, ParentElement, Pixels, PlatformInput, Point, Styled,
    Window, point, px,
};
use gpui_component::{Disableable as _, Selectable as _};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyObject, NSObject};
use objc2::{
    AnyThread as _, ClassType as _, DefinedClass as _, MainThreadMarker, MainThreadOnly,
    define_class, msg_send, sel,
};
use objc2_app_kit::{
    NSAppearanceCustomization as _, NSControlStateValueOn, NSEventModifierFlags, NSImage, NSMenu,
    NSMenuItem, NSWindow,
};
use objc2_foundation::{NSData, NSObjectNSDelayedPerforming as _, NSPoint, NSSize, NSString};

use super::{Build, Line, Menu, MenuButton, MenuItem, OnClick};
use crate::theme::{ActiveRushTheme as _, ICON_MD, color_text};

/// The app's menus are the system's.
pub(super) struct System;

impl Global for System {}

/// Between a button and the menu under it.
const DROP: Pixels = px(6.0);

/// Where a menu opens, in the window: a point its top touches, with its start or its end.
#[derive(Clone, Copy)]
struct Spot {
    at: Point<Pixels>,
    ends_there: bool,
    /// At least as wide as the field it belongs to.
    min_width: Pixels,
}

type Chosen = Box<dyn FnOnce(Option<OnClick>)>;

struct Ivars {
    window: Retained<NSWindow>,
    spot: Spot,
    dark: bool,
    /// Whether the keys that do the same are named. Not on a right-click: that is a shortcut too.
    names_keys: bool,
    icons: Arc<dyn AssetSource>,
    menu: Cell<Option<Menu>>,
    /// What the items do, by their tags.
    acts: RefCell<Vec<Option<OnClick>>>,
    chosen: Cell<Option<usize>>,
    done: Cell<Option<Chosen>>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RushDinoMenuTarget"]
    #[ivars = Ivars]
    struct Target;

    impl Target {
        #[unsafe(method(open:))]
        fn open(&self, _nothing: Option<&AnyObject>) {
            let Some(menu) = self.ivars().menu.take() else {
                return;
            };
            self.show(menu);
            let act = self
                .ivars()
                .chosen
                .take()
                .and_then(|tag| self.ivars().acts.borrow_mut().get_mut(tag)?.take());
            if let Some(done) = self.ivars().done.take() {
                done(act);
            }
        }

        #[unsafe(method(chosen:))]
        fn chosen(&self, item: &NSMenuItem) {
            self.ivars().chosen.set(usize::try_from(item.tag()).ok());
        }
    }
);

impl Target {
    /// Returns once the menu is gone.
    fn show(&self, menu: Menu) {
        let Some(view) = self.ivars().window.contentView() else {
            return;
        };
        let spot = self.ivars().spot;
        let menu = self.build(menu);
        menu.setMinimumWidth(f64::from(spot.min_width));
        // The app can be dark while the system is light.
        menu.setAppearance(crate::web_page::appearance(self.ivars().dark).as_deref());
        let left = f64::from(spot.at.x);
        let left = if spot.ends_there {
            left - menu.size().width
        } else {
            left
        };
        // AppKit counts from the bottom.
        let top = view.bounds().size.height - f64::from(spot.at.y);
        menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(left, top), Some(&view));
    }

    fn build(&self, menu: Menu) -> Retained<NSMenu> {
        let mtm = self.mtm();
        let native = NSMenu::new(mtm);
        // An item is off when the app says so, not when nothing answers to it.
        native.setAutoenablesItems(false);
        for line in menu.tidy() {
            match line {
                Line::Separator => native.addItem(&NSMenuItem::separatorItem(mtm)),
                Line::Heading(label) => native.addItem(&heading(&label, mtm)),
                Line::Item(item) => native.addItem(&self.item(item)),
                Line::Menu(label, menu) => {
                    let item = NSMenuItem::new(mtm);
                    item.setTitle(&NSString::from_str(&label));
                    item.setSubmenu(Some(&self.build(menu)));
                    native.addItem(&item);
                }
            }
        }
        native
    }

    fn item(&self, item: MenuItem) -> Retained<NSMenuItem> {
        let native = NSMenuItem::new(self.mtm());
        native.setTitle(&NSString::from_str(&item.label));
        native.setEnabled(!item.disabled);
        if item.checked {
            native.setState(NSControlStateValueOn);
        }
        let keys = key_equivalent(item.keys).filter(|_| self.ivars().names_keys);
        if let Some((key, held)) = keys {
            native.setKeyEquivalent(&NSString::from_str(&key));
            native.setKeyEquivalentModifierMask(held);
        }
        let image = match item.swatch {
            Some(color) => picture(swatch(color).as_bytes(), false),
            None => item.icon.and_then(|path| {
                let bytes = self.ivars().icons.load(&path).ok().flatten()?;
                picture(&bytes, true)
            }),
        };
        native.setImage(image.as_deref());
        let mut acts = self.ivars().acts.borrow_mut();
        native.setTag(isize::try_from(acts.len()).unwrap_or(-1));
        acts.push(item.on_click);
        // SAFETY: the target outlives the menu, which goes before `open:` returns, and `chosen:`
        // is this class's own and takes the menu item.
        unsafe {
            native.setTarget(Some(self));
            native.setAction(Some(sel!(chosen:)));
        }
        native
    }
}

/// macOS has a look of its own for these since version 14.
fn heading(label: &str, mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let title = NSString::from_str(label);
    if NSMenuItem::class()
        .metaclass()
        .responds_to(sel!(sectionHeaderWithTitle:))
    {
        return NSMenuItem::sectionHeaderWithTitle(&title, mtm);
    }
    let item = NSMenuItem::new(mtm);
    item.setTitle(&title);
    item.setEnabled(false);
    item
}

/// An SVG or a bitmap, as large as an icon. A template takes the color of the text beside it.
fn picture(bytes: &[u8], template: bool) -> Option<Retained<NSImage>> {
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))?;
    let side = f64::from(ICON_MD);
    image.setSize(NSSize::new(side, side));
    image.setTemplate(template);
    Some(image)
}

fn swatch(color: Hsla) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\"><rect x=\"1.5\" y=\"1.5\" \
         width=\"13\" height=\"13\" rx=\"4\" fill=\"{}\" stroke=\"#808080\" \
         stroke-opacity=\"0.5\"/></svg>",
        color_text(color)
    )
}

/// `⇧⌘N` as AppKit wants it: the key, and what is held with it.
fn key_equivalent(keys: &str) -> Option<(String, NSEventModifierFlags)> {
    let mut held = NSEventModifierFlags::empty();
    let mut key = String::new();
    for sign in keys.chars() {
        match sign {
            '⌘' => held |= NSEventModifierFlags::Command,
            '⇧' => held |= NSEventModifierFlags::Shift,
            '⌥' => held |= NSEventModifierFlags::Option,
            '⌃' => held |= NSEventModifierFlags::Control,
            '⌫' => key.push('\u{8}'),
            '↩' => key.push('\r'),
            _ => key.extend(sign.to_lowercase()),
        }
    }
    (!key.is_empty()).then_some((key, held))
}

/// Opens `menu` once gpui is done with the press that asked for it. `closed` comes before what
/// was chosen happens.
fn open(
    menu: Menu,
    spot: Spot,
    pressed: MouseButton,
    window: &mut Window,
    cx: &mut App,
    closed: impl FnOnce(&mut Window, &mut App) + 'static,
) -> bool {
    let Some(native) = crate::glass::native_window(window).filter(|_| !menu.is_empty()) else {
        return false;
    };
    let app = cx.to_async();
    let handle = window.window_handle();
    let done: Chosen = Box::new(move |act| {
        app.update(|cx| {
            // The window can be gone: a key that closes it also closes the menu.
            let _ = handle.update(cx, |_, window, cx| {
                release(pressed, window, cx);
                closed(window, cx);
                if let Some(act) = act {
                    act(&ClickEvent::default(), window, cx);
                }
                window.refresh();
            });
        });
    });
    let mtm = native.mtm();
    let target: Allocated<Target> = Target::alloc(mtm);
    let target = target.set_ivars(Ivars {
        window: native,
        spot,
        dark: cx.rush_theme().is_dark,
        names_keys: pressed == MouseButton::Left,
        icons: cx.asset_source().clone(),
        menu: Cell::new(Some(menu)),
        acts: RefCell::default(),
        chosen: Cell::default(),
        done: Cell::new(Some(done)),
    });
    // SAFETY: NSObject's init takes nothing and gives the object back.
    let target: Retained<Target> = unsafe { msg_send![super(target), init] };
    // SAFETY: `open:` is this class's own and takes nothing. The run loop keeps the target until
    // then.
    unsafe { target.performSelector_withObject_afterDelay(sel!(open:), None, 0.0) };
    true
}

/// The menu took the end of the press: without one, what was pressed stays down.
fn release(button: MouseButton, window: &mut Window, cx: &mut App) {
    let nowhere = point(px(-1000.0), px(-1000.0));
    window.dispatch_event(
        PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: nowhere,
            modifiers: window.modifiers(),
            click_count: 1,
        }),
        cx,
    );
}

/// The button with its menu. Like the system's own, it opens as the mouse goes down, so that one
/// press can also choose.
pub(super) fn button(menu: MenuButton, window: &mut Window, cx: &mut App) -> AnyElement {
    let MenuButton {
        mut button,
        anchor,
        build,
        on_open_change,
    } = menu;
    let id = button.interactivity().element_id.clone();
    let id = ElementId::Name(format!("menu-button:{id:?}").into());
    let is_open = window.use_keyed_state(id, cx, |_, _| false);
    let place = Rc::new(Cell::new(Bounds::default()));
    let show = Rc::new({
        let (is_open, place) = (is_open.clone(), place.clone());
        move |window: &mut Window, cx: &mut App| {
            if *is_open.read(cx) {
                return;
            }
            let menu = build(Menu::default(), window, cx);
            let place = place.get();
            let ends_there = matches!(anchor, Anchor::TopRight | Anchor::BottomRight);
            let spot = Spot {
                at: point(
                    if ends_there {
                        place.right()
                    } else {
                        place.left()
                    },
                    place.bottom() + DROP,
                ),
                ends_there,
                min_width: place.size.width,
            };
            let turn = {
                let (is_open, told) = (is_open.clone(), on_open_change.clone());
                move |now: bool, window: &mut Window, cx: &mut App| {
                    is_open.update(cx, |open, cx| {
                        *open = now;
                        cx.notify();
                    });
                    if let Some(told) = &told {
                        told(&now, window, cx);
                    }
                }
            };
            let close = turn.clone();
            if open(
                menu,
                spot,
                MouseButton::Left,
                window,
                cx,
                move |window, cx| close(false, window, cx),
            ) {
                turn(true, window, cx);
            }
        }
    });
    let by_keys = show.clone();
    let off = button.is_disabled();
    let button = button
        .open(*is_open.read(cx))
        .disabled(off)
        .capture_any_mouse_down(move |event: &MouseDownEvent, window, cx| {
            if event.button == MouseButton::Left && !off {
                show(window, cx);
            }
        })
        .on_click(move |event, window, cx| {
            if !matches!(event, ClickEvent::Mouse(_)) {
                by_keys(window, cx);
            }
        });
    Placed {
        child: button.into_any_element(),
        place,
    }
    .into_any_element()
}

/// `element`, with a menu where it is pressed with the right button.
pub(super) fn on_right_click<E>(element: E, build: Build) -> impl IntoElement
where
    E: InteractiveElement + ParentElement + Styled + IntoElement + 'static,
{
    element.on_mouse_down(MouseButton::Right, move |event, window, cx| {
        // The innermost thing under the pointer answers.
        cx.stop_propagation();
        let (build, at) = (build.clone(), event.position);
        // What listens for the same press may pick what the menu is about.
        window.defer(cx, move |window, cx| {
            let menu = build(Menu::default(), window, cx);
            let spot = Spot {
                at,
                ends_there: false,
                min_width: px(0.0),
            };
            open(menu, spot, MouseButton::Right, window, cx, |_, _| {});
        });
    })
}

/// Keeps where its child came to stand, and is otherwise not there.
struct Placed {
    child: AnyElement,
    place: Rc<Cell<Bounds<Pixels>>>,
}

impl Element for Placed {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.place.set(bounds);
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Failure case: `⇧⌘N` reaches AppKit as four letters, and the menu names no keys at all.
    #[test]
    fn keys_reach_appkit_as_a_key_and_what_is_held() {
        let command = NSEventModifierFlags::Command;
        let shift = NSEventModifierFlags::Shift;
        assert_eq!(key_equivalent("⇧⌘N"), Some(("n".into(), shift | command)));
        assert_eq!(key_equivalent("⌘/"), Some(("/".into(), command)));
        assert_eq!(
            key_equivalent("⌫"),
            Some(("\u{8}".into(), NSEventModifierFlags::empty()))
        );
        assert_eq!(key_equivalent(""), None);
    }

    #[test]
    fn a_color_is_a_picture_appkit_can_read() {
        let color = gpui::rgb(0x4f46e5).into();
        assert!(picture(swatch(color).as_bytes(), false).is_some());
    }
}
