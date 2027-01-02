use gpui::{
    AnyElement, App, Div, ElementId, InteractiveElement, IntoElement, ParentElement, Pixels,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Sizable, Size, h_flex};

use super::palette::RushTheme;
use super::tokens::{
    BUTTON_INSET, BUTTON_TEXT, CONTROL_HEIGHT, RADIUS_MD, RADIUS_PILL, RADIUS_SM, SEGMENT_INSET,
    TypeScale as _,
};
use super::{SmoothHoverExt as _, ThemeButton, motion_allowed, slide_value};

/// Gives a labelled theme button the one control size: height, corner, text and side inset.
pub(super) fn sized(button: ThemeButton) -> ThemeButton {
    // `XSmall` sets the size of the icon and the spinner; the label brings its own ([`ThemeButton`]).
    button
        .with_size(Size::XSmall)
        .border_1()
        .h(CONTROL_HEIGHT)
        .px(BUTTON_INSET)
        .rounded(RADIUS_MD)
        .type_size(BUTTON_TEXT)
}

// Buttons come in one size (`DESIGN_RULES.md` "Controls") and four kinds; the place never picks a
// size. Cancel is a [`cancel_button`].

/// Indigo Primary. At most one primary per view.
pub fn primary_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::primary(id))
}

/// Secondary: the neutral `tonal` face, no edge.
pub fn secondary_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::secondary(id))
}

/// Ghost (labelled): `textMuted`, `fill` hover, `selection` press. Cancel is always a ghost.
pub fn ghost_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::ghost(id))
}

/// Destructive: solid `dangerFill` with white text, at the weight of a primary, for the action
/// that confirms a removal or anything that loses work.
pub fn destructive_button(id: impl Into<ElementId>) -> ThemeButton {
    sized(ThemeButton::danger_solid(id))
}

/// The only opacity the UI uses for state: a disabled control's content.
pub const DISABLED_OPACITY: f32 = 0.45;

/// Ghost icon button (28px, 14px icon), as tall as the buttons and fields beside it. Add `.icon(..)` and, since it has no label, `.tooltip(..)`.
pub fn icon_button(id: impl Into<ElementId>) -> ThemeButton {
    ThemeButton::ghost(id)
        .small()
        .size(CONTROL_HEIGHT)
        .rounded(RADIUS_MD)
}

/// The 20px frameless icon inside a line of text or a dense row: a tree's disclosure chevron, a
/// message's trace link, a chip's dismiss. Never beside labelled buttons.
pub fn icon_button_xs(id: impl Into<ElementId>) -> ThemeButton {
    ThemeButton::ghost(id).xsmall().rounded(RADIUS_SM)
}

/// A compact action with the same description on hover and for screen readers.
pub fn action_icon(
    id: impl Into<ElementId>,
    icon: gpui_kit_assets::IconName,
    label: impl Into<SharedString>,
) -> ThemeButton {
    let label = label.into();
    icon_button(id)
        .icon(icon)
        .tooltip(label.clone())
        .accessibility_label(label)
}

/// [`action_icon`] on a sheet of glass ([`RushTheme::on_glass`]): a round face of its own, since
/// the sheet has no bar that would hold the buttons together.
pub fn round_icon(
    id: impl Into<ElementId>,
    icon: gpui_kit_assets::IconName,
    label: impl Into<SharedString>,
    rush: &RushTheme,
) -> ThemeButton {
    let label = label.into();
    ThemeButton::custom_smooth(id, rush.fill, rush.selection, rush.selection, rush.text)
        .size(CONTROL_HEIGHT)
        .rounded(RADIUS_PILL)
        .icon(icon)
        .tooltip(label.clone())
        .accessibility_label(label)
}

/// [`action_icon`] at the 20px size, for the corner of a table, a diagram or data in a message.
pub fn corner_icon(
    id: impl Into<ElementId>,
    icon: gpui_kit_assets::IconName,
    label: impl Into<SharedString>,
) -> ThemeButton {
    let label = label.into();
    icon_button_xs(id)
        .icon(icon)
        .tooltip(label.clone())
        .accessibility_label(label)
}

/// Segmented control: a `tonal` track as tall as the controls beside it (`CONTROL_HEIGHT`) with
/// 2px padding; the chosen segment sits on a `segment_selected` thumb with
/// `shadowControl`, which slides to the next choice. One tab stop; arrows, Home and End choose
/// a segment.
pub fn segmented_control<T: Copy + PartialEq + 'static, L: Clone + Into<SharedString>>(
    id_prefix: impl Into<SharedString>,
    options: &[(T, L)],
    selected: T,
    rush: &RushTheme,
    on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> AnyElement {
    segmented(id_prefix, options, selected, rush, on_select).into_any_element()
}

/// [`segmented_control`] as a builder, for a control that can be disabled.
pub fn segmented<T: Copy + PartialEq + 'static, L: Clone + Into<SharedString>>(
    id_prefix: impl Into<SharedString>,
    options: &[(T, L)],
    selected: T,
    rush: &RushTheme,
    on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> SegmentedControl<T> {
    segmented_labeled(
        id_prefix,
        options
            .iter()
            .map(|(v, l)| (*v, l.clone().into()))
            .collect(),
        selected,
        rush,
        on_select,
    )
}

/// [`segmented`] with labels built at run time (for example a name and its count).
pub fn segmented_labeled<T: Copy + PartialEq + 'static>(
    id_prefix: impl Into<SharedString>,
    options: Vec<(T, SharedString)>,
    selected: T,
    rush: &RushTheme,
    on_select: impl Fn(T, &mut Window, &mut App) + Clone + 'static,
) -> SegmentedControl<T> {
    SegmentedControl {
        id_prefix: id_prefix.into(),
        options,
        selected,
        rush: *rush,
        disabled: false,
        fill: false,
        toolbar: false,
        on_select: std::rc::Rc::new(on_select),
    }
}

/// The segment a key moves to from `current` among `len`, or `None` when the key does not move.
pub fn segment_key_target(len: usize, current: Option<usize>, key: &str) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let last = len - 1;
    let target = match (key, current) {
        ("home", _) => 0,
        ("end", _) => last,
        ("left" | "up", Some(i)) => i.saturating_sub(1),
        ("right" | "down", Some(i)) => (i + 1).min(last),
        ("left" | "up" | "right" | "down", None) => 0,
        _ => return None,
    };
    (current != Some(target)).then_some(target)
}

/// What a segmented control keeps between frames: its focus, and where each segment sits in the
/// track (left edge and width), so the thumb can slide from one to the next.
struct SegmentTrack {
    focus: gpui::FocusHandle,
    spans: Vec<(f32, f32)>,
}

/// Where each segment sits from its track's left edge, `inset` before the first, from the bounds
/// of the segments alone.
pub(super) fn segment_spans(segments: &[gpui::Bounds<Pixels>], inset: Pixels) -> Vec<(f32, f32)> {
    let Some(first) = segments.first() else {
        return Vec::new();
    };
    segments
        .iter()
        .map(|segment| {
            let left = segment.origin.x - first.origin.x + inset;
            (f32::from(left), f32::from(segment.size.width))
        })
        .collect()
}

type SegmentHandler<T> = std::rc::Rc<dyn Fn(T, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct SegmentedControl<T: Copy + PartialEq + 'static> {
    id_prefix: SharedString,
    options: Vec<(T, SharedString)>,
    selected: T,
    rush: RushTheme,
    disabled: bool,
    fill: bool,
    toolbar: bool,
    on_select: SegmentHandler<T>,
}

impl<T: Copy + PartialEq + 'static> SegmentedControl<T> {
    /// Dimmed, not focusable, and clicks and keys do nothing.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The tabs of a page, in its header row: no track, only a quiet fill behind the chosen one.
    pub fn toolbar(mut self) -> Self {
        self.toolbar = true;
        self
    }

    /// Spans the full width, splitting it evenly between the segments.
    pub fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }
}

impl<T: Copy + PartialEq + 'static> gpui::RenderOnce for SegmentedControl<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        use gpui_component::ThemeStyled as _;

        let rush = self.rush;
        let disabled = self.disabled;
        let fill = self.fill;
        let toolbar = self.toolbar;
        // Without a track the segments are as tall as the buttons beside them.
        let (inset, segment) = if toolbar {
            (px(0.0), CONTROL_HEIGHT)
        } else {
            (SEGMENT_INSET, CONTROL_HEIGHT - SEGMENT_INSET * 2.0)
        };
        let corner = RADIUS_MD - inset;
        let chosen = move |face: Div| {
            let face = face.h(segment).rounded(corner);
            if toolbar {
                face.bg(rush.fill)
            } else {
                face.bg(rush.segment_selected).shadow(rush.shadow_control())
            }
        };
        let state = window.use_keyed_state(ElementId::from(self.id_prefix.clone()), cx, |_, cx| {
            SegmentTrack {
                focus: cx.focus_handle(),
                spans: Vec::new(),
            }
        });
        let focus = state.read(cx).focus.clone();
        // Keep arrow keys active after a click, but only show the ring for keyboard input.
        let focus_visible =
            !disabled && window.last_input_was_keyboard() && focus.is_focused(window);
        let values: Vec<T> = self.options.iter().map(|(v, _)| *v).collect();
        let current = values.iter().position(|v| *v == self.selected);

        // Once the segments have been measured the choice is one thumb behind them; until then
        // (and in still captures) the chosen segment wears the same face itself.
        let span = (state.read(cx).spans.len() == values.len())
            .then(|| current.map(|index| state.read(cx).spans[index]))
            .flatten()
            .filter(|_| motion_allowed(cx));
        let thumb = span.map(|(left, width)| {
            let left = slide_value((self.id_prefix.clone(), "thumb-left"), left, window, cx);
            let width = slide_value((self.id_prefix.clone(), "thumb-width"), width, window, cx);
            chosen(div())
                .absolute()
                .top(inset)
                .left(px(left))
                .w(px(width))
        });
        let has_thumb = thumb.is_some();
        let count = values.len();

        let mut track = h_flex()
            .relative()
            .on_children_prepainted(move |bounds, window, cx| {
                // The moving thumb precedes the actual options.
                let segments = &bounds[bounds.len().saturating_sub(count)..];
                let spans = segment_spans(segments, inset);
                let moved = state.update(cx, |track, _| {
                    let moved = track.spans != spans;
                    track.spans = spans;
                    moved
                });
                if moved {
                    let state = state.clone();
                    window.on_next_frame(move |_, cx| state.update(cx, |_, cx| cx.notify()));
                }
            })
            .children(thumb)
            .id((self.id_prefix.clone(), usize::MAX))
            .items_center()
            .p(inset)
            .gap(SEGMENT_INSET)
            .map(|track| {
                let track = track.h(CONTROL_HEIGHT).rounded(RADIUS_MD);
                if toolbar { track } else { track.bg(rush.tonal) }
            })
            .when(fill, |this| this.w_full())
            .when(disabled, |this| this.opacity(DISABLED_OPACITY))
            .when(!disabled, |this| {
                let on_select = self.on_select.clone();
                let values = values.clone();
                this.track_focus(&focus.clone().tab_stop(true)).on_key_down(
                    move |event: &gpui::KeyDownEvent, window, cx| {
                        let key = event.keystroke.key.as_str();
                        if let Some(next) = segment_key_target(values.len(), current, key) {
                            cx.stop_propagation();
                            on_select(values[next], window, cx);
                        }
                    },
                )
            })
            .when(focus_visible, |this| this.focus_ring_style(window, cx));

        for (idx, (value, label)) in self.options.into_iter().enumerate() {
            let is_selected = value == self.selected;
            let wears_face = is_selected && !has_thumb;
            let handler = self.on_select.clone();
            let focus = focus.clone();
            let seg_id = (self.id_prefix.clone(), idx);
            let face = if wears_face {
                chosen(h_flex())
            } else {
                h_flex().h(segment).rounded(corner)
            };
            let seg = face
                .id(seg_id.clone())
                .items_center()
                .justify_center()
                .px(BUTTON_INSET - px(1.0))
                .when(fill, |this| this.flex_1())
                .type_size(BUTTON_TEXT)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(if is_selected {
                    rush.text
                } else {
                    rush.text_muted
                })
                .smooth()
                .transition_text()
                .disabled(disabled)
                .when(!disabled, |this| {
                    this.cursor_pointer()
                        .when(!is_selected, |this| this.hover_text(rush.text))
                        .on_click(move |_, window, cx| {
                            focus.focus(window, cx);
                            handler(value, window, cx);
                        })
                })
                .child(label);
            track = track.child(seg);
        }

        if fill {
            return track.into_any_element();
        }
        // A column stretches its children across, which would spread the track over the full
        // width. The row around it keeps the track as wide as its segments wherever it sits.
        h_flex().child(track).into_any_element()
    }
}
