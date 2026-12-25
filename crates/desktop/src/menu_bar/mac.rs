//! The AppKit half: the icon in the menu bar with its menu, the keys that work in every app, and
//! what gpui leaves out of the panel's and the main window's own windows.
//!
//! AppKit answers some of these calls by calling gpui back on the spot, so anything that shows,
//! hides or moves a window runs outside of `App` (see `super`).

use std::cell::{Cell, OnceCell};
use std::ffi::c_void;
use std::pin::pin;
use std::ptr::{NonNull, null_mut};
use std::rc::Rc;

use block2::RcBlock;
use futures::channel::{mpsc::UnboundedSender, oneshot};
use futures::future::select;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, ProtocolObject};
use objc2::{AnyThread as _, DefinedClass as _, MainThreadOnly, define_class, msg_send, sel};
use objc2::{MainThreadMarker, rc::Allocated};
use objc2_app_kit::{
    NSAccessibility as _, NSAppearanceCustomization as _, NSApplication,
    NSApplicationDidBecomeActiveNotification, NSApplicationDidUnhideNotification,
    NSAutoresizingMaskOptions, NSBitmapImageRep, NSCellImagePosition, NSEvent, NSEventMask,
    NSEventModifierFlags, NSEventType, NSFont, NSFontWeightMedium, NSGlassEffectContainerView,
    NSGlassEffectView, NSGlassEffectViewStyle, NSImage, NSMenu, NSMenuItem, NSScreen, NSStatusBar,
    NSStatusBarButton, NSStatusItem, NSVariableStatusItemLength, NSView, NSWindow,
    NSWindowDidExitFullScreenNotification, NSWindowDidMoveNotification,
    NSWindowDidResizeNotification, NSWindowOrderingMode, NSWindowStyleMask,
};
use objc2_foundation::{
    NSData, NSNotification, NSNotificationCenter, NSNotificationName, NSObject,
    NSObjectNSDelayedPerforming as _, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
    ns_string,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::shape::ARROW;
use super::{Event, Face, Glyph, Look, MENU, Outline, Rect, Spot, points};

type Events = UnboundedSender<Event>;

struct Ivars {
    events: Events,
    /// The icon this answers for. AppKit does not keep the button's target, so nothing here
    /// holds itself.
    item: OnceCell<Retained<NSStatusItem>>,
    /// Where the menu that is about to open belongs.
    menu_at: Cell<Option<Spot>>,
    menu_open: Cell<bool>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RushDinoMenuBarTarget"]
    #[ivars = Ivars]
    struct Target;

    impl Target {
        #[unsafe(method(pressed:))]
        fn pressed(&self, _sender: Option<&AnyObject>) {
            let event = NSApplication::sharedApplication(self.mtm()).currentEvent();
            // Each display has its own copy of the icon: the one pressed says where.
            let spot = || {
                let window = event.as_ref()?.window(self.mtm())?;
                spot_of(&window)
            };
            let kind = event.as_ref().map(|event| event.r#type());
            let control = event.as_ref().is_some_and(|event| {
                event
                    .modifierFlags()
                    .contains(NSEventModifierFlags::Control)
            });
            match kind {
                Some(NSEventType::RightMouseUp) => self.menu_next(spot()),
                Some(NSEventType::LeftMouseUp) if control => self.menu_next(spot()),
                Some(NSEventType::LeftMouseDown) if control => {}
                Some(NSEventType::LeftMouseUp) => self.send(Event::Released),
                Some(NSEventType::LeftMouseDown) => self.send(Event::Pressed(spot())),
                // VoiceOver and full keyboard access press it without the mouse.
                _ => self.send(Event::Pressed(None)),
            }
        }

        #[unsafe(method(showMenu:))]
        fn show_menu_now(&self, _nothing: Option<&AnyObject>) {
            self.show_menu(self.ivars().menu_at.take());
        }

        #[unsafe(method(chosen:))]
        fn chosen(&self, item: &NSMenuItem) {
            let chosen = usize::try_from(item.tag()).ok().and_then(|tag| MENU.get(tag));
            if let Some(Some((choice, _))) = chosen {
                self.send(Event::Chosen(*choice));
            }
        }
    }
);

/// Where macOS puts the menu of an icon: a little to its left and below the menu bar.
const MENU_INSET: f64 = 5.0;
const MENU_DROP: f64 = 8.0;

impl Target {
    fn new(events: Events, mtm: MainThreadMarker) -> Retained<Self> {
        let this: Allocated<Self> = Self::alloc(mtm);
        let this = this.set_ivars(Ivars {
            events,
            item: OnceCell::new(),
            menu_at: Cell::new(None),
            menu_open: Cell::new(false),
        });
        // SAFETY: NSObject's init takes nothing and gives the object back.
        unsafe { msg_send![super(this), init] }
    }

    fn send(&self, event: Event) {
        let _ = self.ivars().events.unbounded_send(event);
    }

    /// Opens the menu once the icon is done with this press. A menu opened while the icon still
    /// handles one takes the mouse from it, and the icon then loses the start of the next press.
    fn menu_next(&self, at: Option<Spot>) {
        self.ivars().menu_at.set(at);
        // SAFETY: `showMenu:` is this class's own and takes nothing.
        unsafe { self.performSelector_withObject_afterDelay(sel!(showMenu:), None, 0.0) };
    }

    /// The menu under the icon. AppKit follows the mouse in it before this returns.
    fn show_menu(&self, at: Option<Spot>) {
        let (Some(item), Some(at)) = (self.ivars().item.get(), at) else {
            return;
        };
        self.send(Event::MenuOpens);
        let mtm = self.mtm();
        let menu = NSMenu::new(mtm);
        for (tag, line) in MENU.iter().enumerate() {
            let Some((_, label)) = line else {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
                continue;
            };
            // SAFETY: `chosen:` is this class's own and takes the menu item.
            let entry = unsafe {
                menu.addItemWithTitle_action_keyEquivalent(
                    &NSString::from_str(label),
                    Some(sel!(chosen:)),
                    ns_string!(""),
                )
            };
            entry.setTag(tag as isize);
            // SAFETY: the target outlives the menu, which goes at the end of this call.
            unsafe { entry.setTarget(Some(self)) };
        }
        // Not the item's own menu: with one set the icon opens it on every click, and always on
        // the main display.
        let light = |open| {
            self.ivars().menu_open.set(open);
            if let Some(button) = item.button(mtm) {
                button.highlight(open);
            }
        };
        light(true);
        let corner = NSPoint::new(at.icon.x - MENU_INSET, at.icon.y - MENU_DROP);
        menu.popUpMenuPositioningItem_atLocation_inView(None, corner, None);
        light(false);
    }
}

/// The icon in the menu bar. Dropping it takes the icon away.
pub struct StatusItem {
    item: Retained<NSStatusItem>,
    glyphs: Vec<(Glyph, Retained<NSImage>)>,
    target: Retained<Target>,
    /// The picture for how things stand.
    glyph: Cell<Option<Glyph>>,
    open: Cell<bool>,
    _front: [Watch; 2],
    _moves: Option<[Watch; 2]>,
    mtm: MainThreadMarker,
}

impl StatusItem {
    pub fn new(events: Events, glyphs: Vec<(Glyph, [Vec<u8>; 2])>) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        // Where the user drags it with ⌘ is kept under this name.
        item.setAutosaveName(Some(ns_string!("RushDino")));
        let button = item.button(mtm)?;
        // SAFETY: constants of AppKit.
        let names = unsafe {
            [
                NSApplicationDidBecomeActiveNotification,
                NSApplicationDidUnhideNotification,
            ]
        };
        let front = names.map(|name| {
            let events = events.clone();
            Watch::on(name, None, move || {
                let _ = events.unbounded_send(Event::CameToFront);
            })
        });
        let moves = button.window().map(|window| {
            // SAFETY: constants of AppKit.
            let names = unsafe { [NSWindowDidMoveNotification, NSWindowDidResizeNotification] };
            names.map(|name| {
                let events = events.clone();
                Watch::on(name, Some(&window), move || {
                    let _ = events.unbounded_send(Event::IconMoved);
                })
            })
        });
        let target = Target::new(events, mtm);
        let _ = target.ivars().item.set(item.clone());
        button.setImagePosition(NSCellImagePosition::ImageLeft);
        // The count changes in place: every digit is as wide as the next.
        button.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
            NSFont::systemFontSize(),
            // SAFETY: a constant of AppKit.
            unsafe { NSFontWeightMedium },
        )));
        // SAFETY: `pressed:` is the target's own and takes any sender; the target lives as long
        // as this item does.
        unsafe {
            button.setTarget(Some(&target));
            button.setAction(Some(sel!(pressed:)));
        }
        button.sendActionOn(
            NSEventMask::LeftMouseDown | NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp,
        );
        Some(Self {
            item,
            glyphs: glyphs
                .into_iter()
                .filter_map(|(glyph, png)| Some((glyph, picture(&png)?)))
                .collect(),
            target,
            glyph: Cell::new(None),
            open: Cell::new(false),
            _front: front,
            _moves: moves,
            mtm,
        })
    }

    fn button(&self) -> Option<Retained<NSStatusBarButton>> {
        self.item.button(self.mtm)
    }

    pub fn show(&self, look: &Look) {
        let Some(button) = self.button() else {
            return;
        };
        self.glyph.set(Some(Glyph::of(look)));
        self.draw(&button);
        button.setAppearsDisabled(look.face == Face::Away);
        let count = match look.waiting {
            0 => String::new(),
            n => format!(" {n}"),
        };
        button.setTitle(&NSString::from_str(&count));
        let says = NSString::from_str(&look.says);
        button.setToolTip(Some(&says));
        button.setAccessibilityLabel(Some(&NSString::from_str(&format!(
            "RushDino, {}",
            look.says.replace('\n', ", ")
        ))));
    }

    fn draw(&self, button: &NSStatusBarButton) {
        let Some(glyph) = self.glyph.get() else {
            return;
        };
        let wanted = Glyph {
            awake: glyph.awake || self.open.get(),
            ..glyph
        };
        let image = self
            .glyphs
            .iter()
            .find(|(glyph, _)| *glyph == wanted)
            .map(|(_, image)| &**image);
        button.setImage(image);
    }

    /// The icon stays lit while its panel is open, as it does over its menu, and Dino looks up.
    pub fn set_open(&self, open: bool) {
        self.open.set(open);
        if let Some(button) = self.button() {
            button.highlight(open || self.target.ivars().menu_open.get());
            self.draw(&button);
        }
    }

    pub fn frame(&self) -> Option<Rect> {
        Some(rect(self.button()?.window()?.frame()))
    }

    /// Where the icon stands on the display the user works on.
    pub fn spot(&self) -> Option<Spot> {
        let window = self.button()?.window()?;
        let spot = spot_of(&window)?;
        let (Some(at), Some(works_on)) = (window.screen(), NSScreen::mainScreen(self.mtm)) else {
            return Some(spot);
        };
        let (from, to) = (rect(at.frame()), rect(works_on.frame()));
        if from == to || !NSScreen::screensHaveSeparateSpaces(self.mtm) {
            return Some(spot);
        }
        // Every display has a menu bar with the same icons, counted from its right edge.
        let icon = Rect {
            x: to.right() - (from.right() - spot.icon.x),
            y: to.top() - (from.top() - spot.icon.y),
            ..spot.icon
        };
        Some(Spot {
            icon,
            room: rect(works_on.visibleFrame()),
        })
    }
}

impl Drop for StatusItem {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}

fn spot_of(window: &NSWindow) -> Option<Spot> {
    Some(Spot {
        icon: rect(window.frame()),
        room: rect(window.screen()?.visibleFrame()),
    })
}

/// One picture with both sizes in it, which the system colours to suit the bar.
fn picture([plain, fine]: &[Vec<u8>; 2]) -> Option<Retained<NSImage>> {
    let side = f64::from(super::icon::SIDE);
    let size = NSSize::new(side, side);
    let image = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(plain))?;
    let rep = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &NSData::with_bytes(fine))?;
    rep.setSize(size);
    image.addRepresentation(&rep);
    image.setSize(size);
    image.setTemplate(true);
    Some(image)
}

fn rect(frame: NSRect) -> Rect {
    Rect {
        x: frame.origin.x,
        y: frame.origin.y,
        width: frame.size.width,
        height: frame.size.height,
    }
}

/// Tells of a press of the mouse in any other app, for as long as it is held.
pub struct ClickAway(Retained<AnyObject>);

impl ClickAway {
    pub fn watch(events: Events) -> Option<Self> {
        let told = RcBlock::new(move |_: NonNull<NSEvent>| {
            let _ = events.unbounded_send(Event::ClickedAway);
        });
        NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
            NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown,
            &told,
        )
        .map(Self)
    }
}

impl Drop for ClickAway {
    fn drop(&mut self) {
        // SAFETY: the monitor came from AppKit and is removed once.
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

/// Hears one of AppKit's notifications, for as long as it is held.
struct Watch(Retained<ProtocolObject<dyn NSObjectProtocol>>);

impl Watch {
    fn on(
        name: &NSNotificationName,
        sender: Option<&AnyObject>,
        told: impl Fn() + 'static,
    ) -> Self {
        let told = RcBlock::new(move |_: NonNull<NSNotification>| told());
        // SAFETY: AppKit sends the notifications watched here on the main thread, where the
        // block was made and stays.
        Self(unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(name),
                sender,
                None,
                &told,
            )
        })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: the observer came from this center.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver((*self.0).as_ref()) };
    }
}

/// A window gpui made, asked for what gpui has no word for.
#[derive(Clone)]
pub struct NativeWindow(Retained<NSWindow>);

impl NativeWindow {
    pub fn of(window: &impl HasWindowHandle) -> Option<Self> {
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: gpui hands out the view of a window that is open.
        let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
        view.window().map(Self)
    }

    /// The panel shows over every app, RushDino hidden or not, and stays where it is put.
    pub fn become_panel(&self) {
        self.0.setCanHide(false);
        self.0.setHidesOnDeactivate(false);
        self.0.setMovable(false);
    }

    /// Takes off the system's frame, which has corners and a shadow of its own.
    pub fn undress(&self) {
        if !self.0.styleMask().contains(NSWindowStyleMask::Titled) {
            return;
        }
        let keys = self.0.firstResponder();
        self.0
            .setStyleMask(self.0.styleMask() & !NSWindowStyleMask::Titled);
        self.0.setHasShadow(false);
        // With the frame go who takes the keys, and the clicks where little is painted.
        self.0.makeFirstResponder(keys.as_deref());
        self.0.setIgnoresMouseEvents(false);
    }

    pub fn hide(&self) {
        self.0.orderOut(None);
    }

    /// In front and taking the keys, without bringing RushDino's other windows along.
    pub fn show_with_keys(&self) {
        self.0.orderFrontRegardless();
        self.0.makeKeyWindow();
    }

    /// Takes the keys when no window of RushDino has them. Coming to the front, AppKit gives them
    /// to the window that had them last, and that may be the panel, put away since.
    pub fn take_free_keys(&self) {
        let app = NSApplication::sharedApplication(self.0.mtm());
        if app.isActive() && app.keyWindow().is_none() && self.0.isVisible() {
            self.0.makeKeyWindow();
        }
    }

    pub fn place(&self, at: Rect) {
        let frame = NSRect::new(NSPoint::new(at.x, at.y), NSSize::new(at.width, at.height));
        self.0.setFrame_display(frame, true);
    }

    /// Back from the Dock, for a window about to come to the front.
    pub fn unminimize(&self) {
        if self.0.isMiniaturized() {
            self.0.deminiaturize(None);
        }
    }

    pub fn is_fullscreen(&self) -> bool {
        self.0.styleMask().contains(NSWindowStyleMask::FullScreen)
    }

    /// Leaves full screen and waits until the window stands on the desktop again, or for
    /// `at_most`. Its style says so already while the animation still runs.
    pub async fn leave_fullscreen(&self, at_most: impl Future<Output = ()>) {
        let (left, back) = oneshot::channel();
        let left = Cell::new(Some(left));
        let _watch = Watch::on(
            // SAFETY: a constant of AppKit.
            unsafe { NSWindowDidExitFullScreenNotification },
            Some(&self.0),
            move || {
                if let Some(left) = left.take() {
                    let _ = left.send(());
                }
            },
        );
        self.0.toggleFullScreen(None);
        select(back, pin!(at_most)).await;
    }
}

/// The system's Liquid Glass under a window's content, once it has been laid there: a sheet, and
/// drops that stand out of it as an arrow. The system lets glass that close flow together. It
/// follows the system by itself: opaque with Reduce transparency, edged with Increase contrast.
#[derive(Clone)]
pub struct Glass(Rc<OnceCell<Pane>>);

struct Pane {
    group: Retained<NSGlassEffectContainerView>,
    sheet: Retained<NSGlassEffectView>,
    drops: [Retained<NSGlassEffectView>; DROPS.len()],
}

/// The arrow's parts, how wide each is and how far it stands out: a wide foot and a narrow tip.
const DROPS: [(f64, f64); 2] = [(28.0, 4.0), (13.0, ARROW as f64)];
/// How near glass comes to other glass before the two flow together.
const FLOWS: f64 = 12.0;

impl Glass {
    /// macOS has it since version 26.
    pub fn offered() -> Option<Self> {
        AnyClass::get(c"NSGlassEffectContainerView").map(|_| Self(Rc::default()))
    }

    /// Lies under everything in the window, which has to be transparent, light or dark as the app
    /// is: the system may be the other.
    pub fn lie_under(&self, window: &NativeWindow, dark: bool) {
        self.0
            .get_or_init(|| Pane::lay(&window.0))
            .group
            .setAppearance(crate::web_page::appearance(dark).as_deref());
    }

    pub fn take_shape(&self, outline: &Outline) {
        if let Some(pane) = self.0.get() {
            pane.take_shape(outline);
        }
    }
}

impl Pane {
    fn lay(window: &NSWindow) -> Self {
        let mtm = window.mtm();
        let glass = || {
            let glass = NSGlassEffectView::new(mtm);
            glass.setStyle(NSGlassEffectViewStyle::Regular);
            // The window grows and shrinks at its lower edge, and the glass keeps its place.
            glass.setAutoresizingMask(NSAutoresizingMaskOptions::ViewMinYMargin);
            glass
        };
        let pane = Self {
            group: NSGlassEffectContainerView::new(mtm),
            sheet: glass(),
            drops: std::array::from_fn(|_| glass()),
        };
        let fills = NSAutoresizingMaskOptions::ViewWidthSizable
            | NSAutoresizingMaskOptions::ViewHeightSizable;
        if let Some(content) = window.contentView() {
            let holder = NSView::new(mtm);
            for view in [&holder, &**pane.group] {
                view.setFrame(content.bounds());
                view.setAutoresizingMask(fills);
            }
            holder.addSubview(&pane.sheet);
            for drop in &pane.drops {
                holder.addSubview(drop);
            }
            pane.group.setSpacing(FLOWS);
            pane.group.setContentView(Some(&holder));
            content.addSubview_positioned_relativeTo(
                &pane.group,
                NSWindowOrderingMode::Below,
                None,
            );
        }
        pane
    }

    fn take_shape(&self, outline: &Outline) {
        let Some(holder) = self.group.contentView() else {
            return;
        };
        // AppKit counts up from the bottom.
        let top = holder.bounds().size.height - points(outline.sheet.top());
        let put = |glass: &NSGlassEffectView, x: f64, above: f64, width: f64, height: f64| {
            glass.setFrame(NSRect::new(
                NSPoint::new(x, top + above - height),
                NSSize::new(width, height),
            ));
            glass.setCornerRadius(points(outline.corners).min(width / 2.0).min(height / 2.0));
        };
        let sheet = outline.sheet;
        let (width, height) = (points(sheet.size.width), points(sheet.size.height));
        put(&self.sheet, points(sheet.left()), 0.0, width, height);
        for (drop, (wide, out)) in self.drops.iter().zip(DROPS) {
            let x = points(outline.arrow) - wide / 2.0;
            put(drop, x, out, wide, out + wide.min(height));
        }
        self.group.setAlphaValue(f64::from(outline.solid));
    }
}

#[repr(C)]
struct KeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventKind {
    class: u32,
    kind: u32,
}

type Handler = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

// Keys that reach an app in the background come only from Carbon; AppKit's own monitors would
// ask the user for the right to watch every key.
#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(
        target: *mut c_void,
        handler: Handler,
        kinds: usize,
        list: *const EventKind,
        data: *mut c_void,
        out: *mut *mut c_void,
    ) -> i32;
    fn RemoveEventHandler(handler: *mut c_void) -> i32;
    fn RegisterEventHotKey(
        key: u32,
        modifiers: u32,
        id: KeyId,
        target: *mut c_void,
        options: u32,
        out: *mut *mut c_void,
    ) -> i32;
    fn UnregisterEventHotKey(key: *mut c_void) -> i32;
}

const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const HOT_KEY_PRESSED: u32 = 5;
const SPACE: u32 = 0x31;
const OPTION: u32 = 0x0800;
const SHIFT: u32 = 0x0200;

/// ⌥⇧Space, in whichever app. Dropping it gives the keys back.
pub struct HotKey {
    key: *mut c_void,
    handler: *mut c_void,
    events: *mut Events,
}

impl HotKey {
    /// `None` when another app holds the keys.
    pub fn register(events: Events) -> Option<Self> {
        unsafe extern "C" fn pressed(_: *mut c_void, _: *mut c_void, data: *mut c_void) -> i32 {
            // SAFETY: `data` is the sender below, freed only after this handler is removed.
            let events = unsafe { &*data.cast::<Events>() };
            let _ = events.unbounded_send(Event::HotKey);
            0
        }
        let kind = EventKind {
            class: KEYBOARD,
            kind: HOT_KEY_PRESSED,
        };
        let id = KeyId {
            signature: u32::from_be_bytes(*b"Dino"),
            id: 1,
        };
        let mut this = Self {
            key: null_mut(),
            handler: null_mut(),
            events: Box::into_raw(Box::new(events)),
        };
        // SAFETY: plain C calls on the main thread; Carbon copies `kind`, and `Drop` undoes both
        // whether or not the second went through.
        let registered = unsafe {
            let target = GetApplicationEventTarget();
            let data = this.events.cast();
            InstallEventHandler(target, pressed, 1, &kind, data, &mut this.handler) == 0
                && RegisterEventHotKey(SPACE, OPTION | SHIFT, id, target, 0, &mut this.key) == 0
        };
        registered.then_some(this)
    }
}

impl Drop for HotKey {
    fn drop(&mut self) {
        // SAFETY: each came from Carbon or `Box::into_raw` above and is given back once.
        unsafe {
            if !self.key.is_null() {
                UnregisterEventHotKey(self.key);
            }
            if !self.handler.is_null() {
                RemoveEventHandler(self.handler);
            }
            drop(Box::from_raw(self.events));
        }
    }
}
