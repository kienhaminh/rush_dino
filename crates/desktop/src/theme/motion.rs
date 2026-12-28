//! Smooth pointer and hover transitions for RushDino desktop controls.
//!
//! GPUI's built-in `.hover(...)` and `.active(...)` swap styles in a single frame. The primitives
//! here track pointer state with `window.use_keyed_state` and sample `gpui_base::motion` with
//! [`crate::theme::interaction_policy`] (timing in `animation.rs`) while
//! [`crate::theme::motion_allowed`] is true. Under Reduce Motion and in `visual-snapshot`
//! screenshot builds, targets resolve immediately with zero animation frames.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, Empty, Hsla, InteractiveElement, Interactivity,
    IntoElement, MouseButton, ParentElement, Pixels, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement, StyleRefinement, Styled, Window, div, prelude::FluentBuilder as _,
    px,
};
use gpui_base::motion::{Interpolate, TransitionId, transition};
use gpui_component::{
    Disableable, Icon, Sizable, Size,
    button::{Button, ButtonCustomVariant, ButtonRounded, ButtonVariant, ButtonVariants},
};

use super::{
    BUTTON_TEXT, at_once, choice_slide, interaction_policy, motion_allowed, panel_slide,
    panel_text, panel_unfold, part_reveal,
};

/// Color wrapper interpolating in sRGBA rather than HSLA so transitions between neutral grays and
/// saturated accents never sweep through unrelated hues, and transparent endpoints never fade
/// through black.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SmoothColor(pub Hsla);

impl Interpolate for SmoothColor {
    fn interpolate(&self, target: &Self, progress: f32) -> Self {
        let t = progress.clamp(0.0, 1.0);
        let mut a: gpui::Rgba = self.0.into();
        let mut b: gpui::Rgba = target.0.into();
        if a.a <= f32::EPSILON && b.a > f32::EPSILON {
            a.r = b.r;
            a.g = b.g;
            a.b = b.b;
        } else if b.a <= f32::EPSILON && a.a > f32::EPSILON {
            b.r = a.r;
            b.g = a.g;
            b.b = a.b;
        }
        let lerp = |from: f32, to: f32| from + (to - from) * t;
        Self(
            gpui::Rgba {
                r: lerp(a.r, b.r),
                g: lerp(a.g, b.g),
                b: lerp(a.b, b.b),
                a: lerp(a.a, b.a),
            }
            .into(),
        )
    }
}

/// Smoothly interpolates `target` color with [`interaction_policy`], or snaps immediately when
/// motion is disabled (Reduce Motion or `visual-snapshot` builds).
pub fn transition_color(
    id: impl Into<TransitionId>,
    target: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Hsla {
    if !motion_allowed(cx) {
        return target;
    }
    transition(id, SmoothColor(target), interaction_policy(), window, cx).0
}

/// Smoothly interpolates `target` scalar (`0.0..=1.0`, opacity, etc.) with [`interaction_policy`].
pub fn transition_f32(
    id: impl Into<TransitionId>,
    target: f32,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    if !motion_allowed(cx) {
        return target;
    }
    transition(id, target, interaction_policy(), window, cx)
}

/// Slides a position or width to `target` when the choice it marks changes ([`choice_slide`]).
pub fn slide_value(
    id: impl Into<TransitionId>,
    target: f32,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    if !motion_allowed(cx) {
        return target;
    }
    transition(id, target, choice_slide(), window, cx)
}

/// [`slide_value`] while `follows`; until then the value is at its target at once.
pub fn follow_value(
    id: impl Into<TransitionId>,
    target: f32,
    follows: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    if !motion_allowed(cx) {
        return target;
    }
    let policy = if follows { choice_slide() } else { at_once() };
    transition(id, target, policy, window, cx)
}

/// How far the menu bar panel has unfolded from its icon ([`panel_unfold`]), and how much of its
/// text shows ([`panel_text`]): 0 folded, 1 open.
pub fn unfold_shares(open: bool, window: &mut Window, cx: &mut App) -> (f32, f32) {
    let target = if open { 1.0 } else { 0.0 };
    if !motion_allowed(cx) {
        return (target, target);
    }
    (
        transition("menu-bar-sheet", target, panel_unfold(open), window, cx),
        transition("menu-bar-text", target, panel_text(open), window, cx),
    )
}

/// How far something that comes and goes is in: 0 gone, 1 there, in between while it moves. What
/// is there when its page first shows is simply there. For the part under a row, use [`reveal`].
pub fn reveal_share(
    id: impl Into<TransitionId>,
    open: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let target = if open { 1.0 } else { 0.0 };
    if !motion_allowed(cx) {
        return target;
    }
    transition(id, target, part_reveal(), window, cx)
}

/// The part under a disclosure row: its height grows from the row while it fades in, and it
/// closes the same way. Nothing while closed, and the plain part once open, so nothing it holds
/// is clipped. Hand it the part whether `open` or not. Keep the row and its part in one column
/// without a gap, or the gap jumps when the part goes.
pub fn reveal(id: impl Into<SharedString>, open: bool, part: impl IntoElement) -> Reveal {
    Reveal {
        id: id.into(),
        open,
        part: part.into_any_element(),
    }
}

/// See [`reveal`].
#[derive(IntoElement)]
pub struct Reveal {
    id: SharedString,
    open: bool,
    part: AnyElement,
}

impl RenderOnce for Reveal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = ElementId::Name(self.id);
        let share = reveal_share((id.clone(), "reveal"), self.open, window, cx);
        if share <= 0.0 && !self.open {
            return Empty.into_any_element();
        }
        // The part is measured at rest too, so closing starts from the height it has. Until it
        // has been measured once, an opening part takes no room.
        let height = window.use_keyed_state((id.clone(), "height"), cx, |_, _| px(0.0));
        let moving = share < 1.0;
        let shown = *height.read(cx) * share;
        div()
            .on_children_prepainted(move |bounds, _, cx| {
                if let Some(part) = bounds.first() {
                    height.update(cx, |height, _| *height = part.size.height);
                }
            })
            .id(id)
            .w_full()
            .when(moving, |this| {
                this.flex_shrink_0().h(shown).overflow_hidden()
            })
            .child(div().w_full().opacity(share).child(self.part))
            .into_any_element()
    }
}

/// How much of a panel at the page's right edge is on screen: 0 closed, 1 open. Like the app
/// sidebar it slides on [`panel_slide`]; a panel that is open when its page first shows is
/// simply there.
pub fn side_panel_share(
    id: impl Into<TransitionId>,
    open: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let target = if open { 1.0 } else { 0.0 };
    if !motion_allowed(cx) {
        return target;
    }
    transition(id, target, panel_slide(), window, cx)
}

/// The width of a panel beside a page `page` wide: about a third of it, within what its rows
/// need and what keeps the page the larger part.
pub fn side_panel_width(page: Pixels) -> Pixels {
    (page * 0.34).clamp(px(340.0), px(400.0))
}

/// A panel `width` wide at the page's right edge with `share` of it on screen (see
/// [`side_panel_share`]). It keeps its width while it slides, so nothing inside it reflows.
pub fn side_panel(share: f32, width: Pixels, panel: impl IntoElement) -> Option<Div> {
    (share > 0.0).then(|| {
        div()
            .h_full()
            .flex_shrink_0()
            // At rest nothing is cut, so a panel over the page keeps its shadow.
            .when(share < 1.0, |this| this.overflow_hidden())
            .w(width * share.min(1.0))
            .child(div().w(width).h_full().child(panel))
    })
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PointerState {
    pub hovered: bool,
    pub pressed: bool,
}

fn pointer_key(id: &ElementId, suffix: &'static str) -> ElementId {
    ElementId::NamedChild(Arc::new(id.clone()), suffix.into())
}

fn attach_press_observers<E: InteractiveElement>(el: E, pointer: gpui::Entity<PointerState>) -> E {
    let down = pointer.clone();
    let up = pointer.clone();
    let out = pointer;
    el.capture_any_mouse_down(move |event, _, cx| {
        if event.button != MouseButton::Left {
            return;
        }
        down.update(cx, |state, cx| {
            if !state.pressed {
                state.pressed = true;
                cx.notify();
            }
        });
    })
    .capture_any_mouse_up(move |event, _, cx| {
        if event.button != MouseButton::Left {
            return;
        }
        up.update(cx, |state, cx| {
            if state.pressed {
                state.pressed = false;
                cx.notify();
            }
        });
    })
    .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
        out.update(cx, |state, cx| {
            if state.pressed {
                state.pressed = false;
                cx.notify();
            }
        });
    })
}

type HoverCallback = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(Clone, Copy, Default)]
struct ColorChannel {
    enabled: bool,
    hover: Option<Hsla>,
    active: Option<Hsla>,
}

impl ColorChannel {
    fn target(&self, rest: Hsla, hovered: bool, pressed: bool, disabled: bool) -> Hsla {
        if disabled {
            return rest;
        }
        if pressed {
            self.active.or(self.hover).unwrap_or(rest)
        } else if hovered {
            self.hover.unwrap_or(rest)
        } else {
            rest
        }
    }
}

/// Extension trait turning any `Stateful<Div>` (any `div().id(...)`, `h_flex().id(...)`, etc.)
/// into a [`SmoothDiv`] that animates background, text, and border color changes.
pub trait SmoothHoverExt: Sized {
    fn smooth(self) -> SmoothDiv;
}

impl SmoothHoverExt for Stateful<Div> {
    fn smooth(mut self) -> SmoothDiv {
        let id = self
            .interactivity()
            .element_id
            .clone()
            .expect("SmoothHoverExt::smooth requires an element id");
        SmoothDiv {
            id,
            inner: self,
            bg: ColorChannel::default(),
            text: ColorChannel::default(),
            border: ColorChannel::default(),
            disabled: false,
        }
    }
}

/// A `Stateful<Div>` wrapper that smoothly interpolates background, text, and border colors across
/// hover, press, and selection state changes.
#[derive(IntoElement)]
pub struct SmoothDiv {
    id: ElementId,
    inner: Stateful<Div>,
    bg: ColorChannel,
    text: ColorChannel,
    border: ColorChannel,
    disabled: bool,
}

impl SmoothDiv {
    pub fn hover_bg(mut self, color: Hsla) -> Self {
        self.bg.enabled = true;
        self.bg.hover = Some(color);
        self
    }

    pub fn active_bg(mut self, color: Hsla) -> Self {
        self.bg.enabled = true;
        self.bg.active = Some(color);
        self
    }

    /// Animate changes to the element's resting `.bg(...)` (such as selection toggles).
    pub fn transition_bg(mut self) -> Self {
        self.bg.enabled = true;
        self
    }

    pub fn hover_text(mut self, color: Hsla) -> Self {
        self.text.enabled = true;
        self.text.hover = Some(color);
        self
    }

    /// Animate changes to the element's resting `.text_color(...)`.
    pub fn transition_text(mut self) -> Self {
        self.text.enabled = true;
        self
    }

    pub fn hover_border(mut self, color: Hsla) -> Self {
        self.border.enabled = true;
        self.border.hover = Some(color);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl Styled for SmoothDiv {
    fn style(&mut self) -> &mut StyleRefinement {
        self.inner.style()
    }
}

impl InteractiveElement for SmoothDiv {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.inner.interactivity()
    }
}

impl StatefulInteractiveElement for SmoothDiv {}

impl ParentElement for SmoothDiv {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.inner.extend(elements);
    }
}

impl From<SmoothDiv> for AnyElement {
    fn from(div: SmoothDiv) -> Self {
        div.into_any_element()
    }
}

impl RenderOnce for SmoothDiv {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let has_hover_reaction =
            self.bg.hover.is_some() || self.text.hover.is_some() || self.border.hover.is_some();
        let has_active_reaction = self.bg.active.is_some();

        let pointer = if has_hover_reaction || has_active_reaction {
            Some(
                window.use_keyed_state(pointer_key(&self.id, "pointer"), cx, |_, _| {
                    PointerState::default()
                }),
            )
        } else {
            None
        };
        let state = pointer.as_ref().map(|p| *p.read(cx)).unwrap_or_default();

        if self.bg.enabled {
            let rest = self
                .inner
                .style()
                .background
                .as_ref()
                .and_then(|b| b.color())
                .and_then(|bg| bg.as_solid())
                .unwrap_or_else(gpui::transparent_black);
            let target = self
                .bg
                .target(rest, state.hovered, state.pressed, self.disabled);
            let color = transition_color((self.id.clone(), "smooth-bg"), target, window, cx);
            self.inner = self.inner.bg(color);
        }

        if self.text.enabled {
            let rest = self
                .inner
                .style()
                .text
                .color
                .unwrap_or_else(|| window.text_style().color);
            let target = self
                .text
                .target(rest, state.hovered, state.pressed, self.disabled);
            let color = transition_color((self.id.clone(), "smooth-fg"), target, window, cx);
            self.inner = self.inner.text_color(color);
        }

        if self.border.enabled {
            let rest = self
                .inner
                .style()
                .border_color
                .unwrap_or_else(gpui::transparent_black);
            let target = self
                .border
                .target(rest, state.hovered, state.pressed, self.disabled);
            let color = transition_color((self.id.clone(), "smooth-border"), target, window, cx);
            self.inner = self.inner.border_color(color);
        }

        if let Some(pointer) = pointer {
            if has_hover_reaction {
                let hover_state = pointer.clone();
                self.inner = self.inner.on_hover(move |hovered, _, cx| {
                    let entered = *hovered;
                    hover_state.update(cx, |state, cx| {
                        if state.hovered != entered {
                            state.hovered = entered;
                            cx.notify();
                        }
                    });
                });
            }
            if has_active_reaction && !self.disabled {
                self.inner = attach_press_observers(self.inner, pointer);
            }
        }

        self.inner
    }
}

type HoverScopeRenderer = Box<dyn FnOnce(f32, &mut Window, &mut App) -> Stateful<Div>>;

/// Renders a container whose children animate smoothly when the container itself is hovered.
#[derive(IntoElement)]
pub struct HoverScope {
    id: ElementId,
    render: HoverScopeRenderer,
}

/// Tracks hover state on `id` and passes an ease-out `0.0..=1.0` progress value to `render`.
///
/// The closure must return a `Stateful<Div>` (e.g. `div().id(id)...`) that does not already
/// attach its own `.on_hover(...)`.
pub fn hover_scope(
    id: impl Into<ElementId>,
    render: impl FnOnce(f32, &mut Window, &mut App) -> Stateful<Div> + 'static,
) -> HoverScope {
    HoverScope {
        id: id.into(),
        render: Box::new(render),
    }
}

impl RenderOnce for HoverScope {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hovered_state =
            window.use_keyed_state(pointer_key(&self.id, "hover-scope"), cx, |_, _| false);
        let target = if *hovered_state.read(cx) { 1.0 } else { 0.0 };
        let progress = transition_f32((self.id, "hover-scope-progress"), target, window, cx);
        let el = (self.render)(progress, window, cx);
        el.on_hover(move |hovered, _, cx| {
            let entered = *hovered;
            hovered_state.update(cx, |state, cx| {
                if *state != entered {
                    *state = entered;
                    cx.notify();
                }
            });
        })
    }
}

#[derive(Clone, Copy)]
enum ThemeButtonKind {
    Default,
    Primary,
    Secondary,
    Ghost,
    Danger,
    DangerSolid,
    CustomSmooth {
        rest_bg: Hsla,
        hover_bg: Hsla,
        active_bg: Hsla,
        fg: Hsla,
        border: Hsla,
    },
    PassThrough,
}

#[derive(Clone, Copy)]
struct ButtonTriple {
    bg: Hsla,
    fg: Hsla,
    border: Hsla,
}

/// Wraps `gpui_component::button::Button` so hover, active/press, and selected transitions
/// animate smoothly with [`interaction_policy`] while keeping all sizing, tooltips, focus
/// rings, `DropdownMenu`, and `Popover` trigger support intact.
#[derive(IntoElement)]
pub struct ThemeButton {
    id: ElementId,
    button: Button,
    kind: ThemeButtonKind,
    disabled: bool,
    selected: bool,
    open: bool,
    loading: bool,
    user_on_hover: Option<HoverCallback>,
    tooltip: Option<SharedString>,
    /// What it says, for who cannot see it, unless it was given a name of its own.
    words: Option<SharedString>,
    named: bool,
    toolbar: bool,
}

impl ThemeButton {
    pub(super) fn on_toolbar(mut self) -> Self {
        self.toolbar = true;
        self
    }

    pub fn default_smooth(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            button: Button::new(id.clone()).border_1(),
            id,
            kind: ThemeButtonKind::Default,
            disabled: false,
            selected: false,
            open: false,
            loading: false,
            user_on_hover: None,
            tooltip: None,
            words: None,
            named: false,
            toolbar: false,
        }
    }

    pub fn ghost_raw(id: impl Into<ElementId>) -> Self {
        Self::ghost(id)
    }

    pub(crate) fn primary(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            button: Button::new(id.clone()).primary(),
            id,
            kind: ThemeButtonKind::Primary,
            disabled: false,
            selected: false,
            open: false,
            loading: false,
            user_on_hover: None,
            tooltip: None,
            words: None,
            named: false,
            toolbar: false,
        }
    }

    pub(crate) fn secondary(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            button: Button::new(id.clone()).secondary(),
            id,
            kind: ThemeButtonKind::Secondary,
            disabled: false,
            selected: false,
            open: false,
            loading: false,
            user_on_hover: None,
            tooltip: None,
            words: None,
            named: false,
            toolbar: false,
        }
    }

    pub(crate) fn ghost(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            button: Button::new(id.clone()).ghost(),
            id,
            kind: ThemeButtonKind::Ghost,
            disabled: false,
            selected: false,
            open: false,
            loading: false,
            user_on_hover: None,
            tooltip: None,
            words: None,
            named: false,
            toolbar: false,
        }
    }

    pub(crate) fn danger(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            button: Button::new(id.clone()).danger(),
            id,
            kind: ThemeButtonKind::Danger,
            disabled: false,
            selected: false,
            open: false,
            loading: false,
            user_on_hover: None,
            tooltip: None,
            words: None,
            named: false,
            toolbar: false,
        }
    }

    /// Solid red face with a white label: the destructive action at primary weight.
    pub(crate) fn danger_solid(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            button: Button::new(id.clone()).danger(),
            id,
            kind: ThemeButtonKind::DangerSolid,
            disabled: false,
            selected: false,
            open: false,
            loading: false,
            user_on_hover: None,
            tooltip: None,
            words: None,
            named: false,
            toolbar: false,
        }
    }

    /// Custom-tinted button whose resting, hovered, and active backgrounds transition smoothly.
    pub fn custom_smooth(
        id: impl Into<ElementId>,
        rest_bg: Hsla,
        hover_bg: Hsla,
        active_bg: Hsla,
        fg: Hsla,
    ) -> Self {
        let id = id.into();
        Self {
            button: Button::new(id.clone()),
            id,
            kind: ThemeButtonKind::CustomSmooth {
                rest_bg,
                hover_bg,
                active_bg,
                fg,
                border: gpui::transparent_black(),
            },
            disabled: false,
            selected: false,
            open: false,
            loading: false,
            user_on_hover: None,
            tooltip: None,
            words: None,
            named: false,
            toolbar: false,
        }
    }

    /// The crate's own label comes in sizes of its own, none of them a control's of macOS.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        self.words = Some(label.clone());
        self.button = self.button.child(
            div()
                .min_w_0()
                .truncate()
                .text_size(BUTTON_TEXT)
                .child(label),
        );
        self
    }

    pub fn icon(mut self, icon: impl Into<Icon>) -> Self {
        self.button = self.button.icon(icon.into());
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.button = self.button.accessibility_label(label);
        self.words = None;
        self.named = true;
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self.button = self.button.loading(loading);
        self
    }

    pub fn compact(mut self) -> Self {
        self.button = self.button.compact();
        self
    }

    pub fn rounded(mut self, rounded: impl Into<ButtonRounded>) -> Self {
        self.button = self.button.rounded(rounded);
        self
    }

    pub fn toggled(mut self, toggled: bool) -> Self {
        self.button = self.button.toggled(toggled);
        self
    }

    /// The keyboard finds the button under this handle, not one of its own.
    pub(super) fn track_focus(mut self, keys: &gpui::FocusHandle) -> Self {
        self.button = self.button.track_focus(keys);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.button = self.button.on_click(handler);
        self
    }

    pub fn on_hover(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.user_on_hover = Some(Rc::new(handler));
        self
    }

    #[cfg(target_os = "macos")]
    pub(super) fn is_disabled(&self) -> bool {
        self.disabled
    }

    pub fn into_raw(mut self) -> Button {
        if let Some(tip) = self.tooltip.take() {
            self.button = self.button.tooltip(tip);
        }
        self.button
    }
}

impl Disableable for ThemeButton {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.button = self.button.disabled(disabled);
        self
    }
}

impl gpui_component::Selectable for ThemeButton {
    fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self.button = self.button.selected(selected);
        self
    }

    fn is_selected(&self) -> bool {
        self.selected
    }

    fn open(mut self, open: bool) -> Self {
        self.open = open;
        self.button = self.button.open(open);
        self
    }

    fn is_open(&self) -> bool {
        self.open
    }
}

impl Sizable for ThemeButton {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.button = self.button.with_size(size);
        self
    }

    fn prepare_for_toolbar(self) -> Self {
        self.ghost().compact()
    }
}

impl ButtonVariants for ThemeButton {
    fn with_variant(mut self, variant: ButtonVariant) -> Self {
        self.kind = match variant {
            ButtonVariant::Primary => ThemeButtonKind::Primary,
            ButtonVariant::Secondary => ThemeButtonKind::Secondary,
            ButtonVariant::Ghost => ThemeButtonKind::Ghost,
            ButtonVariant::Danger => ThemeButtonKind::Danger,
            ButtonVariant::Custom(_) => ThemeButtonKind::PassThrough,
            _ => ThemeButtonKind::PassThrough,
        };
        self.button = self.button.with_variant(variant);
        self
    }
}

impl Styled for ThemeButton {
    fn style(&mut self) -> &mut StyleRefinement {
        self.button.style()
    }
}

impl ParentElement for ThemeButton {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.button.extend(elements);
    }
}

impl InteractiveElement for ThemeButton {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.button.interactivity()
    }
}

impl gpui_component::menu::DropdownMenu for ThemeButton {}

impl From<ThemeButton> for AnyElement {
    fn from(button: ThemeButton) -> Self {
        button.into_any_element()
    }
}

fn resolve_triples(
    kind: ThemeButtonKind,
    cx: &App,
) -> Option<(ButtonTriple, ButtonTriple, ButtonTriple)> {
    use gpui_component::ActiveTheme as _;
    let theme = cx.theme();
    let tokens = &theme.tokens;
    match kind {
        ThemeButtonKind::Default => Some((
            ButtonTriple {
                bg: *tokens.button,
                fg: theme.button_foreground,
                border: theme.input,
            },
            ButtonTriple {
                bg: *tokens.button_hover,
                fg: theme.button_foreground,
                border: theme.input,
            },
            ButtonTriple {
                bg: *tokens.button_active,
                fg: theme.button_foreground,
                border: theme.input,
            },
        )),
        ThemeButtonKind::Primary => Some((
            ButtonTriple {
                bg: *tokens.button_primary,
                fg: theme.button_primary_foreground,
                border: theme.primary,
            },
            ButtonTriple {
                bg: *tokens.button_primary_hover,
                fg: theme.button_primary_foreground,
                border: theme.primary,
            },
            ButtonTriple {
                bg: *tokens.button_primary_active,
                fg: theme.button_primary_foreground,
                border: theme.primary,
            },
        )),
        // Every button keeps a 1px edge so all kinds are the same size; a Secondary's is clear,
        // since its `tonal` face is translucent and an edge of the same tint would darken twice.
        ThemeButtonKind::Secondary => Some((
            ButtonTriple {
                bg: *tokens.button_secondary,
                fg: theme.button_secondary_foreground,
                border: gpui::transparent_black(),
            },
            ButtonTriple {
                bg: *tokens.button_secondary_hover,
                fg: theme.button_secondary_foreground,
                border: gpui::transparent_black(),
            },
            ButtonTriple {
                bg: *tokens.button_secondary_active,
                fg: theme.button_secondary_foreground,
                border: gpui::transparent_black(),
            },
        )),
        ThemeButtonKind::Ghost => {
            // Tints, not faces: a ghost also stands on glass, which nothing opaque may cover.
            let rush = crate::theme::RushTheme::global(cx);
            Some((
                ButtonTriple {
                    bg: gpui::transparent_black(),
                    fg: theme.secondary_foreground,
                    border: gpui::transparent_black(),
                },
                ButtonTriple {
                    bg: rush.tonal,
                    fg: theme.accent_foreground,
                    border: gpui::transparent_black(),
                },
                ButtonTriple {
                    bg: rush.tonal_press,
                    fg: theme.accent_foreground,
                    border: gpui::transparent_black(),
                },
            ))
        }
        ThemeButtonKind::Danger => Some((
            ButtonTriple {
                bg: *tokens.button_danger,
                fg: theme.button_danger_foreground,
                border: *tokens.button_danger,
            },
            ButtonTriple {
                bg: *tokens.button_danger_hover,
                fg: theme.button_danger_foreground,
                border: *tokens.button_danger,
            },
            ButtonTriple {
                bg: *tokens.button_danger_active,
                fg: theme.button_danger_foreground,
                border: *tokens.button_danger,
            },
        )),
        ThemeButtonKind::DangerSolid => {
            let rush = crate::theme::RushTheme::global(cx);
            let fg = gpui::white();
            Some((
                ButtonTriple {
                    bg: rush.danger_fill,
                    fg,
                    border: rush.danger_fill,
                },
                ButtonTriple {
                    bg: rush.danger_fill_hover,
                    fg,
                    border: rush.danger_fill_hover,
                },
                ButtonTriple {
                    bg: rush.danger_fill_press,
                    fg,
                    border: rush.danger_fill_press,
                },
            ))
        }
        ThemeButtonKind::CustomSmooth {
            rest_bg,
            hover_bg,
            active_bg,
            fg,
            border,
        } => Some((
            ButtonTriple {
                bg: rest_bg,
                fg,
                border,
            },
            ButtonTriple {
                bg: hover_bg,
                fg,
                border,
            },
            ButtonTriple {
                bg: active_bg,
                fg,
                border,
            },
        )),
        ThemeButtonKind::PassThrough => None,
    }
}

impl RenderOnce for ThemeButton {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = *super::RushTheme::global(cx);
        if !self.toolbar || !rush.native_toolbar || window.is_fullscreen() {
            return self.render_button(window, cx).into_any_element();
        }
        let primary = matches!(self.kind, ThemeButtonKind::Primary);
        let clear = gpui::transparent_black();
        use gpui_component::ActiveTheme as _;
        let fg = if primary {
            cx.theme().button_primary_foreground
        } else {
            rush.text
        };
        self.kind = ThemeButtonKind::CustomSmooth {
            rest_bg: clear,
            hover_bg: rush.fill,
            active_bg: rush.selection,
            fg,
            border: clear,
        };
        self.button.style().box_shadow = None;
        self.button = self.button.bg(clear).border_color(clear).text_color(fg);
        div()
            .relative()
            .flex_shrink_0()
            .child(super::toolbar::material(
                self.id.clone(),
                rush.is_dark,
                primary.then_some(rush.accent),
            ))
            .child(self.render_button(window, cx))
            .into_any_element()
    }
}

impl ThemeButton {
    fn render_button(mut self, window: &mut Window, cx: &mut App) -> Button {
        if let Some(words) = self.words.take().filter(|_| !self.named) {
            self.button = self.button.accessibility_label(words);
        }
        // Attach tooltips directly on GPUI interactivity so gpui_component::Button::render does not
        // register managed_tooltip_with's second `.on_hover(...)` alongside ThemeButton's own.
        if let Some(text) = self.tooltip.take() {
            self.button.interactivity().tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(text.clone()).build(window, cx)
            });
        }

        if self.disabled {
            // A disabled control keeps its resting face and fades whole,
            // rather than the crate's own pale colours, so it still reads as the same button.
            if matches!(
                self.kind,
                ThemeButtonKind::Primary
                    | ThemeButtonKind::Secondary
                    | ThemeButtonKind::Danger
                    | ThemeButtonKind::DangerSolid
            ) && let Some((rest, _, _)) = resolve_triples(self.kind, cx)
            {
                // Each part fades on its own, so an edge the colour of the face would ring it.
                let edge = if rest.border == rest.bg {
                    gpui::transparent_black()
                } else {
                    rest.border
                };
                self.button = self
                    .button
                    .bg(rest.bg)
                    .border_color(edge)
                    .text_color(rest.fg)
                    .opacity(crate::theme::DISABLED_OPACITY);
            }
            if let Some(user_on_hover) = self.user_on_hover {
                self.button = self
                    .button
                    .on_hover(move |hovered, window, cx| user_on_hover(hovered, window, cx));
            }
            return self.button;
        }

        let Some((mut rest, mut hover, mut active)) = resolve_triples(self.kind, cx) else {
            if let Some(user_on_hover) = self.user_on_hover {
                self.button = self
                    .button
                    .on_hover(move |hovered, window, cx| user_on_hover(hovered, window, cx));
            }
            return self.button;
        };

        // Respect explicit resting overrides callers placed on the button (e.g. close pills).
        {
            let style_ref = self.button.style();
            if let Some(bg) = style_ref
                .background
                .as_ref()
                .and_then(|b| b.color())
                .and_then(|bg| bg.as_solid())
            {
                rest.bg = bg;
            }
            if let Some(fg) = style_ref.text.color {
                rest.fg = fg;
                hover.fg = fg;
                active.fg = fg;
            }
            if let Some(border) = style_ref.border_color {
                rest.border = border;
                hover.border = border;
                active.border = border;
            }
        }

        let pointer = window.use_keyed_state(pointer_key(&self.id, "btn-pointer"), cx, |_, _| {
            PointerState::default()
        });
        let state = *pointer.read(cx);

        let target = if self.selected || self.open || (!self.loading && state.pressed) {
            active
        } else if !self.loading && state.hovered {
            hover
        } else {
            rest
        };

        let bg = transition_color((self.id.clone(), "btn-bg"), target.bg, window, cx);
        let fg = transition_color((self.id.clone(), "btn-fg"), target.fg, window, cx);
        let border = transition_color((self.id.clone(), "btn-border"), target.border, window, cx);

        let custom = ButtonCustomVariant::new(cx)
            .color(border)
            .foreground(fg)
            .hover(bg)
            .active(bg);
        self.button = self
            .button
            .custom(custom)
            .bg(bg)
            .border_color(border)
            .text_color(fg);

        let hover_state = pointer.clone();
        let user_on_hover = self.user_on_hover.clone();
        self.button = self.button.on_hover(move |hovered, window, cx| {
            let entered = *hovered;
            hover_state.update(cx, |state, cx| {
                if state.hovered != entered {
                    state.hovered = entered;
                    cx.notify();
                }
            });
            if let Some(user_on_hover) = user_on_hover.as_ref() {
                user_on_hover(hovered, window, cx);
            }
        });

        if !self.loading {
            self.button = attach_press_observers(self.button, pointer);
        }

        self.button
    }
}

#[cfg(all(test, feature = "visual-snapshot"))]
mod tests {
    use gpui::{
        AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render,
        Styled as _, TestAppContext, VisualTestContext, Window, div,
    };
    use gpui_component::{
        Disableable as _, Root, button::ButtonCustomVariant, button::ButtonVariants as _,
    };

    struct TooltipButtonsProbe;

    impl Render for TooltipButtonsProbe {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(
                    crate::theme::ghost_button("tip-btn")
                        .label("Tip")
                        .tooltip("Tip"),
                )
                .child(
                    crate::theme::primary_button("tip-hover-btn")
                        .label("Primary")
                        .tooltip("Tip")
                        .on_hover(|_, _, _| {}),
                )
                .child(
                    crate::theme::secondary_button("tip-disabled-btn")
                        .label("Disabled")
                        .disabled(true)
                        .tooltip("Disabled")
                        .on_hover(|_, _, _| {}),
                )
                .child(
                    crate::theme::ghost_button("tip-custom-btn")
                        .label("Custom")
                        .custom(ButtonCustomVariant::new(cx))
                        .tooltip("Custom")
                        .on_hover(|_, _, _| {}),
                )
        }
    }

    #[gpui::test]
    fn theme_buttons_with_tooltips_never_register_duplicate_on_hover(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
        });
        let probe = cx.new(|_| TooltipButtonsProbe);
        let window = cx.update(|cx| {
            cx.open_window(Default::default(), |window, cx| {
                cx.new(|cx| Root::new(probe.clone(), window, cx))
            })
            .unwrap()
        });
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        cx.update(|window, cx| {
            let _ = window.draw(cx);
        });
    }

    /// A disclosure as pages build it: a row, its part, and what sits under them.
    struct RevealProbe {
        open: bool,
    }

    impl Render for RevealProbe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(super::reveal(
                    "part",
                    self.open,
                    div().h(gpui::px(100.0)).child("Part"),
                ))
                .child(div().debug_selector(|| "after".into()).h(gpui::px(10.0)))
        }
    }

    // Failure cases: closing drops to no height for a frame before it shrinks, opening shows
    // the whole part at once, or either ends somewhere else than its state.
    #[gpui::test]
    fn a_revealed_part_grows_and_shrinks_without_a_jump(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::theme::init_theme(cx);
        });
        let (probe, cx) = cx.add_window_view(|_, _| RevealProbe { open: true });
        let after = |cx: &mut VisualTestContext| {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            f32::from(cx.debug_bounds("after").expect("drawn").origin.y)
        };
        assert_eq!(
            after(cx),
            100.0,
            "a part open from the start is simply there"
        );

        for open in [false, true] {
            probe.update(cx, |probe, cx| {
                probe.open = open;
                cx.notify();
            });
            let mut heights = vec![after(cx)];
            for _ in 0..30 {
                cx.executor()
                    .advance_clock(std::time::Duration::from_millis(16));
                heights.push(after(cx));
            }
            let end = if open { 100.0 } else { 0.0 };
            assert_eq!(heights.last(), Some(&end), "{heights:?}");
            assert!(
                heights.iter().any(|y| *y > 0.0 && *y < 100.0),
                "{heights:?}"
            );
            assert!(
                heights.windows(2).all(|pair| if open {
                    pair[0] <= pair[1]
                } else {
                    pair[0] >= pair[1]
                }),
                "{heights:?}"
            );
            assert!((heights[0] - (100.0 - end)).abs() < 1.0, "{heights:?}");
        }
    }
}
