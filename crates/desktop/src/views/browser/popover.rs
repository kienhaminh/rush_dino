//! Native GPUI popover overlays for Draft pins and Sent/Replied mini-threads.
//!
//! Rendered strictly above `WKWebView` so chat text, `@mention` pickers, screenshots, and bot
//! replies never enter the web page's WebKit process.

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton, ObjectFit,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window,
    div, img, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, h_flex, text::TextViewStyle, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use super::BrowserPane;
use crate::browser::pins::{BrowserPin, PinStatus, PinTarget};
use crate::content_render::markdown::render_markdown;
use crate::theme::TypeScale as _;
use crate::theme::menu::{DropdownMenu as _, Menu, MenuItem};
use crate::theme::{
    ActiveRushTheme as _, RADIUS_MD, RADIUS_SM, RushTheme, TYPE_MICRO, TYPE_SECONDARY, action_icon,
    checkbox, field_area, floating_surface, ghost_button, loading_line, primary_button,
};
use crate::views::chat::avatar::render_bot_avatar;

const POPOVER_WIDTH: f32 = 340.0;
const POPOVER_MAX_HEIGHT: f32 = 420.0;
const VIEWPORT_MARGIN: f32 = 12.0;

#[derive(Clone)]
struct MentionOption {
    target: PinTarget,
    label: String,
    subtitle: String,
    handle: String,
}

impl BrowserPane {
    fn mention_options(&self, query: &str, cx: &Context<Self>) -> Vec<MentionOption> {
        let q = query.trim().to_ascii_lowercase();
        let mut options = Vec::new();
        let state = self.app_state.read(cx);
        for agent in &state.agents {
            let target = if agent.is_main() {
                PinTarget::Main
            } else {
                PinTarget::Peer {
                    bot_id: agent.id.clone(),
                    name: agent.name.clone(),
                }
            };
            let handle = agent.name.to_ascii_lowercase().replace(' ', "-");
            if q.is_empty() || agent.name.to_ascii_lowercase().contains(&q) || handle.contains(&q) {
                options.push(MentionOption {
                    target,
                    label: agent.name.clone(),
                    subtitle: if agent.is_main() {
                        "Main bot".to_owned()
                    } else {
                        "Direct bot".to_owned()
                    },
                    handle,
                });
            }
        }
        for group in &self.groups {
            let handle = group.title.to_ascii_lowercase().replace(' ', "-");
            if q.is_empty() || group.title.to_ascii_lowercase().contains(&q) || handle.contains(&q)
            {
                options.push(MentionOption {
                    target: PinTarget::Group {
                        group_id: group.id.clone(),
                        title: group.title.clone(),
                    },
                    label: group.title.clone(),
                    subtitle: "Group".to_owned(),
                    handle,
                });
            }
        }
        options.truncate(8);
        options
    }

    pub(super) fn render_pin_popover(
        &mut self,
        area_width: f32,
        area_height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = self.open_pin.clone()?;
        let pin = self.pins.get(&open.pin_id)?.clone();
        if !open.visible {
            return None;
        }
        let rush = *cx.rush_theme();

        let popover_w = POPOVER_WIDTH.min((area_width - VIEWPORT_MARGIN * 2.0).max(260.0));
        let desired_x = open.pos.0 as f32 + 18.0;
        let max_left = (area_width - popover_w - VIEWPORT_MARGIN).max(VIEWPORT_MARGIN);
        let left = if desired_x + popover_w + VIEWPORT_MARGIN <= area_width {
            desired_x.clamp(VIEWPORT_MARGIN, max_left)
        } else {
            (open.pos.0 as f32 - popover_w - 18.0).clamp(VIEWPORT_MARGIN, max_left)
        };
        let top = (open.pos.1 as f32 - 20.0).clamp(
            VIEWPORT_MARGIN,
            (area_height - POPOVER_MAX_HEIGHT).max(VIEWPORT_MARGIN),
        );

        let body = if pin.status == PinStatus::Draft {
            self.render_draft_popover(&pin, rush, window, cx)
        } else {
            self.render_thread_popover(&pin, rush, window, cx)
        };

        Some(
            floating_surface(
                v_flex()
                    .id("browser-pin-popover")
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(popover_w))
                    .max_h(px(POPOVER_MAX_HEIGHT))
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_mouse_down(MouseButton::Right, |_, window, _| window.prevent_default()),
                &rush,
            )
            .child(body)
            .into_any_element(),
        )
    }

    fn target_menu_button(
        &self,
        pin_id: String,
        current: &PinTarget,
        cx: &Context<Self>,
    ) -> AnyElement {
        let pane = cx.entity().downgrade();
        let bots: Vec<(PinTarget, String)> = self
            .app_state
            .read(cx)
            .agents
            .iter()
            .map(|a| {
                let t = if a.is_main() {
                    PinTarget::Main
                } else {
                    PinTarget::Peer {
                        bot_id: a.id.clone(),
                        name: a.name.clone(),
                    }
                };
                (t, a.name.clone())
            })
            .collect();
        let groups: Vec<(PinTarget, String)> = self
            .groups
            .iter()
            .map(|g| {
                (
                    PinTarget::Group {
                        group_id: g.id.clone(),
                        title: g.title.clone(),
                    },
                    g.title.clone(),
                )
            })
            .collect();
        let current_clone = current.clone();
        ghost_button("browser-pin-target")
            .label(current.display_name())
            .icon(if current.is_group() {
                KitIcon::Users
            } else {
                KitIcon::AtSign
            })
            .dropdown_menu(move |menu: Menu, _, _| {
                let mut menu = menu.label("Bots");
                for (target, label) in &bots {
                    let pane = pane.clone();
                    let pin_id = pin_id.clone();
                    let t = target.clone();
                    let checked = *target == current_clone;
                    menu = menu.item(MenuItem::new(label.clone()).checked(checked).on_click(
                        move |_, _, cx| {
                            let _ = pane.update(cx, |this, cx| {
                                this.set_pin_target(&pin_id, t.clone(), cx);
                            });
                        },
                    ));
                }
                if !groups.is_empty() {
                    menu = menu.separator().label("Groups");
                    for (target, label) in &groups {
                        let pane = pane.clone();
                        let pin_id = pin_id.clone();
                        let t = target.clone();
                        let checked = *target == current_clone;
                        menu = menu.item(MenuItem::new(label.clone()).checked(checked).on_click(
                            move |_, _, cx| {
                                let _ = pane.update(cx, |this, cx| {
                                    this.set_pin_target(&pin_id, t.clone(), cx);
                                });
                            },
                        ));
                    }
                }
                menu
            })
            .into_any_element()
    }

    fn render_draft_popover(
        &mut self,
        pin: &BrowserPin,
        rush: RushTheme,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = pin
            .target
            .clone()
            .or_else(|| self.last_target.clone())
            .unwrap_or_else(|| self.app_state.read(cx).current_feedback_target());
        let sending = self.sending_pin_ids.contains(&pin.id);
        let pin_id = pin.id.clone();
        let error_count = pin.console_errors.len();
        let draft_text = self.draft_input.read(cx).value().to_string();
        let mention_q = draft_mention_query(&draft_text);
        let mentions = mention_q
            .as_deref()
            .map(|q| self.mention_options(q, cx))
            .unwrap_or_default();

        let delete_id = pin_id.clone();
        let toggle_shot_id = pin_id.clone();
        let toggle_err_id = pin_id.clone();
        let keep_id = pin_id.clone();
        let send_id = pin_id.clone();
        let send_target = target.clone();

        v_flex()
            .w_full()
            .max_h(px(POPOVER_MAX_HEIGHT))
            .child(
                v_flex()
                    .id("browser-draft-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .pb_2()
                    .gap_2()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(20.0))
                                    .rounded_full()
                                    .bg(rush.accent)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.on_accent)
                                    .child(pin.number.to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .type_size(TYPE_SECONDARY)
                                    .text_color(rush.text_muted)
                                    .child(pin.point.short_label()),
                            )
                            .child(
                                action_icon("browser-pin-delete", KitIcon::Trash, "Delete pin")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_pin(&delete_id, cx);
                                    })),
                            )
                            .child(
                                action_icon("browser-pin-close", KitIcon::X, "Close").on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.close_pin_popover(cx);
                                    }),
                                ),
                            ),
                    )
                    .when_some(
                        pin.screenshot_path
                            .clone()
                            .filter(|p| pin.attach_screenshot && p.is_file()),
                        |col, path| {
                            col.child(
                                h_flex()
                                    .w_full()
                                    .p_1p5()
                                    .rounded(RADIUS_MD)
                                    .bg(rush.inset())
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .w(px(80.0))
                                            .h(px(50.0))
                                            .flex_shrink_0()
                                            .rounded(RADIUS_SM)
                                            .overflow_hidden()
                                            .child(
                                                img(path).size_full().object_fit(ObjectFit::Cover),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .type_size(TYPE_MICRO)
                                            .text_color(rush.text_muted)
                                            .child("Annotated screenshot attached"),
                                    )
                                    .child(
                                        action_icon(
                                            "browser-pin-drop-shot",
                                            KitIcon::X,
                                            "Remove screenshot",
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                this.toggle_pin_screenshot(&toggle_shot_id, cx);
                                            }),
                                        ),
                                    ),
                            )
                        },
                    )
                    .when(error_count > 0, |col| {
                        let checked = pin.attach_errors;
                        let label = if error_count == 1 {
                            "Include 1 console error".to_owned()
                        } else {
                            format!("Include {error_count} console errors")
                        };
                        col.child(
                            checkbox("browser-pin-errors")
                                .label(label)
                                .checked(checked)
                                .on_click(cx.listener(move |this, next: &bool, _, cx| {
                                    if let Some(p) = this.pins.get_mut(&toggle_err_id) {
                                        p.attach_errors = *next;
                                        let _ = this.pins.save();
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child("Send to"),
                            )
                            .child(self.target_menu_button(pin_id.clone(), &target, cx)),
                    )
                    .child(
                        field_area(&self.draft_input, &rush)
                            .min_h(px(64.0))
                            .max_h(px(110.0)),
                    )
                    .when(!mentions.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .id("browser-mentions-list")
                                .w_full()
                                .max_h(px(136.0))
                                .overflow_y_scroll()
                                .rounded(RADIUS_MD)
                                .bg(rush.inset())
                                .p_1()
                                .gap_0p5()
                                .children(mentions.into_iter().enumerate().map(|(i, opt)| {
                                    let pick_id = pin_id.clone();
                                    let pick_target = opt.target.clone();
                                    let handle = opt.handle.clone();
                                    h_flex()
                                        .id(("browser-mention", i))
                                        .w_full()
                                        .px_2()
                                        .py_1()
                                        .rounded(RADIUS_MD)
                                        .cursor_pointer()
                                        .hover(|s| s.bg(rush.fill))
                                        .items_center()
                                        .justify_between()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_draft_mention(
                                                &pick_id,
                                                pick_target.clone(),
                                                &handle,
                                                window,
                                                cx,
                                            );
                                        }))
                                        .child(
                                            div()
                                                .type_size(TYPE_SECONDARY)
                                                .text_color(rush.text)
                                                .child(opt.label),
                                        )
                                        .child(
                                            div()
                                                .type_size(TYPE_MICRO)
                                                .text_color(rush.text_muted)
                                                .child(opt.subtitle),
                                        )
                                })),
                        )
                    }),
            )
            .child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(rush.hair)
                    .items_center()
                    .justify_end()
                    .gap_2()
                    .child(
                        ghost_button("browser-pin-keep-draft")
                            .label("Keep Draft")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.save_draft_note(&keep_id, cx);
                                this.close_pin_popover(cx);
                            })),
                    )
                    .child(
                        primary_button("browser-pin-send")
                            .label(if sending { "Sending…" } else { "Send" })
                            .disabled(sending)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let note = this.draft_input.read(cx).value().to_string();
                                this.send_pins(
                                    vec![send_id.clone()],
                                    send_target.clone(),
                                    Some(note),
                                    cx,
                                );
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_thread_popover(
        &mut self,
        pin: &BrowserPin,
        rush: RushTheme,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = pin.target.clone().unwrap_or(PinTarget::Main);
        let jump_target = target.clone();
        let resolve_id = pin.id.clone();
        let reply_id = pin.id.clone();
        let is_resolved = pin.status == PinStatus::Resolved;
        let waiting = pin.status == PinStatus::Waiting || self.sending_pin_ids.contains(&pin.id);
        let siblings = pin
            .batch_id
            .as_deref()
            .map(|b| self.pins.siblings_in_batch(b, &pin.id))
            .unwrap_or_default();
        let fresh_shot = self.attach_fresh_shot;
        let agents = self.app_state.read(cx).agents.clone();

        v_flex()
            .w_full()
            .max_h(px(POPOVER_MAX_HEIGHT))
            .child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .border_b_1()
                    .border_color(rush.hair)
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .size(px(20.0))
                            .rounded_full()
                            .bg(rush.accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.on_accent)
                            .child(pin.number.to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(target.display_name()),
                    )
                    .child(
                        ghost_button("browser-pin-open-chat")
                            .label("Open Chat")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.app_state.update(cx, |s, cx| {
                                    s.jump_to_feedback_target(&jump_target, cx);
                                });
                            })),
                    )
                    .child(
                        action_icon(
                            "browser-pin-resolve",
                            if is_resolved {
                                KitIcon::RotateCcw
                            } else {
                                KitIcon::Check
                            },
                            if is_resolved { "Reopen" } else { "Resolve" },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_resolved {
                                this.reopen_pin(&resolve_id, cx);
                            } else {
                                this.resolve_pin(&resolve_id, cx);
                            }
                        })),
                    )
                    .child(
                        action_icon("browser-pin-close", KitIcon::X, "Close").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.close_pin_popover(cx);
                            }),
                        ),
                    ),
            )
            .child(
                v_flex()
                    .id("browser-pin-thread-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_3()
                    .gap_2p5()
                    .child(
                        v_flex()
                            .w_full()
                            .gap_1()
                            .child(
                                div()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .child(pin.point.short_label()),
                            )
                            .when(!siblings.is_empty(), |col| {
                                let nums = siblings
                                    .iter()
                                    .map(|n| format!("#{n}"))
                                    .collect::<Vec<_>>()
                                    .join(", ");
                                col.child(
                                    div()
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_subtle)
                                        .child(format!("Sent together with {nums}")),
                                )
                            })
                            .when_some(
                                pin.screenshot_path
                                    .clone()
                                    .filter(|p| pin.attach_screenshot && p.is_file()),
                                |col, path| {
                                    col.child(
                                        div()
                                            .w_full()
                                            .h(px(116.0))
                                            .rounded(RADIUS_MD)
                                            .bg(rush.inset())
                                            .overflow_hidden()
                                            .child(
                                                img(path).size_full().object_fit(ObjectFit::Cover),
                                            ),
                                    )
                                },
                            )
                            .when(!pin.note.trim().is_empty(), |col| {
                                col.child(
                                    div()
                                        .type_size(TYPE_SECONDARY)
                                        .text_color(rush.text)
                                        .child(pin.note.clone()),
                                )
                            }),
                    )
                    .children(pin.replies.iter().enumerate().map(|(i, reply)| {
                        let agent = agents.iter().find(|a| a.matches_id(&reply.author_id));
                        v_flex()
                            .w_full()
                            .gap_1()
                            .pt_2()
                            .border_t_1()
                            .border_color(rush.hair)
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1p5()
                                    .when(!reply.is_operator, |row| {
                                        row.child(render_bot_avatar(
                                            agent,
                                            &reply.author_id,
                                            16.0,
                                            cx,
                                        ))
                                    })
                                    .child(
                                        div()
                                            .type_size(TYPE_MICRO)
                                            .text_color(rush.text_muted)
                                            .child(reply.author_name.clone()),
                                    ),
                            )
                            .child(render_markdown(
                                gpui::SharedString::from(format!("pin-reply-{}-{i}", pin.id)),
                                &reply.body,
                                rush,
                                TextViewStyle::default(),
                            ))
                    }))
                    .when(waiting, |col| {
                        col.child(loading_line("Waiting for reply…", &rush))
                    }),
            )
            .child(
                v_flex()
                    .flex_shrink_0()
                    .p_3()
                    .pt_2()
                    .gap_2()
                    .border_t_1()
                    .border_color(rush.hair)
                    .child(
                        checkbox("browser-reply-fresh-shot")
                            .label("Attach current screenshot")
                            .checked(fresh_shot)
                            .on_click(cx.listener(|this, next: &bool, _, cx| {
                                this.attach_fresh_shot = *next;
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .items_end()
                            .gap_2()
                            .child(
                                field_area(&self.reply_input, &rush)
                                    .flex_1()
                                    .min_h(px(36.0))
                                    .max_h(px(90.0)),
                            )
                            .child(
                                primary_button("browser-pin-reply-send")
                                    .label("Reply")
                                    .disabled(waiting)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.submit_pin_reply(&reply_id, window, cx);
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }
}

/// Extracts the active `@query` suffix from draft comment text, if present.
pub(super) fn draft_mention_query(text: &str) -> Option<String> {
    let at_idx = text.rfind('@')?;
    if at_idx > 0
        && !text[..at_idx]
            .chars()
            .last()
            .is_some_and(|c| c.is_whitespace() || c == '(')
    {
        return None;
    }
    let query = &text[at_idx + 1..];
    if query.chars().any(char::is_whitespace) {
        return None;
    }
    Some(query.to_owned())
}
