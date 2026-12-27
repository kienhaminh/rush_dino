//! A round button that stands alone over a page, in its header row. On a Mac with glass it is
//! AppKit's own glass button, laid over the one the page draws: the page keeps its place, the
//! keyboard and what a screen reader hears, and the system draws the glass and answers the mouse.
//! While something covers the button or the keyboard is on it, and wherever there is no glass, the
//! one in the page is seen, on its opaque capsule.

use std::rc::Rc;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use gpui::{
    App, Bounds, ClickEvent, Context, FocusHandle, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, Size, Styled as _, Task, Window, canvas, div,
    prelude::FluentBuilder as _,
};
use gpui_component::{Icon, WindowExt as _};
use gpui_kit_assets::IconName;

use super::{ActiveRushTheme as _, GLASS_BOX_REST, ICON_LG, icon_button, toolbar_group};

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
use mac as system;

#[cfg(not(any(target_os = "macos", all(test, feature = "visual-snapshot"))))]
mod elsewhere;
#[cfg(not(any(target_os = "macos", all(test, feature = "visual-snapshot"))))]
use elsewhere as system;

#[cfg(all(test, feature = "visual-snapshot", not(target_os = "macos")))]
mod pretended;
#[cfg(all(test, feature = "visual-snapshot", not(target_os = "macos")))]
use pretended as system;
#[cfg(all(test, feature = "visual-snapshot", not(target_os = "macos")))]
mod tests;

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

/// See [`glass_button`].
#[derive(IntoElement)]
pub struct GlassButton {
    id: SharedString,
    icon: IconName,
    label: SharedString,
    toggled: Option<bool>,
    act: Act,
}

/// The button of a header row that belongs to no group. `label` is what it does, for its tooltip
/// and for a screen reader.
pub fn glass_button(
    id: impl Into<SharedString>,
    icon: IconName,
    label: impl Into<SharedString>,
    act: impl Fn(&mut Window, &mut App) + 'static,
) -> GlassButton {
    GlassButton {
        id: id.into(),
        icon,
        label: label.into(),
        toggled: None,
        act: Rc::new(act),
    }
}

impl GlassButton {
    /// It turns something on and off, which is on now.
    pub fn toggled(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }
}

impl RenderOnce for GlassButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            icon,
            label,
            toggled,
            act,
        } = self;
        // This button already has its own AppKit bezel.
        let rush = super::RushTheme {
            native_toolbar: false,
            ..*cx.rush_theme()
        };
        let button = icon_button(id.clone())
            .p_0()
            .accessibility_label(label.clone())
            .when_some(toggled, |button, on| button.toggled(on))
            .child(Icon::new(icon).size(ICON_LG))
            .on_click({
                let act = act.clone();
                move |_: &ClickEvent, window, cx| act(window, cx)
            });
        // Without the state that is kept for it, the system's button goes.
        if !system::has_glass(cx) {
            return div().child(toolbar_group([button.tooltip(label)], &rush));
        }
        let stand =
            window.use_keyed_state(SharedString::from(format!("{id}-glass")), cx, |_, cx| {
                cx.on_release(Stand::leave).detach();
                Stand::new(cx)
            });
        let keys = stand.read(cx).keys.clone();
        let covered = keys.is_focused(window)
            || window.has_active_dialog(cx)
            || window.has_active_sheet(cx)
            || !window.notifications(cx).is_empty();
        let up = stand.read(cx).up && !covered;
        // The pointer is told what the button does once: by the one that is seen.
        let button = button
            .track_focus(&keys)
            .when(!up, |button| button.tooltip(label.clone()));
        div()
            .relative()
            .child(toolbar_group([button], &rush).when(up, |unseen| unseen.opacity(0.0)))
            .child(
                canvas(
                    move |place, window, cx| {
                        let now = Look {
                            place,
                            room: window.viewport_size(),
                            icon,
                            label,
                            dark: rush.is_dark,
                        };
                        stand.update(cx, |stand, cx| stand.follow(now, covered, act, window, cx));
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }
}

/// The button as the page last showed it.
#[derive(Clone, Debug, PartialEq)]
struct Look {
    place: Bounds<Pixels>,
    /// The page's own size.
    room: Size<Pixels>,
    icon: IconName,
    label: SharedString,
    dark: bool,
}

/// What the page keeps of its button from one frame to the next.
struct Stand {
    native: Option<Rc<system::Native>>,
    look: Option<Look>,
    covered: bool,
    /// The button on the glass is the one that is seen.
    up: bool,
    /// Runs while what covered the button is on its way out.
    rest: Option<Task<()>>,
    presses: Option<Task<()>>,
    keys: FocusHandle,
    act: Option<Act>,
}

impl Stand {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            native: None,
            look: None,
            covered: false,
            up: false,
            rest: None,
            presses: None,
            keys: cx.focus_handle().tab_stop(true),
            act: None,
        }
    }

    /// Called as the page lays itself out, when nothing can be notified yet.
    fn follow(
        &mut self,
        now: Look,
        covered: bool,
        act: Act,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.act = Some(act);
        let uncovered = std::mem::replace(&mut self.covered, covered) && !covered;
        let changed = self.look.as_ref() != Some(&now);
        self.look = Some(now);
        if covered {
            self.rest = None;
            if std::mem::take(&mut self.up) {
                self.settle(cx);
            }
            return;
        }
        if self.native.is_none() {
            let (pressed, presses) = unbounded();
            self.native = system::Native::new(window, pressed, cx).map(Rc::new);
            self.presses = Some(Self::listen(presses, window, cx));
        }
        if uncovered {
            self.rest = Some(cx.spawn(async move |stand, cx| {
                cx.background_executor().timer(GLASS_BOX_REST).await;
                let _ = stand.update(cx, |stand, cx| {
                    stand.rest = None;
                    stand.settle(cx);
                });
            }));
            return;
        }
        if self.rest.is_none() && (changed || !self.up) {
            self.settle(cx);
        }
    }

    /// Lays the system's button where the page has its own, or takes it out of sight. AppKit may
    /// call gpui back meanwhile, so this happens between two updates.
    fn settle(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |stand, cx| {
            let now = stand.read_with(cx, |stand, _| {
                let look = stand.look.clone().filter(|_| !stand.covered);
                Some((stand.native.clone()?, look))
            });
            let Ok(Some((native, look))) = now else {
                return;
            };
            let Some(look) = look else {
                return native.hide();
            };
            native.lie(&look);
            // The page's own goes unseen once the other one is there.
            let _ = stand.update(cx, |stand, cx| {
                if !stand.covered && !std::mem::replace(&mut stand.up, true) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn listen(
        mut presses: UnboundedReceiver<()>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        let page = window.window_handle();
        cx.spawn(async move |stand, cx| {
            while presses.next().await.is_some() {
                let act = stand.read_with(cx, |stand, _| stand.act.clone());
                let Ok(Some(act)) = act else {
                    continue;
                };
                let _ = page.update(cx, |_, window, cx| act(window, cx));
            }
        })
    }

    /// The page went on without the button.
    fn leave(&mut self, cx: &mut App) {
        if let Some(native) = self.native.take() {
            cx.spawn(async move |_| native.leave()).detach();
        }
    }
}
