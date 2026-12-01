use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{button::Button, clipboard::Clipboard, h_flex, v_flex};

use crate::fonts::mono_font;
use crate::models::InputRequest;
use crate::theme::{
    RADIUS_LG, RADIUS_MD, RushTheme, TYPE_HEADLINE, TYPE_MICRO, TYPE_SECONDARY, eyebrow,
    ghost_button, primary_button, secondary_button,
};
use crate::views::chat::helpers::{approval_decision_values, has_session_allow_option};
use crate::views::chat::view::ChatView;

/// Max width of the boxed decision callouts and ask boxes in the transcript.
pub const CALLOUT_MAX_WIDTH: gpui::Pixels = px(560.0);

/// Main action of a pending request: Primary only on the first pending request, so a
/// transcript never shows two Primary buttons; later requests use Secondary.
pub fn request_action_button(id: impl Into<gpui::ElementId>, primary: bool) -> Button {
    if primary {
        primary_button(id)
    } else {
        secondary_button(id)
    }
}

pub fn render_approval_card(
    req: &InputRequest,
    primary: bool,
    rush: RushTheme,
    cx: &mut Context<ChatView>,
) -> AnyElement {
    let Some(approval) = &req.payload.approval else {
        return div().into_any_element();
    };
    let req_id_allow = req.request_id.clone();
    let req_id_session = req.request_id.clone();
    let req_id_deny = req.request_id.clone();
    let cmd_allow = approval.command.clone();
    let cmd_session = approval.command.clone();
    let allow_values = approval_decision_values(req, "allow");
    let session_values = approval_decision_values(req, "allow_session");
    let show_session = has_session_allow_option(req);

    // Boxed decision callout (DESIGN.md §4): `attentionSurface`, no border, exact command.
    v_flex()
        .id(SharedString::from(format!(
            "approval-card-{}",
            req.request_id
        )))
        .w_full()
        .max_w(CALLOUT_MAX_WIDTH)
        .p_4()
        .gap_3()
        .rounded(RADIUS_LG)
        .bg(rush.attention_surface)
        .child(eyebrow("Approval needed", rush.attention))
        .child(
            div()
                .text_size(TYPE_HEADLINE)
                .line_height(px(22.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(req.payload.spec.title.clone()),
        )
        .when_some(
            approval
                .summary
                .as_ref()
                .or(req.payload.spec.description.as_ref()),
            |this, desc| {
                this.child(
                    div()
                        .text_size(TYPE_SECONDARY)
                        .line_height(px(18.0))
                        .text_color(rush.text_muted)
                        .child(desc.clone()),
                )
            },
        )
        .child(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(detail_label("Command", rush))
                        .child(
                            Clipboard::new(SharedString::from(format!(
                                "copy-approval-cmd-{}",
                                req.request_id
                            )))
                            .value(approval.command.clone())
                            .tooltip("Copy command"),
                        ),
                )
                .child(code_block(approval.command.clone(), rush)),
        )
        .when_some(approval.cwd.as_ref(), |this, cwd| {
            this.child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(detail_label("Working directory", rush))
                    .child(code_block(cwd.clone(), rush)),
            )
        })
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(
                    request_action_button(
                        SharedString::from(format!("approval-allow-{}", req.request_id)),
                        primary,
                    )
                    .label(req.payload.spec.submit_label.as_deref().unwrap_or("Allow"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.resolve_input_request(
                            req_id_allow.clone(),
                            Some(allow_values.clone()),
                            Some(cmd_allow.clone()),
                            cx,
                        );
                    })),
                )
                .when(show_session, |this| {
                    this.child(
                        secondary_button(SharedString::from(format!(
                            "approval-allow-session-{}",
                            req.request_id
                        )))
                        .label("Allow for this session")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.resolve_input_request(
                                req_id_session.clone(),
                                Some(session_values.clone()),
                                Some(cmd_session.clone()),
                                cx,
                            );
                        })),
                    )
                })
                .child(
                    ghost_button(SharedString::from(format!(
                        "approval-deny-{}",
                        req.request_id
                    )))
                    .label(req.payload.spec.cancel_label.as_deref().unwrap_or("Deny"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.resolve_input_request(req_id_deny.clone(), None, None, cx);
                    })),
                ),
        )
        .into_any_element()
}

/// Secondary 13/18 `textMuted` label above a detail block.
fn detail_label(text: &'static str, rush: RushTheme) -> AnyElement {
    div()
        .text_size(TYPE_SECONDARY)
        .line_height(px(18.0))
        .text_color(rush.text_muted)
        .child(text)
        .into_any_element()
}

/// Machine text (Micro 12/16 mono) on a `canvas` block, `md` corners.
fn code_block(text: String, rush: RushTheme) -> AnyElement {
    div()
        .w_full()
        .px_3()
        .py_2()
        .rounded(RADIUS_MD)
        .bg(rush.canvas)
        .font(mono_font(gpui::FontWeight::NORMAL))
        .text_size(TYPE_MICRO)
        .line_height(px(16.0))
        .text_color(rush.text)
        .child(text)
        .into_any_element()
}
