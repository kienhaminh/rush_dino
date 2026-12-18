//! Shared state parts: the status dot, the loading line, the error line, the section error,
//! and the centred notice that every empty or failed page uses. Pages compose these instead of
//! drawing their own, so one state looks the same everywhere.

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, Hsla, IntoElement, ParentElement,
    SharedString, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, IconName, Sizable as _, h_flex, spinner::Spinner, v_flex};

use super::{
    RADIUS_PILL, RADIUS_SM, RushTheme, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, ThemeButton,
    TypeScale as _, secondary_action, secondary_button,
};

/// The label of every control that asks again after a failure.
pub const TRY_AGAIN: &str = "Try again";

/// The widest a notice's explanation runs before it wraps.
pub const NOTICE_TEXT_MAX_WIDTH: gpui::Pixels = px(420.0);

/// What a status dot says. Each tone pairs with a word beside the dot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotTone {
    /// Working as it should (`success_fill`).
    Ok,
    /// Nothing happening: drawn as a ring, not a fill.
    Idle,
    /// Running right now (`accent`).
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
            Self::Live => rush.accent,
            Self::Attention => rush.attention_fill,
            Self::Bad => rush.danger,
            Self::Stopped => rush.icon,
        }
    }
}

/// What a tag says beside a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagTone {
    /// A plain fact: Shared, Main, a linked computer's name (`fill`, `textMuted`).
    Neutral,
    /// Highlighted identity badge (`accent_surface`, `accent_text`).
    Accent,
    /// Needs a look (`attention_surface`, `attention`).
    Attention,
    /// Good news: Free (`success_surface`, `success`).
    Success,
}

/// A short label beside a name: 18px tall, `sm` corners, 12px text on a tinted face.
pub fn tag(label: impl Into<SharedString>, tone: TagTone, rush: &RushTheme) -> Div {
    let (face, ink) = match tone {
        TagTone::Neutral => (rush.fill, rush.text_muted),
        TagTone::Accent => (rush.accent_surface, rush.accent_text),
        TagTone::Attention => (rush.attention_surface, rush.attention),
        TagTone::Success => (rush.success_surface, rush.success),
    };
    div()
        .flex_shrink_0()
        .h(TAG_HEIGHT)
        .px(px(6.0))
        .flex()
        .items_center()
        .rounded(RADIUS_SM)
        .bg(face)
        .text_color(ink)
        .type_size(TYPE_MICRO)
        .child(label.into())
}

/// Like [`tag`], but shrinks inside tight flex rows, elevates with a crisp border so it stands
/// out from sidebar/row backgrounds, and truncates overflowing labels with an ellipsis.
pub fn truncating_tag(label: impl Into<SharedString>, tone: TagTone, rush: &RushTheme) -> Div {
    let (face, ink, edge) = match tone {
        TagTone::Neutral => (rush.raised, rush.text_muted, rush.hair2),
        TagTone::Accent => (
            rush.accent_surface,
            rush.accent_text,
            rush.accent.opacity(0.28),
        ),
        TagTone::Attention => (
            rush.attention_surface,
            rush.attention,
            rush.attention.opacity(0.28),
        ),
        TagTone::Success => (
            rush.success_surface,
            rush.success,
            rush.success.opacity(0.28),
        ),
    };
    div()
        .min_w_0()
        .overflow_hidden()
        .h(TAG_HEIGHT)
        .px(px(6.0))
        .flex()
        .items_center()
        .rounded(RADIUS_SM)
        .bg(face)
        .border_1()
        .border_color(edge)
        .text_color(ink)
        .font_weight(FontWeight::MEDIUM)
        .type_size(TYPE_MICRO)
        .child(div().min_w_0().truncate().child(label.into()))
}

/// A tag's height: a 16px line with a pixel above and below.
pub const TAG_HEIGHT: gpui::Pixels = px(18.0);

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

/// A failure in a sentence: a 14px `danger` circled cross on the first line, then the sentence
/// in `danger` 12/16. A long sentence wraps beside the icon.
pub fn error_line(message: &str, rush: &RushTheme) -> Div {
    h_flex()
        .min_w_0()
        .gap_1p5()
        .items_start()
        .child(
            div().h(px(16.0)).flex().items_center().child(
                Icon::new(IconName::CircleX)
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

/// The one way to ask again after a failure: a Secondary "Try again", `sm` beside an error in
/// a row ([`section_error`]).
pub fn retry_button(id: impl Into<ElementId>) -> ThemeButton {
    secondary_button(id).label(TRY_AGAIN)
}

/// [`retry_button`] at `md`: under a page's [`notice`] or in a dialog footer.
pub fn retry_action(id: impl Into<ElementId>) -> ThemeButton {
    secondary_action(id).label(TRY_AGAIN)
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

/// A page or panel that could not load: the notice with a plain reason and "Try again".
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
        Some(retry_action(id).on_click(on_retry).into_any_element()),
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
