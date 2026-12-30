//! RushDino in the macOS menu bar: an icon that says how the bots are doing, and under it a panel
//! to write to Dino from any app. With the icon on, closing the window only hides it, and the
//! bots go on; Settings › App switches the icon off, and closing the window quits again.
//!
//! AppKit may call gpui back in the middle of showing, hiding or moving a window. gpui answers
//! only one call at a time, so those calls are made between two updates, in a spawned task, and
//! never inside one.

mod brief;
mod icon;
mod model;
#[cfg_attr(target_os = "macos", path = "mac.rs")]
#[cfg_attr(not(target_os = "macos"), path = "elsewhere.rs")]
mod native;
mod panel;
mod prefs;
mod shape;

use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    Action, AnyWindowHandle, App, AppContext as _, AsyncApp, Bounds, Entity, Global, Pixels,
    Styled as _, Window, WindowBackgroundAppearance, WindowBounds, WindowKind, WindowOptions, px,
};
use gpui_component::Root;

use crate::app_menu::{OpenSettings, Quit};
use crate::state::{AppState, NavSection};
use crate::theme::{self, ActiveRushTheme as _};
use model::Unread;
use native::{ClickAway, Glass, HotKey, NativeWindow, StatusItem};

pub(crate) use brief::bot_name;
pub use icon::png as glyph_png;
pub use model::{Face, Look};
pub use panel::PanelView;
pub use prefs::MenuBarPrefs;
pub use shape::{Outline, PANEL_WIDTH, ground, window_size};

/// The keys that open the panel from any app, as the menus write them.
pub const SHORTCUT: &str = "⌥⇧Space";

/// A press of the icon also takes the keyboard from the panel, which closes it: a press this soon
/// after is that same one.
const SAME_PRESS: Duration = Duration::from_millis(250);
/// The quota rings are read again when the panel opens, at most this often.
const USAGE_AGE: Duration = Duration::from_secs(60);

/// How closely the app follows the bots and their tasks for the menu bar.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Watch {
    #[default]
    No,
    /// For the icon.
    Icon,
    /// For the open panel.
    Panel,
}

/// What the menu bar tells the app.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq)]
enum Event {
    /// The icon went down, on the display with this copy of it when the mouse did it.
    Pressed(Option<Spot>),
    Released,
    /// The icon's own menu is about to open.
    MenuOpens,
    Chosen(Choice),
    HotKey,
    /// The mouse went down in another app while the panel is open.
    ClickedAway,
    /// RushDino came to the front, or back from being hidden.
    CameToFront,
    /// The icon got wider or narrower, or others beside it did.
    IconMoved,
    #[cfg(target_os = "macos")]
    ControlChanged,
}

/// The icon's menu, under a right click.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Open,
    Settings,
    Quit,
}

/// In order, with `None` where a line parts them.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MENU: [Option<(Choice, &str)>; 5] = [
    Some((Choice::Open, "Open RushDino")),
    None,
    Some((Choice::Settings, "Settings…")),
    None,
    Some((Choice::Quit, "Quit RushDino")),
];

/// A picture of the icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Glyph {
    phase: u8,
    awake: bool,
    unread: bool,
}

impl Glyph {
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn of(look: &Look) -> Self {
        Self {
            phase: 0,
            awake: look.face == Face::Awake,
            unread: look.unread,
        }
    }
}

/// A rectangle on the screens as AppKit counts them: points, up from the bottom left corner of
/// the main one.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Rect {
    fn right(self) -> f64 {
        self.x + self.width
    }

    fn top(self) -> f64 {
        self.y + self.height
    }
}

/// Where the icon stands, and what its display leaves free of the menu bar and the Dock.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spot {
    icon: Rect,
    room: Rect,
}

/// Between the panel and the edges of the display.
const PANEL_EDGE: f64 = 8.0;

fn points(length: Pixels) -> f64 {
    f64::from(f32::from(length))
}

impl Spot {
    /// The most height a panel can have here.
    fn height_left(&self) -> f64 {
        (self.panel_top() - self.room.y - PANEL_EDGE).max(0.0)
    }

    /// Under the icon, or under the menu bar when the icon has slid away above the display.
    fn panel_top(&self) -> f64 {
        self.icon.y.min(self.room.top()) - points(shape::DROPS_BY)
    }

    /// The same icon on another display. Every menu bar has the same icons, counted from its right
    /// edge, and hangs them at its own lower edge: the one beside a camera is taller.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn on_display(self, from: Rect, to: Rect, room: Rect) -> Self {
        let icon = Rect {
            x: to.right() - (from.right() - self.icon.x),
            y: room.top() - (self.room.top() - self.icon.y),
            ..self.icon
        };
        Self { icon, room }
    }

    fn middle(&self) -> f64 {
        self.icon.x + self.icon.width / 2.0
    }

    /// A panel of this size hangs from the middle of the icon and stays whole on its display.
    fn panel(&self, width: f64, height: f64) -> Rect {
        let height = height.min(self.height_left());
        let last = self.room.right() - PANEL_EDGE - width;
        Rect {
            x: (self.middle() - width / 2.0)
                .min(last)
                .max(self.room.x + PANEL_EDGE)
                .round(),
            y: self.panel_top() - height,
            width,
            height,
        }
    }
}

struct MenuBar {
    app_state: Entity<AppState>,
    main: AnyWindowHandle,
    /// The main window has the keyboard.
    main_in_front: bool,
    main_hidden: bool,
    events: UnboundedSender<Event>,
    icon: Option<StatusItem>,
    #[cfg(target_os = "macos")]
    wave: Option<gpui::Task<()>>,
    hot_key: Option<HotKey>,
    look: Option<Look>,
    unread: Unread,
    panel: Option<Panel>,
    open: Option<Open>,
    closed_at: Option<Instant>,
    /// As `closed_at`, until a press of the icon has come after it.
    closed_by_press: Option<Instant>,
    usage_read: Option<Instant>,
    /// Quit went to the main window, which asks about unsaved changes first.
    asked_to_quit: bool,
}

impl Global for MenuBar {}

/// The panel's window, kept from one opening to the next with what is written in it.
struct Panel {
    window: AnyWindowHandle,
    view: Entity<PanelView>,
    native: NativeWindow,
    /// The sheet its content lies on, where macOS has it.
    glass: Option<Glass>,
}

/// The panel while it shows.
struct Open {
    spot: Spot,
    /// The panel's left edge, which stays when the icon moves: only the animation anchor follows.
    left: f64,
    /// The icon as it stands on the main display.
    icon: Option<Rect>,
    _click_away: Option<ClickAway>,
}

impl Open {
    /// The middle of the icon, from the panel's left edge.
    fn anchor(&self) -> Pixels {
        px((self.spot.middle() - self.left) as f32)
    }
}

/// Puts the icon in the menu bar, unless it is switched off, and answers it from then on.
pub fn init(app_state: Entity<AppState>, main: AnyWindowHandle, cx: &mut App) {
    if !cfg!(target_os = "macos") {
        return;
    }
    let (events, mut told) = unbounded();
    cx.set_global(prefs::load(&prefs::path()));
    cx.set_global(MenuBar {
        app_state: app_state.clone(),
        main,
        main_in_front: true,
        main_hidden: false,
        events,
        icon: None,
        #[cfg(target_os = "macos")]
        wave: None,
        hot_key: None,
        look: None,
        unread: Unread::default(),
        panel: None,
        open: None,
        closed_at: None,
        closed_by_press: None,
        usage_read: None,
        asked_to_quit: false,
    });
    cx.observe(&app_state, |_, cx| refresh_look(cx)).detach();
    cx.spawn(async move |cx| {
        while let Some(event) = told.next().await {
            answer(event, cx);
        }
    })
    .detach();
    apply(cx);
}

/// Matches the icon and the shortcut to what the operator chose.
fn apply(cx: &mut App) {
    let prefs = *cx.global::<MenuBarPrefs>();
    let pictures = (prefs.icon && cx.global::<MenuBar>().icon.is_none()).then(|| glyphs(cx));
    let bar = cx.global_mut::<MenuBar>();
    if let Some(pictures) = pictures {
        bar.icon = StatusItem::new(bar.events.clone(), pictures);
        bar.look = None;
    }
    if !prefs.icon {
        bar.icon = None;
        #[cfg(target_os = "macos")]
        {
            bar.wave = None;
        }
        bar.open = None;
    }
    if prefs.icon && prefs.shortcut {
        if bar.hot_key.is_none() {
            bar.hot_key = HotKey::register(bar.events.clone());
        }
    } else {
        bar.hot_key = None;
    }
    let shows = bar.icon.is_some();
    // The app quits with its last window, and a hidden panel would count as one.
    let panel = if shows { None } else { bar.panel.take() };
    bar.app_state.clone().update(cx, |state, _| {
        state.menu_bar = if shows { Watch::Icon } else { Watch::No };
    });
    if let Some(panel) = panel {
        let _ = panel
            .window
            .update(cx, |_, window, _| window.remove_window());
    }
    refresh_look(cx);
}

fn glyphs(cx: &App) -> Vec<(Glyph, [Vec<u8>; 2])> {
    let renderer = cx.svg_renderer();
    [(false, false), (false, true), (true, false), (true, true)]
        .into_iter()
        .flat_map(|(awake, unread)| {
            (0..=if awake { 3 } else { 0 }).map(move |phase| (awake, unread, phase))
        })
        .filter_map(|(awake, unread, phase)| {
            let face = if awake { Face::Awake } else { Face::Asleep };
            let png = |scale| icon::frame(face, unread, phase, scale, &renderer);
            Some((
                Glyph {
                    awake,
                    unread,
                    phase,
                },
                [png(1)?, png(2)?],
            ))
        })
        .collect()
}

/// Switches the icon on or off, for Settings › App.
pub fn set_icon(on: bool, cx: &mut App) {
    choose(cx, |prefs| prefs.icon = on);
}

/// Switches the shortcut on or off, for Settings › App.
pub fn set_shortcut(on: bool, cx: &mut App) {
    choose(cx, |prefs| prefs.shortcut = on);
}

fn choose(cx: &mut App, change: impl FnOnce(&mut MenuBarPrefs)) {
    let prefs = cx.global_mut::<MenuBarPrefs>();
    change(prefs);
    let prefs = *prefs;
    if let Err(err) = prefs::save(&prefs::path(), prefs) {
        log::warn!("Could not save the menu bar choices: {err}");
    }
    if cx.has_global::<MenuBar>() {
        apply(cx);
    }
    // Settings shows the choices.
    cx.refresh_windows();
}

/// Another app holds the shortcut, so it does nothing here.
pub fn shortcut_taken(cx: &App) -> bool {
    cx.try_global::<MenuBar>()
        .is_some_and(|bar| bar.icon.is_some() && bar.hot_key.is_none())
        && cx.global::<MenuBarPrefs>().shortcut
}

/// Whether the app goes on without its window: with the icon there is a way back to it.
pub fn keeps_running(cx: &App) -> bool {
    cx.try_global::<MenuBar>()
        .is_some_and(|bar| bar.icon.is_some())
}

/// Closes the main window: hidden while the icon keeps the app running, gone otherwise.
pub fn close_window(window: &mut Window, cx: &mut App) {
    let Some(native) = keeps_running(cx)
        .then(|| NativeWindow::of(window))
        .flatten()
    else {
        window.remove_window();
        return;
    };
    cx.global_mut::<MenuBar>().main_hidden = true;
    cx.spawn(async move |cx| {
        if native.is_fullscreen() {
            // Hidden before it is back on the desktop, macOS would show it again there.
            let at_most = cx.background_executor().timer(FULLSCREEN_LEAVES);
            native.leave_fullscreen(at_most).await;
        }
        native.hide();
    })
    .detach();
}

/// Leaving full screen is animated, for less than this.
const FULLSCREEN_LEAVES: Duration = Duration::from_secs(3);

/// Brings the main window to the front, from behind other apps, the Dock or being closed, and
/// puts the panel away. Without a menu bar icon the window is always there and this does nothing.
pub fn show_app(cx: &mut App) {
    if !cx.has_global::<MenuBar>() {
        return;
    }
    cx.spawn(async move |cx| {
        close_panel(cx);
        let (main, native) = cx.update(|cx| {
            let bar = cx.global_mut::<MenuBar>();
            bar.main_hidden = false;
            bar.asked_to_quit = false;
            let main = bar.main;
            let native = main.update(cx, |_, window, _| NativeWindow::of(window));
            (main, native.ok().flatten())
        });
        if let Some(native) = native {
            native.unminimize();
        }
        cx.update(|cx| {
            cx.activate(true);
            let _ = main.update(cx, |_, window, _| window.activate_window());
        });
    })
    .detach();
}

/// Brings the main window back if it is closed, for a question it is about to ask.
pub fn show_app_if_closed(cx: &mut App) {
    if cx
        .try_global::<MenuBar>()
        .is_some_and(|bar| bar.main_hidden)
    {
        show_app(cx);
    }
}

/// Tells whether the main window has the keyboard, so a reply read there is not marked unread.
pub fn main_window_active(active: bool, cx: &mut App) {
    if cx.has_global::<MenuBar>() {
        cx.global_mut::<MenuBar>().main_in_front = active;
        refresh_look(cx);
    }
}

/// Quit with no window of the app in front: the main window still asks about unsaved changes.
/// `false` when there is nothing to ask, or it was asked and has no answer.
pub fn quit(cx: &mut App) -> bool {
    if !cx.has_global::<MenuBar>() || cx.global::<MenuBar>().asked_to_quit {
        return false;
    }
    cx.global_mut::<MenuBar>().asked_to_quit = true;
    in_main_window(&Quit, cx)
}

/// Hands an action to the main window, which may be hidden.
fn in_main_window(action: &dyn Action, cx: &mut App) -> bool {
    let Some(main) = cx.try_global::<MenuBar>().map(|bar| bar.main) else {
        return false;
    };
    let action = action.boxed_clone();
    main.update(cx, |_, window, cx| window.dispatch_action(action, cx))
        .is_ok()
}

/// An action chosen in the panel or the icon's menu, for the app's window to carry out in front.
fn in_app(action: &dyn Action, cx: &mut App) {
    if in_main_window(action, cx) {
        show_app(cx);
    }
}

#[cfg(target_os = "macos")]
fn control_changed(cx: &mut App) {
    let active = native::controlling();
    theme::sync_reduce_motion(cx);
    let animate = active && theme::motion_allowed(cx);
    let bar = cx.global_mut::<MenuBar>();
    bar.wave = None;
    let Some(icon) = &bar.icon else { return };
    icon.set_phase(if active { 1 } else { 0 });
    if animate {
        let task = cx.spawn(async move |cx| {
            for phase in [2, 3, 2, 1].into_iter().cycle() {
                cx.background_executor().timer(theme::MOTION_PANEL).await;
                cx.update(|cx| {
                    if let Some(icon) = cx.try_global::<MenuBar>().and_then(|bar| bar.icon.as_ref())
                    {
                        icon.set_phase(phase);
                    }
                });
            }
        });
        cx.global_mut::<MenuBar>().wave = Some(task);
    }
}

fn answer(event: Event, cx: &mut AsyncApp) {
    match event {
        #[cfg(target_os = "macos")]
        Event::ControlChanged => cx.update(control_changed),
        Event::Pressed(at) => {
            let (open, closed_it) = cx.update(|cx| {
                let bar = cx.global_mut::<MenuBar>();
                let closed = bar.closed_by_press.take();
                (
                    bar.open.is_some(),
                    closed.is_some_and(|at| at.elapsed() < SAME_PRESS),
                )
            });
            if open {
                close_panel(cx);
                cx.update(|cx| cx.global_mut::<MenuBar>().closed_by_press = None);
            } else if !closed_it {
                open_panel(at, cx);
            }
        }
        Event::Released => cx.update(|cx| {
            let bar = cx.global::<MenuBar>();
            if let Some(icon) = &bar.icon {
                icon.set_open(bar.open.is_some());
            }
        }),
        Event::HotKey => {
            if cx.update(|cx| cx.global::<MenuBar>().open.is_some()) {
                close_panel(cx);
            } else {
                open_panel(None, cx);
            }
        }
        Event::ClickedAway | Event::MenuOpens => close_panel(cx),
        Event::CameToFront => {
            let native = cx.update(|cx| {
                let bar = cx.global::<MenuBar>();
                let main = bar.open.is_none().then_some(bar.main)?;
                main.update(cx, |_, window, _| NativeWindow::of(window))
                    .ok()?
            });
            if let Some(native) = native {
                native.take_free_keys();
            }
        }
        Event::IconMoved => cx.update(|cx| {
            let bar = cx.global_mut::<MenuBar>();
            let (Some(open), Some(icon)) = (&mut bar.open, &bar.icon) else {
                return;
            };
            let now = icon.frame();
            if let (Some(was), Some(now)) = (open.icon, now) {
                open.spot.icon.x += now.x - was.x;
                open.spot.icon.width = now.width;
            }
            open.icon = now;
            let anchor = open.anchor();
            let view = bar.panel.as_ref().map(|panel| panel.view.clone());
            if let Some(view) = view {
                view.update(cx, |view, cx| view.point_at(anchor, cx));
            }
        }),
        Event::Chosen(choice) => cx.update(|cx| match choice {
            Choice::Open => show_app(cx),
            Choice::Settings => in_app(&OpenSettings, cx),
            Choice::Quit => {
                if !quit(cx) {
                    cx.quit();
                }
            }
        }),
    }
}

fn open_panel(at: Option<Spot>, cx: &mut AsyncApp) {
    let Some((place, window)) = cx.update(|cx| ready_panel(at, cx)) else {
        return;
    };
    place.take();
    place.native.show_with_keys();
    cx.update(|cx| {
        let view = cx
            .global::<MenuBar>()
            .panel
            .as_ref()
            .map(|panel| panel.view.clone());
        let _ = window.update(cx, |_, window, cx| {
            if let Some(view) = view {
                view.update(cx, |view, cx| {
                    view.unfold(cx);
                    view.focus(window, cx);
                });
            }
        });
    });
}

/// Reads what the panel shows again, lays it out unseen to know its height, and marks it open.
fn ready_panel(at: Option<Spot>, cx: &mut App) -> Option<(Place, AnyWindowHandle)> {
    let bar = cx.try_global::<MenuBar>()?;
    let spot = at.or_else(|| bar.icon.as_ref()?.spot())?;
    let app_state = bar.app_state.clone();
    let events = bar.events.clone();
    let stale = bar
        .usage_read
        .is_none_or(|read| read.elapsed() >= USAGE_AGE);
    if bar.panel.is_none() {
        let panel = make_panel(app_state.clone(), cx)?;
        cx.global_mut::<MenuBar>().panel = Some(panel);
    }
    app_state.update(cx, |state, cx| {
        state.menu_bar = Watch::Panel;
        state.refresh_agents(cx);
        state.refresh_work(cx);
        state.refresh_needs_you(cx);
        if stale {
            state.refresh_usage(cx);
        }
    });
    let bar = cx.global_mut::<MenuBar>();
    if stale {
        bar.usage_read = Some(Instant::now());
    }
    if let Some(icon) = &bar.icon {
        icon.set_open(true);
    }
    let open = Open {
        spot,
        left: spot.panel(points(PANEL_WIDTH), 0.0).x,
        icon: bar.icon.as_ref().and_then(StatusItem::frame),
        _click_away: ClickAway::watch(events),
    };
    let anchor = open.anchor();
    bar.open = Some(open);
    let unread = bar.unread.get();
    let panel = bar.panel.as_ref()?;
    let (window, view) = (panel.window, panel.view.clone());
    refresh_look(cx);
    view.update(cx, |view, cx| {
        view.opens(px(spot.height_left() as f32), unread, cx);
        view.point_at(anchor, cx);
    });
    // The first time says how tall it is, and the second draws it so.
    for _ in 0..2 {
        window
            .update(cx, |_, window, cx| window.draw(cx).clear(cx))
            .ok()?;
    }
    Some((Place::now(cx)?, window))
}

/// Where the open panel's window belongs, with room for its sheet, and the look of the sheet.
struct Place {
    native: NativeWindow,
    glass: Option<Glass>,
    at: Rect,
    outline: Outline,
    dark: bool,
}

impl Place {
    fn now(cx: &App) -> Option<Self> {
        let bar = cx.try_global::<MenuBar>()?;
        let (open, panel) = (bar.open.as_ref()?, bar.panel.as_ref()?);
        let view = panel.view.read(cx);
        let (window, sheet) = (window_size(view.fits()), shape::sheet_origin());
        let (top, height) = (open.spot.panel_top(), points(window.height));
        Some(Self {
            native: panel.native.clone(),
            glass: panel.glass.clone(),
            at: Rect {
                x: open.left - points(sheet.x),
                y: top + points(sheet.y) - height,
                width: points(window.width),
                height,
            },
            outline: view.glass(),
            dark: cx.rush_theme().is_dark,
        })
    }

    fn take(&self) {
        self.native.undress();
        self.native.place(self.at);
        if let Some(glass) = &self.glass {
            glass.lie_under(&self.native, self.dark);
            glass.take_shape(&self.outline);
        }
    }
}

/// The sheet of glass follows what is drawn on it.
fn shape(outline: &Outline, cx: &App) {
    let panel = cx
        .try_global::<MenuBar>()
        .and_then(|bar| bar.panel.as_ref());
    if let Some(glass) = panel.and_then(|panel| panel.glass.as_ref()) {
        glass.take_shape(outline);
    }
}

fn make_panel(app_state: Entity<AppState>, cx: &mut App) -> Option<Panel> {
    let glass = Glass::offered();
    let on_glass = glass.is_some();
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            window_size(panel::FIRST_HEIGHT),
            cx,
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
    let mut made = None;
    let window = cx
        .open_window(options, |window, cx| {
            let view = cx.new(|cx| PanelView::new(app_state, on_glass, window, cx));
            made = Some((view.clone(), NativeWindow::of(window)));
            cx.new(|cx| {
                Root::new(view, window, cx)
                    .bg(gpui::transparent_black())
                    .font_weight(crate::fonts::UI_BODY_WEIGHT)
                    .font_features(crate::fonts::ui_font_features())
            })
        })
        .inspect_err(|err| log::error!("Could not make the menu bar panel: {err:#}"))
        .ok()?;
    let (view, native) = made?;
    let native = native?;
    native.become_panel();
    Some(Panel {
        window: window.into(),
        view,
        native,
        glass,
    })
}

fn close_panel(cx: &mut AsyncApp) {
    let native = cx.update(|cx| {
        let bar = cx.try_global::<MenuBar>()?;
        bar.open.as_ref()?;
        let panel = bar.panel.as_ref()?;
        let (view, native) = (panel.view.clone(), panel.native.clone());
        bar.app_state.clone().update(cx, |state, _| {
            state.menu_bar = Watch::Icon;
        });
        let bar = cx.global_mut::<MenuBar>();
        bar.open = None;
        let closed_at = Instant::now();
        bar.closed_at = Some(closed_at);
        bar.closed_by_press = Some(closed_at);
        if let Some(icon) = &bar.icon {
            icon.set_open(false);
        }
        view.update(cx, |view, cx| view.closes(cx));
        Some((native, closed_at, theme::motion_allowed(cx)))
    });
    let Some((native, closed_at, folds)) = native else {
        return;
    };
    if !folds {
        native.hide();
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(theme::FOLDED).await;
        // Opened again meanwhile, it unfolds from where it was.
        let stays_closed = cx.update(|cx| {
            let bar = cx.try_global::<MenuBar>();
            bar.is_some_and(|bar| bar.open.is_none() && bar.closed_at == Some(closed_at))
        });
        if stays_closed {
            native.hide();
        }
    })
    .detach();
}

/// Puts the panel away: Escape, ⌘W, or the keyboard went to another window.
fn dismiss(cx: &mut App) {
    cx.spawn(async move |cx| close_panel(cx)).detach();
}

/// The panel's content grew or shrank: its window follows, still hanging from the icon.
fn fit(cx: &mut App) {
    cx.spawn(async move |cx| {
        if let Some(place) = cx.update(|cx| Place::now(cx)) {
            place.take();
        }
    })
    .detach();
}

/// Works out the icon again and changes it only when it looks different.
fn refresh_look(cx: &mut App) {
    let Some(bar) = cx.try_global::<MenuBar>().filter(|bar| bar.icon.is_some()) else {
        return;
    };
    let state = bar.app_state.read(cx);
    let on_dinos_chat = state.active_section == NavSection::Chat
        && state
            .active_bot_id
            .as_deref()
            .is_none_or(|bot| bot == "main");
    let looking = bar.open.is_some() || bar.main_in_front && !bar.main_hidden && on_dinos_chat;
    let chat = state.messages_loaded.then(|| {
        (
            state.active_conversation_id.clone(),
            model::newest_reply(&state.messages).map(str::to_owned),
        )
    });
    let app_state = bar.app_state.clone();
    let bar = cx.global_mut::<MenuBar>();
    let unread = match chat {
        Some((conversation, newest)) => {
            bar.unread.update(&conversation, newest.as_deref(), looking)
        }
        None => bar.unread.get(),
    };
    let look = model::look(app_state.read(cx), unread);
    let bar = cx.global_mut::<MenuBar>();
    if bar.look.as_ref() != Some(&look)
        && let Some(icon) = &bar.icon
    {
        icon.show(&look);
        bar.look = Some(look);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAPTOP: Rect = Rect {
        x: 0.0,
        y: 80.0,
        width: 1440.0,
        height: 780.0,
    };

    fn icon(x: f64, room: Rect) -> Spot {
        Spot {
            icon: Rect {
                x,
                y: room.top(),
                width: 34.0,
                height: 24.0,
            },
            room,
        }
    }

    // Failure cases: a panel cut by an edge of the display, over the menu bar or the Dock, or
    // drawn on the wrong display.
    #[test]
    fn the_panel_hangs_from_the_icon_and_stays_on_its_display() {
        let middle = icon(700.0, LAPTOP).panel(380.0, 400.0);
        assert_eq!(middle.x + middle.width / 2.0, 717.0);
        assert_eq!(middle.top(), LAPTOP.top() - 12.0);
        assert_eq!(middle.height, 400.0);

        let right = icon(1400.0, LAPTOP).panel(380.0, 400.0);
        assert_eq!(right.right(), LAPTOP.right() - PANEL_EDGE);
        let left = icon(4.0, LAPTOP).panel(380.0, 400.0);
        assert_eq!(left.x, PANEL_EDGE);

        // A display to the left of the main one, and a panel taller than there is room for.
        let side = Rect {
            x: -1920.0,
            y: 200.0,
            width: 1920.0,
            height: 500.0,
        };
        let spot = icon(-60.0, side);
        let tall = spot.panel(380.0, 900.0);
        assert_eq!(tall.right(), -PANEL_EDGE);
        assert_eq!(tall.y, side.y + PANEL_EDGE);
        assert_eq!(tall.height, spot.height_left());

        // An icon that another app keeps out of sight above the display.
        let hidden = Spot {
            icon: Rect {
                y: LAPTOP.top() + 900.0,
                ..icon(700.0, LAPTOP).icon
            },
            room: LAPTOP,
        };
        assert_eq!(hidden.panel(380.0, 400.0).top(), LAPTOP.top() - 12.0);
    }

    // Failure case: the shortcut opens the panel on the other display, too far under its menu bar.
    #[test]
    fn the_icon_hangs_at_the_same_place_in_the_menu_bar_of_another_display() {
        let laptop = Rect {
            y: 0.0,
            height: 900.0,
            ..LAPTOP
        };
        let wide = Rect {
            x: 1440.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let room = Rect {
            height: 1055.0,
            ..wide
        };
        let there = icon(1300.0, LAPTOP).on_display(laptop, wide, room);
        assert_eq!(there.icon.x, wide.right() - 140.0);
        assert_eq!(there.panel_top(), room.top() - 12.0);
    }

    #[test]
    fn the_menu_ends_with_quit_and_names_what_opens_a_window() {
        let labels: Vec<&str> = MENU.iter().flatten().map(|(_, label)| *label).collect();
        assert_eq!(labels, ["Open RushDino", "Settings…", "Quit RushDino"]);
    }
}
