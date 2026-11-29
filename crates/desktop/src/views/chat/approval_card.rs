use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    Styled as _, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, Sizable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex, v_flex,
};

use crate::fonts::mono_font;
use crate::models::InputRequest;
use crate::theme::{
    RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM, RushTheme, TYPE_EYEBROW, TYPE_HEADLINE,
    TYPE_MICRO, TYPE_SECONDARY,
};
use crate::views::chat::helpers::{approval_decision_values, has_session_allow_option};
use crate::views::chat::view::ChatView;

pub fn render_eyebrow(label: &'static str, rush: RushTheme) -> AnyElement {
    h_flex()
        .items_center()
        .gap_1p5()
        .px_2()
        .py_0p5()
        .rounded(RADIUS_PILL)
        .bg(rush.attention_fill.alpha(0.14))
        .child(
            Icon::new(IconName::TriangleAlert)
                .xsmall()
                .text_color(rush.attention),
        )
        .child(
            div()
                .font(mono_font(gpui::FontWeight::MEDIUM))
                .text_size(TYPE_EYEBROW)
                .text_color(rush.attention)
                .child(label),
        )
        .into_any_element()
}

pub fn render_approval_card(
    req: &InputRequest,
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

    let approve_variant = ButtonCustomVariant::new(cx)
        .color(rush.surface)
        .foreground(rush.text)
        .hover(rush.fill)
        .active(rush.selection);
    let deny_variant = ButtonCustomVariant::new(cx)
        .color(gpui::transparent_black())
        .foreground(rush.danger)
        .hover(rush.danger_surface)
        .active(rush.danger_surface);

    v_flex()
        .id(SharedString::from(format!(
            "approval-card-{}",
            req.request_id
        )))
        .w_full()
        .max_w(px(580.0))
        .p_4()
        .gap_2p5()
        .rounded(RADIUS_LG)
        .bg(rush.attention_surface)
        .border_1()
        .border_color(rush.attention.alpha(0.28))
        .child(
            h_flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(render_eyebrow("APPROVAL REQUIRED", rush)),
        )
        .child(
            div()
                .text_size(TYPE_HEADLINE)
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
                        .text_color(rush.text_muted)
                        .child(desc.clone()),
                )
            },
        )
        .child(
            v_flex()
                .w_full()
                .p_3()
                .gap_1p5()
                .rounded(RADIUS_MD)
                .bg(rush.sunken)
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font(mono_font(gpui::FontWeight::MEDIUM))
                                .text_size(TYPE_EYEBROW)
                                .text_color(rush.text_subtle)
                                .child("COMMAND"),
                        )
                        .child(
                            Clipboard::new(SharedString::from(format!(
                                "copy-approval-cmd-{}",
                                req.request_id
                            )))
                            .value(approval.command.clone())
                            .tooltip("Copy command"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .font(mono_font(gpui::FontWeight::NORMAL))
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text)
                        .child(approval.command.clone()),
                )
                .when_some(approval.cwd.as_ref(), |this, cwd| {
                    this.child(
                        div()
                            .w_full()
                            .font(mono_font(gpui::FontWeight::NORMAL))
                            .text_size(TYPE_EYEBROW)
                            .text_color(rush.text_subtle)
                            .child(format!("cwd: {cwd}")),
                    )
                }),
        )
        .child(
            h_flex()
                .w_full()
                .items_center()
                .justify_end()
                .gap_2()
                .pt_1()
                .child(
                    Button::new(SharedString::from(format!(
                        "approval-deny-{}",
                        req.request_id
                    )))
                    .custom(deny_variant)
                    .small()
                    .label(req.payload.spec.cancel_label.as_deref().unwrap_or("Deny"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.resolve_input_request(req_id_deny.clone(), None, None, cx);
                    })),
                )
                .when(show_session, |this| {
                    this.child(
                        div()
                            .rounded(RADIUS_SM)
                            .border_1()
                            .border_color(rush.hair2)
                            .child(
                                Button::new(SharedString::from(format!(
                                    "approval-allow-session-{}",
                                    req.request_id
                                )))
                                .custom(approve_variant)
                                .small()
                                .label("Allow for session")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.resolve_input_request(
                                        req_id_session.clone(),
                                        Some(session_values.clone()),
                                        Some(cmd_session.clone()),
                                        cx,
                                    );
                                })),
                            ),
                    )
                })
                .child(
                    div()
                        .rounded(RADIUS_SM)
                        .border_1()
                        .border_color(rush.border_strong)
                        .child(
                            Button::new(SharedString::from(format!(
                                "approval-allow-{}",
                                req.request_id
                            )))
                            .custom(approve_variant)
                            .small()
                            .icon(IconName::Check)
                            .label(req.payload.spec.submit_label.as_deref().unwrap_or("Approve"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.resolve_input_request(
                                    req_id_allow.clone(),
                                    Some(allow_values.clone()),
                                    Some(cmd_allow.clone()),
                                    cx,
                                );
                            })),
                        ),
                ),
        )
        .into_any_element()
}
