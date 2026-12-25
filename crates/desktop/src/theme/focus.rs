//! Focus marks. The keyboard needs to see where it is; the pointer already knows. So a press
//! never moves focus onto a control, a control marks focus only for the keyboard, and a text
//! field, which does take focus from a press, shows its caret and one neutral edge.

use gpui::{
    App, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_base::{Switch, SwitchThumb, SwitchTrack};
use gpui_component::{Sizable as _, ThemeStyled as _, checkbox::Checkbox, tooltip::Tooltip};

use super::{
    DISABLED_OPACITY, RADIUS_PILL, RushTheme, TYPE_SECONDARY, TypeScale as _, slide_value,
};

/// A row, card or link of our own that Tab reaches. GPUI would also focus it on a press, and the
/// next key (Esc closing the dialog that press opened, a shortcut) would then light its focus
/// mark, so a press is kept from focusing it, as the crate's buttons do. Pair with
/// `.focus_visible(..)`.
pub trait KeyboardStop: InteractiveElement + Sized {
    /// A press leaves focus where it is.
    fn keyboard_stop(self) -> Self {
        self.tab_index(0)
            .on_any_mouse_down(|_, window, _| window.prevent_default())
    }

    /// For a page that answers keys itself: a press gives focus to the page's own `handle`, so
    /// Esc and shortcuts reach it and a search field lets go.
    fn keyboard_stop_on(self, handle: &FocusHandle) -> Self {
        let handle = handle.clone();
        self.tab_index(0).on_any_mouse_down(move |_, window, cx| {
            window.focus(&handle, cx);
            window.prevent_default();
        })
    }
}

impl<T: InteractiveElement> KeyboardStop for T {}

/// A box to tick in a form, with its label in the form's text size.
pub fn checkbox(id: impl Into<ElementId>) -> Checkbox {
    Checkbox::new(id).small().type_size(TYPE_SECONDARY)
}

const SWITCH_WIDTH: Pixels = px(40.0);
const SWITCH_HEIGHT: Pixels = px(18.0);
const SWITCH_THUMB: Pixels = px(24.0);
const SWITCH_INSET: Pixels = px(2.0);

/// An on/off switch, the one size and colour. See [`toggle`].
#[derive(IntoElement)]
pub struct Toggle {
    id: ElementId,
    checked: bool,
    disabled: bool,
    tooltip: Option<SharedString>,
    label: Option<SharedString>,
    on_change: Option<ChangeHandler>,
    rush: RushTheme,
}

type ChangeHandler = Box<dyn Fn(&bool, &mut Window, &mut App)>;

/// The switch every setting uses, long and with a wide thumb as macOS draws it. Name it with
/// [`Toggle::accessibility_label`] when no text beside it does.
pub fn toggle(id: impl Into<ElementId>, rush: &RushTheme) -> Toggle {
    Toggle {
        id: id.into(),
        checked: false,
        disabled: false,
        tooltip: None,
        label: None,
        on_change: None,
        rush: *rush,
    }
}

impl Toggle {
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// The value the person asked for; the owner stores it and notifies.
    pub fn on_change(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Box::new(handler));
        self
    }
}

impl RenderOnce for Toggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = self.rush;
        let focus: FocusHandle = window
            .use_keyed_state(self.id.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let marked = window.last_input_was_keyboard() && focus.is_focused(window);
        let travel = f32::from(SWITCH_WIDTH - SWITCH_THUMB - SWITCH_INSET * 2.0);
        let along = slide_value(
            SharedString::from(format!("{:?}-thumb", self.id)),
            if self.checked { travel } else { 0.0 },
            window,
            cx,
        );
        let track = SwitchTrack::new((self.id.clone(), "track"))
            .checked(self.checked)
            .disabled(self.disabled)
            .w(SWITCH_WIDTH)
            .h(SWITCH_HEIGHT)
            .flex_shrink_0()
            .rounded(RADIUS_PILL)
            .bg(if self.checked {
                rush.accent
            } else {
                rush.border_strong
            })
            .when(marked, |track| track.focus_ring_style(window, cx))
            .child(
                SwitchThumb::new(self.checked)
                    .absolute()
                    .top(SWITCH_INSET)
                    .left(SWITCH_INSET + px(along))
                    .w(SWITCH_THUMB)
                    .h(SWITCH_HEIGHT - SWITCH_INSET * 2.0)
                    .rounded(RADIUS_PILL)
                    .bg(gpui::white())
                    .shadow(rush.shadow_control()),
            )
            .when_some(self.tooltip, |track, text| {
                track.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
            });
        // A press neither takes focus nor marks it.
        div()
            .flex_none()
            .when(self.disabled, |this| this.opacity(DISABLED_OPACITY))
            .capture_any_mouse_down(|_, window, _| window.prevent_default())
            .child(
                Switch::new(self.id)
                    .checked(self.checked)
                    .disabled(self.disabled)
                    .track_focus(&focus)
                    .tab_index(0)
                    .when_some(self.label, |this, label| this.accessibility_label(label))
                    .when_some(self.on_change, |this, change| {
                        this.on_change(move |next, _, window, cx| change(&next, window, cx))
                    })
                    .child(track),
            )
    }
}

#[cfg(all(test, feature = "visual-snapshot"))]
mod tests {
    use gpui::{Context, Modifiers, MouseButton, Render, TestAppContext, point, px};

    use super::*;

    struct Probe {
        page: FocusHandle,
        search: FocusHandle,
        on: bool,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let rush = RushTheme::light();
            div()
                .size_full()
                .track_focus(&self.page)
                .child(div().h(px(40.0)).track_focus(&self.search))
                .child(div().id("row").h(px(40.0)).keyboard_stop())
                .child(
                    div()
                        .id("page-row")
                        .h(px(40.0))
                        .keyboard_stop_on(&self.page),
                )
                .child(
                    toggle("toggle", &rush)
                        .checked(self.on)
                        .on_change(cx.listener(|this, on: &bool, _, cx| {
                            this.on = *on;
                            cx.notify();
                        })),
                )
        }
    }

    // Failure cases: the thumb leaves its track, or is no farther from one end than the other.
    #[test]
    fn a_switch_holds_its_thumb_as_far_from_both_ends() {
        let travel = SWITCH_WIDTH - SWITCH_THUMB - SWITCH_INSET * 2.0;
        assert!(travel > SWITCH_THUMB / 3.0, "on and off lie apart");
        assert_eq!(
            SWITCH_INSET + travel + SWITCH_THUMB + SWITCH_INSET,
            SWITCH_WIDTH
        );
        assert!(SWITCH_THUMB > SWITCH_HEIGHT - SWITCH_INSET * 2.0);
    }

    // Failure cases: a press moves focus onto a row or a switch (the next key then outlines it),
    // a press on a page's row leaves the page deaf to keys, or Tab no longer reaches them.
    #[gpui::test]
    fn a_press_never_focuses_a_control_but_tab_reaches_it(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
        });
        let (probe, cx) = cx.add_window_view(|_, cx| Probe {
            page: cx.focus_handle(),
            search: cx.focus_handle(),
            on: false,
        });
        let (page, search) = probe.read_with(cx, |p, _| (p.page.clone(), p.search.clone()));
        cx.update(|window, cx| window.focus(&search, cx));
        cx.run_until_parked();

        let mut press = |y: f32| {
            cx.simulate_mouse_down(point(px(10.0), px(y)), MouseButton::Left, Modifiers::none());
            cx.simulate_mouse_up(point(px(10.0), px(y)), MouseButton::Left, Modifiers::none());
            cx.run_until_parked();
            cx.update(|window, _| (search.is_focused(window), page.is_focused(window)))
        };
        assert_eq!(press(60.0), (true, false), "a plain row leaves focus alone");
        assert_eq!(press(130.0), (true, false), "so does a switch");
        assert_eq!(
            press(100.0),
            (false, true),
            "a page's row hands it to the page"
        );
        assert!(
            probe.read_with(cx, |p, _| p.on),
            "the switch still answers the press"
        );

        // The page itself is no Tab stop, so each Tab lands on the next control.
        for control in ["the row", "the page's row", "the switch"] {
            cx.update(|window, cx| window.focus_next(cx));
            cx.run_until_parked();
            cx.update(|window, cx| {
                assert!(window.focused(cx).is_some(), "{control}");
                assert!(!page.is_focused(window), "{control}");
            });
        }
    }
}
