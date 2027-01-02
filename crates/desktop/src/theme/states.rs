//! Shared state parts: the status dot, the loading line, the skeleton, the error line, the
//! section error, and the centred notice that every empty or failed page uses. Pages compose
//! these instead of drawing their own, so one state looks the same everywhere.

use gpui::{
    AnimationExt as _, AnyElement, App, AppContext as _, ClickEvent, DefiniteLength, Div,
    ElementId, Hsla, IntoElement, ParentElement, Pixels, SharedString, Styled, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, Sizable as _, h_flex, spinner::Spinner, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::{
    ICON_MD, RADIUS_LG, RADIUS_PILL, RushTheme, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY,
    ThemeButton, TypeScale as _, line_height, motion_allowed, secondary_button, skeleton_pulse,
};

/// The label of every control that asks again after a failure.
pub const TRY_AGAIN: &str = "Try Again";

/// The widest a notice's explanation runs before it wraps.
pub const NOTICE_TEXT_MAX_WIDTH: gpui::Pixels = px(420.0);

/// What a status dot says. Each tone pairs with a word beside the dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotTone {
    /// Working as it should (`success_fill`).
    Ok,
    /// Nothing happening: drawn as a ring, not a fill.
    Idle,
    /// Running right now (`live`).
    Live,
    /// Waits for the person: sign in, approve, review (`attention_fill`).
    Attention,
    /// Failed or blocked (`danger`).
    Bad,
    /// Stopped, or held without needing the person (a blocked task, a stopped server): a
    /// filled `icon` dot.
    Stopped,
}

impl DotTone {
    pub fn color(self, rush: &RushTheme) -> Hsla {
        match self {
            Self::Ok => rush.success_fill,
            Self::Idle => rush.icon,
            Self::Live => rush.live,
            Self::Attention => rush.attention_fill,
            Self::Bad => rush.danger,
            Self::Stopped => rush.icon,
        }
    }
}

/// What a tag says beside a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagTone {
    /// A plain fact: Shared, Main, a label, a linked computer's name. Its `tonal` face reads on
    /// the page and on a selected row alike (`textMuted`).
    Neutral,
    /// Highlighted identity badge (`accent_surface`, `accent_text`).
    Accent,
    /// Running right now (`live_surface`, `live_text`).
    Live,
    /// Needs a look (`attention_surface`, `attention`).
    Attention,
    /// Good news: Free (`success_surface`, `success`).
    Success,
    /// Something went wrong (`danger_surface`, `danger`).
    Danger,
}

impl TagTone {
    /// The tag's face and its label's colour.
    fn colors(self, rush: &RushTheme) -> (Hsla, Hsla) {
        match self {
            Self::Neutral => (rush.tonal, rush.text_muted),
            Self::Accent => (rush.accent_surface, rush.accent_text),
            Self::Live => (rush.live_surface, rush.live_text),
            Self::Attention => (rush.attention_surface, rush.attention),
            Self::Success => (rush.success_surface, rush.success),
            Self::Danger => (rush.danger_surface, rush.danger),
        }
    }
}

/// A short label beside a name: 18px tall, round at both ends, 12px text on a tinted face.
pub fn tag(label: impl Into<SharedString>, tone: TagTone, rush: &RushTheme) -> Div {
    let (face, ink) = tone.colors(rush);
    div()
        .flex_shrink_0()
        .h(TAG_HEIGHT)
        .px(px(7.0))
        .flex()
        .items_center()
        .rounded(RADIUS_PILL)
        .bg(face)
        .text_color(ink)
        .type_size(TYPE_MICRO)
        .child(label.into())
}

/// A remark set apart from the text around it: a quiet group with `icon` on its first line, a
/// title when it has one, then what it says. Only the icon takes the tone's colour, and its shape
/// says the same, so the tone is never told by colour alone.
pub fn callout(
    icon: impl Into<Icon>,
    tone: TagTone,
    title: Option<SharedString>,
    body: impl IntoElement,
    rush: &RushTheme,
) -> Div {
    h_flex()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2p5()
        .gap_2()
        .items_start()
        .rounded(RADIUS_LG)
        .bg(rush.inset())
        .type_size(TYPE_SECONDARY)
        .text_color(rush.text)
        .child(
            // As tall as the first line, for the icon to stand in its middle.
            div()
                .h(line_height(TYPE_SECONDARY))
                .flex()
                .flex_shrink_0()
                .items_center()
                .child(icon.into().size(ICON_MD).text_color(tone.colors(rush).1)),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .when_some(title, |col, title| {
                    col.child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
                })
                .child(body),
        )
}

/// Like [`tag`], but shrinks inside tight flex rows and truncates an overflowing label with an
/// ellipsis.
pub fn truncating_tag(label: impl Into<SharedString>, tone: TagTone, rush: &RushTheme) -> Div {
    let (face, ink) = tone.colors(rush);
    div()
        .min_w_0()
        .overflow_hidden()
        .h(TAG_HEIGHT)
        .px(px(7.0))
        .flex()
        .items_center()
        .rounded(RADIUS_PILL)
        .bg(face)
        .text_color(ink)
        .type_size(TYPE_MICRO)
        .child(div().min_w_0().truncate().child(label.into()))
}

/// A tag's height: a 16px line with a pixel above and below.
pub const TAG_HEIGHT: gpui::Pixels = px(18.0);

/// Lift the purple toward the lighter surface or ink in each appearance.
pub(super) fn activity_peak(rush: &RushTheme) -> Hsla {
    use gpui_base::motion::Interpolate as _;
    let (light, amount) = if rush.is_dark {
        (rush.text, 0.32)
    } else {
        (rush.canvas, 0.52)
    };
    super::SmoothColor(rush.live_text)
        .interpolate(&super::SmoothColor(light), amount)
        .0
}

/// One line of activity with a moving highlight. The text itself stays put.
pub fn live_label(text: impl Into<SharedString>, rush: &RushTheme) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .max_w_full()
        .h(line_height(TYPE_SECONDARY))
        .child(ActivityLabel {
            text: text.into(),
            base: rush.live_text,
            peak: activity_peak(rush),
            dark: rush.is_dark,
        })
}

#[derive(Clone, IntoElement)]
struct ActivityLabel {
    text: SharedString,
    base: Hsla,
    peak: Hsla,
    dark: bool,
}

// Only the cached child requests frames. Observing that child directly would
// invalidate the transcript on every tick, including while the user types.
struct ActivitySlot(gpui::Entity<ActivityLabel>);

impl gpui::RenderOnce for ActivityLabel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = SharedString::from(format!(
            "activity-{}-{}-{}",
            self.dark,
            motion_allowed(cx),
            self.text
        ));
        let slot = window.use_keyed_state(key, cx, |_, cx| ActivitySlot(cx.new(|_| self)));
        slot.read(cx)
            .0
            .clone()
            .cached(gpui::StyleRefinement::default().size_full())
    }
}

impl gpui::Render for ActivityLabel {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let label = self.clone();
        if !motion_allowed(cx) {
            return label.frame(0.0).into_any_element();
        }
        div()
            .with_animation("activity-sweep", super::activity_sweep(), move |_, t| {
                label.frame(t)
            })
            .into_any_element()
    }
}

impl ActivityLabel {
    fn frame(&self, t: f32) -> Div {
        use gpui_base::motion::Interpolate as _;
        let text = self.text.clone();
        let base = super::SmoothColor(self.base);
        let peak = super::SmoothColor(self.peak);
        let center = super::sweep_center(t);
        let highlights = text.char_indices().enumerate();
        let count = text.chars().count().max(1) as f32;
        let styled = gpui::StyledText::new(text.clone()).with_highlights(highlights.filter_map(
            |(i, (start, ch))| {
                let x = (i as f32 + 0.5) / count;
                let weight = super::sweep_light(center, x);
                (weight > 0.0).then(|| {
                    (
                        start..start + ch.len_utf8(),
                        gpui::HighlightStyle {
                            color: Some(base.interpolate(&peak, weight).0),
                            ..Default::default()
                        },
                    )
                })
            },
        ));
        div()
            .size_full()
            .truncate()
            .type_size(TYPE_SECONDARY)
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(self.base)
            .child(styled)
    }
}

/// Three pulsing dots on a `line_size` row while a bot is thinking before it reports a step or
/// streams text. Respects [`motion_allowed`].
pub fn thinking_dots(id: impl Into<SharedString>, line_size: Pixels, rush: &RushTheme) -> Div {
    div()
        .w(px(20.0))
        .h(line_height(line_size))
        .flex_shrink_0()
        .child(ThinkingDots {
            id: id.into(),
            color: rush.live_text,
            dark: rush.is_dark,
        })
}

#[derive(Clone, IntoElement)]
struct ThinkingDots {
    id: SharedString,
    color: Hsla,
    dark: bool,
}

// Only the cached child requests frames so ticks never invalidate the roster virtual list.
struct ThinkingDotsSlot(gpui::Entity<ThinkingDots>);

impl gpui::RenderOnce for ThinkingDots {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = SharedString::from(format!(
            "thinking-dots-{}-{}-{}",
            self.id,
            self.dark,
            motion_allowed(cx),
        ));
        let slot = window.use_keyed_state(key, cx, |_, cx| ThinkingDotsSlot(cx.new(|_| self)));
        slot.read(cx)
            .0
            .clone()
            .cached(gpui::StyleRefinement::default().size_full())
    }
}

impl gpui::Render for ThinkingDots {
    fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let dots = self.clone();
        if !motion_allowed(cx) {
            return dots.static_frame().into_any_element();
        }
        div()
            .size_full()
            .with_animation(
                "thinking-dots",
                super::thinking_dots_cycle(),
                move |_, t| dots.frame(t),
            )
            .into_any_element()
    }
}

impl ThinkingDots {
    fn frame(&self, t: f32) -> Div {
        h_flex()
            .size_full()
            .items_center()
            .gap(px(3.0))
            .children((0..3).map(|i| {
                div()
                    .size(px(4.0))
                    .rounded(RADIUS_PILL)
                    .bg(self.color.opacity(super::thinking_dot_opacity(t, i)))
            }))
    }

    fn static_frame(&self) -> Div {
        h_flex()
            .size_full()
            .items_center()
            .gap(px(3.0))
            .children((0..3).map(|_| {
                div()
                    .size(px(4.0))
                    .rounded(RADIUS_PILL)
                    .bg(self.color.opacity(0.75))
            }))
    }
}

/// A state as a 6px dot: filled, or a `textSubtle` ring while idle.
pub fn status_dot(tone: DotTone, rush: &RushTheme) -> AnyElement {
    let dot = div().size(px(6.0)).flex_shrink_0().rounded(RADIUS_PILL);
    if tone == DotTone::Idle {
        dot.border_1().border_color(rush.text_subtle)
    } else {
        dot.bg(tone.color(rush))
    }
    .into_any_element()
}

/// A quiet line in place of a list or under it: what is empty, or a hint. 12/16 `textMuted`.
pub fn note(text: impl Into<SharedString>, rush: &RushTheme) -> Div {
    div()
        .type_size(TYPE_MICRO)
        .text_color(rush.text_muted)
        .child(text.into())
}

/// Something on its way: a small spinner and what is loading, in `textMuted`.
pub fn loading_line(label: impl Into<SharedString>, rush: &RushTheme) -> Div {
    h_flex()
        .gap_2()
        .items_center()
        .type_size(TYPE_SECONDARY)
        .text_color(rush.text_muted)
        .child(Spinner::new().small().color(rush.text_muted))
        .child(label.into())
}

/// How tall a [`skeleton_text`] bar is against its text size: about the height of the
/// letters, so a column of bars reads as lines of text.
pub const SKELETON_TEXT_SHARE: f32 = 0.7;

/// Text that is on its way, before a page or row has had its first answer: a `tonal` bar
/// `width` long on the line of `size`, so the text takes its place without moving anything.
/// Use it only where the shape of the data is known (a row, a message); a refresh keeps the
/// data on screen, a failure replaces the skeleton with its error, and a page whose shape is
/// unknown shows [`loading_line`]. Bars breathe slowly ([`skeleton_pulse`]) unless motion is
/// off. `id` must be unique among the skeleton's siblings.
pub fn skeleton_text(
    id: impl Into<ElementId>,
    width: impl Into<DefiniteLength>,
    size: Pixels,
    rush: &RushTheme,
    cx: &App,
) -> AnyElement {
    let bar = px((f32::from(size) * SKELETON_TEXT_SHARE).round());
    div()
        .flex_none()
        .w(width.into())
        .h(line_height(size))
        .flex()
        .items_center()
        .child(skeleton_shape(
            id.into(),
            div().w_full().h(bar).rounded(RADIUS_PILL),
            rush,
            cx,
        ))
        .into_any_element()
}

/// An avatar or picture that is on its way: a `tonal` circle `diameter` across. See
/// [`skeleton_text`].
pub fn skeleton_circle(
    id: impl Into<ElementId>,
    diameter: Pixels,
    rush: &RushTheme,
    cx: &App,
) -> AnyElement {
    skeleton_shape(
        id.into(),
        div().flex_none().size(diameter).rounded(RADIUS_PILL),
        rush,
        cx,
    )
}

/// Title and second-line lengths a [`skeleton_row`] picks from by its index, so a column of
/// rows varies like names and messages do instead of reading as a pattern.
const SKELETON_TITLE_WIDTHS: [f32; 3] = [64.0, 92.0, 76.0];
const SKELETON_DETAIL_WIDTHS: [f32; 3] = [140.0, 108.0, 124.0];

/// A list row that is on its way, laid out like the row it stands in for: a `lead` circle
/// (an avatar or a mark) when given, then a title line in `title` size and, when given, a
/// second line in `detail` size under it. `n` is the row's index: it varies the lengths and
/// keeps ids apart. The caller sets the row's height and padding to match the real row, so
/// the data lands without moving anything. See [`skeleton_text`].
pub fn skeleton_row(
    id: &'static str,
    n: usize,
    lead: Option<Pixels>,
    title: Pixels,
    detail: Option<Pixels>,
    rush: &RushTheme,
    cx: &App,
) -> Div {
    let pick = |widths: [f32; 3]| px(widths[n % widths.len()]);
    h_flex()
        .w_full()
        .items_center()
        .gap(px(8.0))
        .when_some(lead, |row, diameter| {
            row.child(skeleton_circle((id, n * 3), diameter, rush, cx))
        })
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(skeleton_text(
                    (id, n * 3 + 1),
                    pick(SKELETON_TITLE_WIDTHS),
                    title,
                    rush,
                    cx,
                ))
                .when_some(detail, |lines, size| {
                    lines.child(skeleton_text(
                        (id, n * 3 + 2),
                        pick(SKELETON_DETAIL_WIDTHS),
                        size,
                        rush,
                        cx,
                    ))
                }),
        )
}

fn skeleton_shape(id: ElementId, shape: Div, rush: &RushTheme, cx: &App) -> AnyElement {
    let shape = shape.bg(rush.tonal);
    if motion_allowed(cx) {
        shape
            .with_animation(id, skeleton_pulse(), |shape, opacity| {
                shape.opacity(opacity)
            })
            .into_any_element()
    } else {
        shape.into_any_element()
    }
}

/// A failure in a sentence: a 14px `danger` circled cross on the first line, then the sentence
/// in `danger` 12/16. A long sentence wraps beside the icon.
pub fn error_line(message: &str, rush: &RushTheme) -> Div {
    h_flex()
        .min_w_0()
        .gap_1p5()
        .items_start()
        .child(
            div().h(px(16.0)).flex().items_center().child(
                Icon::new(KitIcon::CircleX)
                    .size(crate::theme::ICON_MD)
                    .text_color(rush.danger),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .type_size(TYPE_MICRO)
                .text_color(rush.danger)
                .child(message.to_owned()),
        )
}

/// The one way to ask again after a failure: a Secondary "Try Again", beside an error in a row
/// ([`section_error`]), under a page's [`notice`] or in a dialog footer.
pub fn retry_button(id: impl Into<ElementId>) -> ThemeButton {
    secondary_button(id).label(TRY_AGAIN)
}

/// A part of a page that could not load while the rest still works: the error line with
/// its [`retry_button`] at the row's end.
pub fn section_error(message: &str, retry: ThemeButton, rush: &RushTheme) -> Div {
    h_flex()
        .w_full()
        .gap_3()
        .items_center()
        .child(div().flex_1().min_w_0().child(error_line(message, rush)))
        .child(retry)
}

/// The centred message of an empty or failed page or panel: a 15px title, a `textMuted`
/// explanation, then an optional action. It fills its parent; the caller adds padding.
pub fn notice(
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    action: Option<AnyElement>,
    rush: &RushTheme,
) -> Div {
    let detail = detail.into();
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            div()
                .text_center()
                .type_size(TYPE_HEADLINE)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(title.into()),
        )
        .when(!detail.is_empty(), |this| {
            this.child(
                div()
                    .max_w(NOTICE_TEXT_MAX_WIDTH)
                    .text_center()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child(detail),
            )
        })
        .children(action.map(|action| div().pt_2().child(action)))
}

/// A page or panel that could not load: the notice with a plain reason and "Try Again".
pub fn load_failed(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    error: &str,
    on_retry: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    rush: &RushTheme,
) -> Div {
    notice(
        title,
        plain_reason(error),
        Some(retry_button(id).on_click(on_retry).into_any_element()),
        rush,
    )
}

/// A failed request as a sentence a person can act on. Transport text ("error sending request
/// for url (…)") and bare status codes become what happened, with the code kept in brackets for
/// support; a sentence the server wrote passes through, without the error kind it was sent
/// under ("provider error: ").
pub fn plain_reason(error: &str) -> String {
    let error = error.trim();
    let lower = error.to_ascii_lowercase();
    if lower.contains("error sending request")
        || lower.contains("connection refused")
        || lower.starts_with("no response from")
    {
        return "The server didn't respond. Check that it's running.".to_owned();
    }
    if lower.contains("timed out") {
        return "The server took too long to answer.".to_owned();
    }
    if let Some(code) = http_status(error) {
        return match code {
            401 | 403 => format!("The server refused the request (HTTP {code})."),
            404 => {
                format!("The server doesn't offer this yet (HTTP {code}). It may need an update.")
            }
            500..=599 => format!("The server ran into a problem (HTTP {code})."),
            _ => format!("The server returned an error (HTTP {code})."),
        };
    }
    let first = without_error_kind(error.lines().next().unwrap_or_default().trim());
    if first.is_empty() {
        "Something went wrong.".to_owned()
    } else {
        first.to_owned()
    }
}

/// The kinds the server names its errors by (`AppError`'s "provider error: …"), which say
/// nothing to the person reading the sentence after them.
const ERROR_KINDS: [&str; 9] = [
    "provider error",
    "agent error",
    "validation error",
    "configuration error",
    "database error",
    "migration error",
    "io error",
    "not found",
    "conflict",
];

/// `message` without a leading server error kind, also one with its reason in brackets
/// ("provider error (rate_limit): …").
fn without_error_kind(message: &str) -> &str {
    for kind in ERROR_KINDS {
        let Some(rest) = message.strip_prefix(kind) else {
            continue;
        };
        let rest = match rest.strip_prefix(" (") {
            Some(bracketed) => bracketed.split_once(')').map_or(rest, |(_, after)| after),
            None => rest,
        };
        if let Some(sentence) = rest.strip_prefix(':') {
            return sentence.trim_start();
        }
    }
    message
}

/// The status in a bare "Server returned HTTP 502" message, if that is all the message says.
fn http_status(error: &str) -> Option<u16> {
    let rest = error.strip_prefix("Server returned HTTP ")?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let tail = rest[digits.len()..].trim().trim_end_matches('.');
    if !tail.is_empty() && !tail.starts_with("at ") {
        return None;
    }
    digits.parse().ok()
}
