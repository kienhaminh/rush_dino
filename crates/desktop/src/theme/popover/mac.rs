//! The popover's window. AppKit may call gpui back in the middle of showing or hiding one, so
//! those calls are made in a spawned task, between two updates.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Once;
use std::time::{Duration, Instant};

use gpui::{
    Anchor, AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity,
    FocusHandle, Global, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Render,
    Size, Styled as _, Subscription, WeakEntity, Window, WindowBackgroundAppearance, WindowBounds,
    WindowId, WindowKind, WindowOptions, canvas, div, point, px, size,
};
use gpui_component::{Root, Selectable as _};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::sel;
use objc2_app_kit::{NSWindow, NSWindowCollectionBehavior, NSWindowOrderingMode};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::{Content, OnOpenChange, Settled};
use crate::app_menu::CloseWindow;
use crate::glass::{Glass, native_window};
use crate::theme::placed::placed;
use crate::theme::{ActiveRushTheme as _, RADIUS_SHEET, TYPE_BODY, TypeScale as _};
use crate::vibrancy::{self, Backdrop};

/// Between the popover and its button, and between it and the edges of the display.
const GAP: f64 = 6.0;
const EDGE: f64 = 8.0;
/// A press of the button this soon after the popover closed is the press that closed it.
const SAME_PRESS: Duration = Duration::from_millis(250);
/// What the window is before its content has been measured.
const FIRST_SIZE: Size<Pixels> = size(px(320.0), px(240.0));

/// The popovers that are open, each with the window it belongs to.
#[derive(Default)]
struct Pages(HashMap<WindowId, AnyWindowHandle>);

impl Global for Pages {}

pub(super) fn page_of(window: AnyWindowHandle, cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<Pages>()?
        .0
        .get(&window.window_id())
        .copied()
}

/// As the main window has it: not on an older macOS, in full screen, or while the system reduces
/// transparency.
pub(super) fn has_glass(cx: &App) -> bool {
    vibrancy::current(cx) == Backdrop::Glass && Glass::offered().is_some()
}

/// A popover takes the keys while its page stays the app's main window, as with AppKit's own.
/// gpui lets its panels be the main window, and the page behind one then turns inactive: its
/// window buttons go grey, and gpui no longer finds it as the active window.
fn never_main() {
    extern "C-unwind" fn no(_: &AnyObject, _: Sel) -> Bool {
        Bool::NO
    }
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let method = AnyClass::get(c"GPUIPanel")
            .and_then(|panel| panel.instance_method(sel!(canBecomeMainWindow)));
        let Some(method) = method else {
            return log::warn!("gpui's panels have changed: a popover can take over from its page");
        };
        // SAFETY: the method takes nothing and answers a BOOL, as `no` does.
        unsafe {
            method.set_implementation(std::mem::transmute::<
                extern "C-unwind" fn(&AnyObject, Sel) -> Bool,
                Imp,
            >(no));
        }
    });
}

/// What the button remembers from one frame to the next.
#[derive(Default)]
struct Shown {
    sheet: Option<(AnyWindowHandle, Entity<Sheet>)>,
    closed_at: Option<Instant>,
}

pub(super) fn popover(popover: Settled, window: &mut Window, cx: &mut App) -> AnyElement {
    let Settled {
        id,
        button,
        anchor,
        open,
        told,
        content,
    } = popover;
    let shown = window.use_keyed_state(id, cx, |_, cx| {
        // The page went on without the button: its popover has nothing to stand by.
        cx.on_release(|shown: &mut Shown, cx| shown.take_away(cx))
            .detach();
        Shown::default()
    });
    let place = Rc::new(Cell::new(Bounds::default()));
    if let Some((_, sheet)) = &shown.read(cx).sheet {
        let (sheet, content, place) = (sheet.clone(), content.clone(), place.clone());
        sheet.update(cx, |sheet, cx| {
            sheet.content = content;
            sheet.button = place;
            cx.notify();
        });
    }
    if open != shown.read(cx).sheet.is_some() {
        let ask = Ask {
            shown: shown.downgrade(),
            anchor,
            place: place.clone(),
            content: content.clone(),
            told: told.clone(),
        };
        window.defer(cx, move |window, cx| {
            if open {
                ask.show(false, window, cx);
            } else if let Some(shown) = ask.shown.upgrade() {
                shown.update(cx, |shown, cx| shown.take_away(cx));
            }
        });
    }
    let ask = Ask {
        shown: shown.downgrade(),
        anchor,
        place: place.clone(),
        content,
        told,
    };
    let button = button.selected(open).on_click(move |_, window, cx| {
        let Some(shown) = ask.shown.upgrade() else {
            return;
        };
        let shown = shown.read(cx);
        let just_closed = shown.closed_at.is_some_and(|at| at.elapsed() < SAME_PRESS);
        if shown.sheet.is_none() && !just_closed {
            ask.show(true, window, cx);
        }
    });
    placed(button, place).into_any_element()
}

impl Shown {
    /// Without a word to whoever keeps the popover open: they know, or are gone.
    fn take_away(&mut self, cx: &mut App) {
        let Some((window, sheet)) = self.sheet.take() else {
            return;
        };
        self.closed_at = Some(Instant::now());
        cx.default_global::<Pages>().0.remove(&window.window_id());
        let native = sheet.read(cx).native.clone();
        cx.spawn(async move |cx| {
            if let Some(native) = native {
                if let Some(page) = native.parentWindow() {
                    page.removeChildWindow(&native);
                }
                native.orderOut(None);
            }
            let _ = cx.update(|cx| window.update(cx, |_, window, _| window.remove_window()));
        })
        .detach();
    }
}

/// Everything it takes to open the popover.
struct Ask {
    shown: WeakEntity<Shown>,
    anchor: Anchor,
    place: Rc<Cell<Bounds<Pixels>>>,
    content: Content,
    told: OnOpenChange,
}

impl Ask {
    /// `asked` by a press of the button, so whoever keeps the popover open has to hear of it.
    fn show(&self, asked: bool, window: &mut Window, cx: &mut App) {
        let (Some(shown), Some(page)) = (self.shown.upgrade(), native_window(window)) else {
            return;
        };
        if shown.read(cx).sheet.is_some() {
            return;
        }
        let page_handle = window.window_handle();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.0), px(0.0)),
                FIRST_SIZE,
            ))),
            titlebar: None,
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            window_background: WindowBackgroundAppearance::Transparent,
            ..WindowOptions::default()
        };
        let close = Rc::new({
            let (shown, told) = (self.shown.clone(), self.told.clone());
            move |cx: &mut App| {
                let (shown, told) = (shown.clone(), told.clone());
                // Outside of the popover's own update, which this ends.
                cx.defer(move |cx| {
                    let _ = shown.update(cx, |shown, cx| shown.take_away(cx));
                    let _ = page_handle.update(cx, |_, window, cx| told(&false, window, cx));
                });
            }
        });
        let mut made = None;
        let opened = cx.open_window(options, |window, cx| {
            let sheet = cx.new(|cx| Sheet {
                content: self.content.clone(),
                button: self.place.clone(),
                anchor: self.anchor,
                native: native_window(window),
                page,
                glass: Glass::offered(),
                size: FIRST_SIZE,
                focus: cx.focus_handle(),
                close: close.clone(),
                _on_leave: cx.observe_window_activation(window, |sheet: &mut Sheet, window, cx| {
                    if !window.is_window_active() {
                        (sheet.close)(cx);
                    }
                }),
            });
            made = Some(sheet.clone());
            cx.new(|cx| {
                Root::new(sheet, window, cx)
                    .bg(gpui::transparent_black())
                    .font_weight(crate::fonts::UI_BODY_WEIGHT)
                    .font_features(crate::fonts::ui_font_features())
            })
        });
        let (handle, sheet): (AnyWindowHandle, _) = match (opened, made) {
            (Ok(handle), Some(sheet)) => (handle.into(), sheet),
            (Err(err), _) => return log::error!("Could not open a popover: {err:#}"),
            _ => return,
        };
        cx.default_global::<Pages>()
            .0
            .insert(handle.window_id(), page_handle);
        shown.update(cx, |shown, cx| {
            shown.sheet = Some((handle, sheet.clone()));
            cx.notify();
        });
        let told = asked.then(|| self.told.clone());
        let _ = handle.update(cx, |_, window, cx| {
            sheet.read(cx).focus.clone().focus(window, cx);
            if let Some(told) = told {
                told(&true, window, cx);
            }
        });
        // Laid out unseen, to know its size.
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| window.draw(cx).clear(cx));
            sheet.update(cx, |sheet, cx| sheet.stand(true, cx));
        });
    }
}

/// What the popover's window shows.
struct Sheet {
    content: Content,
    /// Where the button stands in the page.
    button: Rc<Cell<Bounds<Pixels>>>,
    anchor: Anchor,
    native: Option<Retained<NSWindow>>,
    page: Retained<NSWindow>,
    glass: Option<Glass>,
    size: Size<Pixels>,
    focus: FocusHandle,
    close: Rc<dyn Fn(&mut App)>,
    _on_leave: Subscription,
}

impl Sheet {
    /// Takes its place beside the button, as large as its content. `first` also shows it.
    fn stand(&self, first: bool, cx: &App) {
        let (Some(native), Some(glass)) = (self.native.clone(), self.glass.clone()) else {
            return;
        };
        let (page, button) = (self.page.clone(), self.button.get());
        let (anchor, size) = (self.anchor, self.size);
        let dark = cx.rush_theme().is_dark;
        cx.spawn(async move |_| {
            let Some(room) = page.screen().map(|screen| screen.visibleFrame()) else {
                return;
            };
            let Some(button) = on_screen(&page, button) else {
                return;
            };
            let size = NSSize::new(f64::from(size.width).ceil(), f64::from(size.height).ceil());
            glass.shape(&native, f64::from(RADIUS_SHEET), dark);
            native.setFrame_display(stand_by(button, size, anchor, room), true);
            native.invalidateShadow();
            if first {
                native.setHidesOnDeactivate(false);
                // In front of its own page only, on the page's desktop, and moving with it.
                native.setLevel(page.level());
                native.setCollectionBehavior(NSWindowCollectionBehavior::empty());
                never_main();
                // SAFETY: neither window is the other's parent yet.
                unsafe { page.addChildWindow_ordered(&native, NSWindowOrderingMode::Above) };
                native.makeKeyWindow();
            }
        })
        .detach();
    }
}

impl Render for Sheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = cx.rush_theme().on_glass();
        let content = (self.content)(window, cx);
        let this = cx.entity();
        div()
            .id("popover")
            .size_full()
            .overflow_hidden()
            .text_color(rush.text)
            .font_family(crate::fonts::UI_FONT_FAMILY)
            .type_size(TYPE_BODY)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    (this.close)(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CloseWindow, _, cx| (this.close)(cx)))
            .child(
                div().absolute().top_0().left_0().child(content).child(
                    canvas(
                        move |bounds, _, cx| {
                            this.update(cx, |this, cx| {
                                let grew = |now: Pixels, was: Pixels| (now - was).abs() > px(0.5);
                                if grew(bounds.size.width, this.size.width)
                                    || grew(bounds.size.height, this.size.height)
                                {
                                    this.size = bounds.size;
                                    this.stand(false, cx);
                                }
                            });
                        },
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .size_full(),
                ),
            )
    }
}

/// A place in the window's content, on the screens as AppKit counts them: up from the bottom left
/// corner of the main one.
fn on_screen(window: &NSWindow, place: Bounds<Pixels>) -> Option<NSRect> {
    let view = window.contentView()?;
    let height = view.bounds().size.height;
    let place = NSRect::new(
        NSPoint::new(f64::from(place.left()), height - f64::from(place.bottom())),
        NSSize::new(f64::from(place.size.width), f64::from(place.size.height)),
    );
    Some(window.convertRectToScreen(view.convertRect_toView(place, None)))
}

/// Where a popover of this size stands: on the side of the button that `anchor` names, on the
/// other one when there is no room for it there, and whole on its display.
fn stand_by(button: NSRect, size: NSSize, anchor: Anchor, room: NSRect) -> NSRect {
    let above = button.origin.y + button.size.height + GAP;
    let below = button.origin.y - GAP - size.height;
    let highest = room.origin.y + room.size.height - EDGE - size.height;
    let lowest = room.origin.y + EDGE;
    let y = match anchor {
        Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight if above <= highest => {
            above
        }
        Anchor::BottomLeft | Anchor::BottomCenter | Anchor::BottomRight => below,
        _ if below >= lowest => below,
        _ => above,
    };
    let x = match anchor {
        Anchor::TopRight | Anchor::BottomRight => button.origin.x + button.size.width - size.width,
        Anchor::TopCenter | Anchor::BottomCenter => {
            button.origin.x + (button.size.width - size.width) / 2.0
        }
        _ => button.origin.x,
    };
    let rightmost = room.origin.x + room.size.width - EDGE - size.width;
    NSRect::new(
        NSPoint::new(
            x.min(rightmost).max(room.origin.x + EDGE).round(),
            y.min(highest).max(lowest).round(),
        ),
        size,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, width: f64, height: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
    }

    // Failure cases: a popover over its own button, cut by an edge of the display, or on the
    // side where there is no room for it.
    #[test]
    fn a_popover_stands_beside_its_button_and_whole_on_the_display() {
        let room = rect(0.0, 80.0, 1440.0, 780.0);
        let small = NSSize::new(300.0, 200.0);
        let button = rect(700.0, 400.0, 40.0, 28.0);

        let under = stand_by(button, small, Anchor::TopCenter, room);
        assert_eq!(under, rect(570.0, 194.0, 300.0, 200.0));
        let over = stand_by(button, small, Anchor::BottomRight, room);
        assert_eq!(over, rect(440.0, 434.0, 300.0, 200.0));

        // At the foot of the display it turns over, and at its side it moves in.
        let low = rect(4.0, 90.0, 40.0, 28.0);
        let turned = stand_by(low, small, Anchor::TopLeft, room);
        assert_eq!(turned, rect(8.0, 124.0, 300.0, 200.0));
        let high = rect(1420.0, 820.0, 20.0, 28.0);
        let turned = stand_by(high, small, Anchor::BottomLeft, room);
        assert_eq!(turned, rect(1132.0, 614.0, 300.0, 200.0));
    }
}
