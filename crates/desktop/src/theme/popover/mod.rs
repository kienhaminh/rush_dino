//! A popover: a few related choices or facts that a button opens beside itself. On a Mac with
//! glass it is a small window of its own on a sheet of it, for only the system can draw what
//! shines through; elsewhere it floats over the page on the raised surface. It goes when the
//! user turns to anything else, so it never holds work that would be lost.

use std::rc::Rc;

use gpui::{
    Anchor, AnimationExt as _, AnyElement, AnyWindowHandle, App, IntoElement, ParentElement as _,
    RenderOnce, SharedString, Styled as _, Window, div,
};

use super::{
    ActiveRushTheme as _, POPOVER_TRAVEL, RushTheme, ThemeButton, motion_allowed, popover_entrance,
    sheet_surface,
};

#[cfg(target_os = "macos")]
mod mac;

type Content = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type OnOpenChange = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Popover {
    id: SharedString,
    button: ThemeButton,
    anchor: Anchor,
    /// Whether it is open, kept by somebody else, who is told when that has to change.
    kept: Option<(bool, OnOpenChange)>,
    content: Content,
}

/// A popover whose state is known, for whoever shows it.
struct Settled {
    id: SharedString,
    button: ThemeButton,
    anchor: Anchor,
    open: bool,
    told: OnOpenChange,
    content: Content,
}

impl Popover {
    /// `content` brings its own width and padding but no surface, and takes its colors from
    /// [`popover_theme`].
    pub fn new(
        id: impl Into<SharedString>,
        button: ThemeButton,
        content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            button,
            anchor: Anchor::TopLeft,
            kept: None,
            content: Rc::new(content),
        }
    }

    /// The popover's own corner or side that meets the button: with `BottomRight` it stands above
    /// the button and ends where the button does.
    pub fn anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    /// For a popover that something else also opens or closes. `on_open_change` tells when the
    /// user does, with the window that `content` is drawn in when it opens.
    pub fn open(
        mut self,
        open: bool,
        on_open_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.kept = Some((open, Rc::new(on_open_change)));
        self
    }

    fn settle(self, window: &mut Window, cx: &mut App) -> Settled {
        let Self {
            id,
            button,
            anchor,
            kept,
            content,
        } = self;
        let (open, told) = kept.unwrap_or_else(|| {
            let kept = SharedString::from(format!("{id}-open"));
            let kept = window.use_keyed_state(kept, cx, |_, _| false);
            let open = *kept.read(cx);
            let told: OnOpenChange = Rc::new(move |open, _, cx| {
                kept.update(cx, |kept, cx| {
                    *kept = *open;
                    cx.notify();
                });
            });
            (open, told)
        });
        Settled {
            id,
            button,
            anchor,
            open,
            told,
            content,
        }
    }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let popover = self.settle(window, cx);
        #[cfg(target_os = "macos")]
        if crate::platform::vibrancy::floats_on_glass(cx) {
            return mac::popover(popover, window, cx);
        }
        let Settled {
            id,
            button,
            anchor,
            open,
            told,
            content,
        } = popover;
        let rush = *cx.rush_theme();
        gpui_component::popover::Popover::new(id)
            .anchor(anchor)
            .appearance(false)
            .open(open)
            .on_open_change(move |open, window, cx| told(open, window, cx))
            .trigger(button)
            .content(move |_, window, cx| {
                let surface = sheet_surface(div(), &rush).child(content(window, cx));
                if !motion_allowed(cx) {
                    return surface.into_any_element();
                }
                surface
                    .with_animation("popover-enter", popover_entrance(), |surface, t| {
                        surface
                            .relative()
                            .top(POPOVER_TRAVEL * (1.0 - t))
                            .opacity(t)
                    })
                    .into_any_element()
            })
            .into_any_element()
    }
}

/// The colors for what is drawn in this window: tints on a popover's glass, the app's own
/// anywhere else.
pub fn popover_theme(window: &Window, cx: &App) -> RushTheme {
    let rush = *cx.rush_theme();
    if behind(window.window_handle(), cx) == window.window_handle() {
        rush
    } else {
        rush.on_glass()
    }
}

/// The window that a popover belongs to, or the window itself when it is not a popover's.
pub fn behind(window: AnyWindowHandle, _cx: &App) -> AnyWindowHandle {
    #[cfg(target_os = "macos")]
    if let Some(page) = mac::page_of(window, _cx) {
        return page;
    }
    window
}

/// Does what a popover's button asks for in the page behind it, for a dialog or a question: the
/// popover is gone before either has an answer.
pub fn in_page(
    window: &mut Window,
    cx: &mut App,
    act: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let page = behind(window.window_handle(), cx);
    if page == window.window_handle() {
        return act(window, cx);
    }
    cx.defer(move |cx| {
        let _ = page.update(cx, |_, window, cx| {
            window.activate_window();
            act(window, cx);
        });
    });
}
