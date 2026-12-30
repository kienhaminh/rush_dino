use std::rc::Rc;

use chrono::{DateTime, Local};
use gpui::{
    Anchor, AnyElement, App, ClipboardItem, ElementId, FontWeight, ImageSource,
    InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, img, prelude::FluentBuilder as _,
    px,
};
use gpui_base::motion::Interpolate as _;
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;

use crate::models::AgentSummary;
use crate::theme::TypeScale as _;
use crate::theme::menu::{ContextMenu as _, DropdownMenu as _, Menu};
use crate::theme::{
    ICON_LG, ICON_MD, RADIUS_MD, RADIUS_PILL, RushTheme, SmoothColor, TYPE_MICRO, TYPE_SECONDARY,
    icon_button_xs, transition_f32,
};
use crate::views::chat::avatar::render_bot_avatar;

pub(crate) const MESSAGE_AVATAR_SIZE: f32 = 32.0;
pub(crate) const MESSAGE_GUTTER_GAP: f32 = 10.0;
/// Room above a message that starts a new group (another sender, or minutes later). Space alone
/// separates the groups: the avatar and name at the head of each already mark where it starts.
pub(crate) const MESSAGE_GROUP_GAP: gpui::Pixels = px(10.0);
pub(crate) const GROUP_WINDOW_SECS: i64 = 300;
// All message actions use icon_button_xs. Keep the hit targets at full size
// without wrapping the group in a second padded surface.
const ACTION_SIZE: f32 = 20.0;
const ACTION_GAP: f32 = 2.0;

fn actions_width(count: usize) -> gpui::Pixels {
    px(count as f32 * ACTION_SIZE + count.saturating_sub(1) as f32 * ACTION_GAP)
}

fn header_inset(count: usize) -> gpui::Pixels {
    if count == 0 {
        return px(0.);
    }
    // The actions sit 2px inside the header edge. Leave 6px before them.
    actions_width(count) + px(8.)
}

pub(crate) type MessageMenu = Rc<dyn Fn(Menu, &mut Window, &mut App) -> Menu>;

/// Groups consecutive messages from the same sender when both carry valid RFC3339 timestamps
/// on the same local calendar day and within [`GROUP_WINDOW_SECS`] (5 minutes).
pub(crate) fn should_group_consecutive(
    same_sender: bool,
    prev_iso: Option<&str>,
    curr_iso: Option<&str>,
) -> bool {
    if !same_sender {
        return false;
    }
    let (Some(prev_raw), Some(curr_raw)) = (prev_iso, curr_iso) else {
        return false;
    };
    let (Ok(prev_dt), Ok(curr_dt)) = (
        DateTime::parse_from_rfc3339(prev_raw),
        DateTime::parse_from_rfc3339(curr_raw),
    ) else {
        return false;
    };
    let prev_local = prev_dt.with_timezone(&Local);
    let curr_local = curr_dt.with_timezone(&Local);
    if prev_local.date_naive() != curr_local.date_naive() {
        return false;
    }
    let delta = curr_local.signed_duration_since(prev_local).num_seconds();
    (0..=GROUP_WINDOW_SECS).contains(&delta)
}

/// Formats an RFC3339 timestamp into local `HH:MM` clock time for message headers/gutters.
pub(crate) fn message_clock_time(iso: Option<&str>) -> Option<String> {
    let raw = iso?;
    let dt = DateTime::parse_from_rfc3339(raw).ok()?;
    Some(dt.with_timezone(&Local).format("%H:%M").to_string())
}

pub(crate) fn operator_avatar(rush: RushTheme, cx: &App) -> AnyElement {
    operator_avatar_sized(MESSAGE_AVATAR_SIZE, rush, cx)
}

pub(crate) fn operator_avatar_sized(size: f32, rush: RushTheme, cx: &App) -> AnyElement {
    let icon_size = if size <= 28.0 { ICON_MD } else { ICON_LG };
    match crate::operator_avatar::current_operator_avatar(cx).and_then(|path| {
        crate::operator_avatar::render_operator_avatar_image(&path, size, &cx.svg_renderer())
    }) {
        Some(rendered) => div()
            .size(px(size))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(RADIUS_PILL)
            .border_1()
            .border_color(rush.hair)
            .child(
                img(ImageSource::Render(rendered))
                    .size_full()
                    .rounded(RADIUS_PILL),
            )
            .into_any_element(),
        None => div()
            .size(px(size))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded(RADIUS_PILL)
            .bg(rush.accent_surface)
            .border_1()
            .border_color(rush.hair)
            .child(
                Icon::new(KitIcon::User)
                    .size(icon_size)
                    .text_color(rush.accent_text),
            )
            .into_any_element(),
    }
}

pub(crate) fn bot_message_avatar(
    agent: Option<&AgentSummary>,
    bot_id: &str,
    cx: &App,
) -> AnyElement {
    render_bot_avatar(agent, bot_id, MESSAGE_AVATAR_SIZE, cx)
}

pub(crate) fn copy_action_button(id: impl Into<ElementId>, text: String) -> AnyElement {
    icon_button_xs(id)
        .icon(KitIcon::Copy)
        .tooltip("Copy message")
        .on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        })
        .into_any_element()
}

pub(crate) struct MessageAuthor {
    pub avatar: AnyElement,
    pub name: SharedString,
    pub name_muted: bool,
    pub badge: Option<SharedString>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ThreadSide {
    User,
    Bot,
}

/// Slack-style full-width workplace message row with avatar/gutter, sender header,
/// smooth hover tint, compact continuation support, and one set of message actions.
/// The toolbar stays while the pointer is on it or its menu is open; right-clicking the message
/// opens the same menu as its More button.
#[derive(IntoElement)]
pub(crate) struct SlackMessageRow {
    id: SharedString,
    author: MessageAuthor,
    thread: Option<ThreadSide>,
    body: AnyElement,
    rush: RushTheme,
    compact: bool,
    timestamp: Option<SharedString>,
    header_aside: Option<AnyElement>,
    meta_line: Option<AnyElement>,
    footer: Option<AnyElement>,
    actions: Vec<AnyElement>,
    menu: Option<MessageMenu>,
    more: bool,
}

#[derive(Clone, Copy, Default)]
struct RowPointer {
    row: bool,
    toolbar: bool,
    menu_open: bool,
}

impl SlackMessageRow {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        author: MessageAuthor,
        body: AnyElement,
        rush: RushTheme,
    ) -> Self {
        Self {
            id: id.into(),
            author,
            body,
            rush,
            thread: None,
            compact: false,
            timestamp: None,
            header_aside: None,
            meta_line: None,
            footer: None,
            actions: Vec::new(),
            menu: None,
            more: false,
        }
    }

    pub(super) fn in_thread(mut self, side: Option<ThreadSide>) -> Self {
        self.thread = side;
        self
    }

    pub(crate) fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub(crate) fn timestamp(mut self, timestamp: Option<SharedString>) -> Self {
        self.timestamp = timestamp;
        self
    }

    /// A quiet note on the header line after the time (what led to the message). Set it only on
    /// a row that shows its header.
    pub(crate) fn header_aside(mut self, aside: Option<AnyElement>) -> Self {
        self.header_aside = aside;
        self
    }

    pub(crate) fn meta_line(mut self, meta_line: Option<AnyElement>) -> Self {
        self.meta_line = meta_line;
        self
    }

    pub(crate) fn footer(mut self, footer: Option<AnyElement>) -> Self {
        self.footer = footer;
        self
    }

    pub(crate) fn actions(mut self, actions: Vec<AnyElement>) -> Self {
        self.actions = actions;
        self
    }

    /// What right-clicking the message opens. `more` also ends the toolbar with a More button for
    /// it, for a menu that holds more than the toolbar shows.
    pub(crate) fn menu(mut self, menu: Option<MessageMenu>, more: bool) -> Self {
        self.menu = menu;
        self.more = more;
        self
    }
}

impl RenderOnce for SlackMessageRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let author = self.author;
        let body = self.body;
        let rush = self.rush;
        let threaded = self.thread.is_some();
        let from_user = self.thread == Some(ThreadSide::User);
        let compact = self.compact;
        let timestamp = self.timestamp;
        let mut header_aside = self.header_aside;
        let meta_line = self.meta_line;
        let footer = self.footer;
        let mut actions = self.actions;
        let menu = self.menu;

        let pointer = window.use_keyed_state(
            (ElementId::Name(id.clone()), "message-row-pointer"),
            cx,
            |_, _| RowPointer::default(),
        );
        let state = *pointer.read(cx);
        let active = state.row || state.toolbar || state.menu_open;
        let progress = transition_f32(
            (id.clone(), "message-row-hover"),
            if active { 1.0 } else { 0.0 },
            window,
            cx,
        );

        if self.more
            && let Some(menu) = menu.clone()
        {
            let open_state = pointer.clone();
            actions.push(
                icon_button_xs(SharedString::from(format!("{id}-more")))
                    .icon(KitIcon::Ellipsis)
                    .tooltip("More actions")
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |m, window, cx| {
                        menu(m, window, cx)
                    })
                    .on_open_change(move |open, _, cx| {
                        let open = *open;
                        open_state.update(cx, |s, cx| {
                            if s.menu_open != open {
                                s.menu_open = open;
                                cx.notify();
                            }
                        });
                    })
                    .into_any_element(),
            );
        }

        let row_bg = SmoothColor(gpui::transparent_black())
            .interpolate(&SmoothColor(rush.message_hover()), progress)
            .0;
        let has_actions = !actions.is_empty();
        let action_width = actions_width(actions.len());

        let gutter = if !compact {
            div()
                .w(px(MESSAGE_AVATAR_SIZE))
                .flex_shrink_0()
                .pt(px(2.0))
                .child(author.avatar)
        } else {
            div()
                .w(px(MESSAGE_AVATAR_SIZE))
                .flex_shrink_0()
                .pt(px(3.0))
                .flex()
                .justify_end()
                .when_some(timestamp.clone(), |el, ts| {
                    el.child(
                        div()
                            .tabular_nums()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .opacity(progress)
                            .child(ts),
                    )
                })
        };

        let right_col = v_flex()
            .when(!from_user, |col| col.flex_1())
            .when(from_user, |col| col.max_w(gpui::relative(0.86)))
            .min_w_0()
            .gap_1()
            .when(!compact && !threaded, |col| {
                col.child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_baseline()
                        .gap_2()
                        .pr(header_inset(actions.len()))
                        .child(
                            div()
                                .type_size(TYPE_SECONDARY)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if author.name_muted {
                                    rush.text_muted
                                } else {
                                    rush.text
                                })
                                .child(author.name),
                        )
                        .when_some(author.badge, |hdr, badge| {
                            hdr.child(crate::theme::tag(
                                badge,
                                crate::theme::TagTone::Neutral,
                                &rush,
                            ))
                        })
                        .when_some(timestamp, |hdr, ts| {
                            hdr.child(
                                div()
                                    .tabular_nums()
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text_subtle)
                                    .child(ts),
                            )
                        })
                        .when_some(header_aside.take(), |hdr, aside| {
                            hdr.child(div().min_w_0().self_center().child(aside))
                        }),
                )
            })
            .when(threaded, |col| col.children(header_aside))
            .when(from_user, |col| {
                col.rounded(crate::theme::RADIUS_CAPSULE)
                    .bg(rush.inset())
                    .px_3()
                    .py_2p5()
            })
            .when_some(meta_line, |col, meta| col.child(meta))
            .child(div().w_full().min_w_0().child(body))
            .when_some(footer, |col, f| {
                col.child(div().w_full().min_w_0().pt_0p5().child(f))
            });

        let mut toolbar = (has_actions && (active || progress > 0.01)).then(|| {
            let pointer = pointer.clone();
            h_flex()
                .id((ElementId::Name(id.clone()), "message-toolbar"))
                .items_center()
                .gap(px(ACTION_GAP))
                .opacity(progress)
                .on_hover(move |hovered, _, cx| {
                    pointer.update(cx, |state, cx| {
                        if state.toolbar != *hovered {
                            state.toolbar = *hovered;
                            cx.notify();
                        }
                    });
                })
                .children(actions)
        });

        // A thread has no sender header. Reserve the action slot even while
        // hidden so a hover never reflows the text or moves the next message.
        let content = h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(px(MESSAGE_GUTTER_GAP))
            .when(!threaded, |row| row.child(gutter))
            .when(from_user, |row| {
                row.justify_end()
                    .items_center()
                    .gap_1p5()
                    .when(has_actions, |row| {
                        row.child(
                            h_flex()
                                .w(action_width)
                                .flex_shrink_0()
                                .children(toolbar.take()),
                        )
                    })
            })
            .child(right_col);

        let row = div()
            .id(ElementId::Name(id.clone()))
            .relative()
            .w_full()
            .min_w_0()
            .rounded(RADIUS_MD)
            .when(!threaded, |d| {
                // Only tinted rows supply a hover surface to tables and diagrams.
                d.group(crate::theme::MESSAGE_GROUP)
                    .px_2p5()
                    .py(px(if compact { 3. } else { 6. }))
                    .bg(row_bg)
            })
            .on_hover(move |hovered, _, cx| {
                pointer.update(cx, |state, cx| {
                    if state.row != *hovered {
                        state.row = *hovered;
                        cx.notify();
                    }
                });
            })
            .child(content)
            .when(threaded && !from_user && has_actions, |row| {
                row.child(h_flex().mt_1().h(px(ACTION_SIZE)).children(toolbar.take()))
            })
            .when_some(toolbar, |row, bar| {
                // The header already leaves space for these buttons. Occluding
                // the row would also clear its descendant group-hover styles.
                row.child(
                    bar.absolute()
                        .top(px(if compact { -ACTION_SIZE / 2. } else { 6. }))
                        .right_3(),
                )
            });
        match menu {
            Some(menu) => row
                .context_menu(move |m, window, cx| {
                    let m = if let Some(href) = crate::views::links::hovered_web_link(cx) {
                        crate::views::links::web_link_context_menu(m, href, cx).separator()
                    } else {
                        m
                    };
                    menu(m, window, cx)
                })
                .into_any_element(),
            None => row
                .context_menu(move |m, _, cx| {
                    if let Some(href) = crate::views::links::hovered_web_link(cx) {
                        crate::views::links::web_link_context_menu(m, href, cx)
                    } else {
                        m
                    }
                })
                .into_any_element(),
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, TimeZone as _, Utc};

    use super::*;

    #[cfg(feature = "visual-snapshot")]
    #[gpui::test]
    fn thread_actions_stay_clear_of_the_body_without_reflow(cx: &mut gpui::TestAppContext) {
        struct Probe(ThreadSide);
        impl gpui::Render for Probe {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let body = div()
                    .debug_selector(|| "body".into())
                    .w(px(235.))
                    .h(px(64.));
                let button = div().debug_selector(|| "copy".into()).size(px(ACTION_SIZE));
                div().w(px(336.)).child(
                    SlackMessageRow::new(
                        "thread-row",
                        MessageAuthor {
                            avatar: div().into_any_element(),
                            name: "Dino".into(),
                            name_muted: false,
                            badge: None,
                        },
                        body.into_any_element(),
                        RushTheme::light(),
                    )
                    .in_thread(Some(self.0))
                    .actions(vec![button.into_any_element()]),
                )
            }
        }

        cx.update(|app| {
            gpui_component::init(app);
            crate::theme::init_theme(app);
            app.set_reduce_motion(true);
        });
        for side in [ThreadSide::User, ThreadSide::Bot] {
            let (_, cx) = cx.add_window_view(|_, _| Probe(side));
            cx.run_until_parked();
            let before = cx.debug_bounds("body").unwrap();
            cx.simulate_mouse_move(before.center(), None, Default::default());
            cx.run_until_parked();
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
            assert_eq!(cx.debug_bounds("body"), Some(before));
            let copy = cx.debug_bounds("copy").unwrap();
            match side {
                ThreadSide::User => assert!(copy.right() <= before.left()),
                ThreadSide::Bot => assert!(copy.top() >= before.bottom()),
            }
        }
    }

    #[test]
    fn thread_reserves_only_the_visible_button_widths_and_gaps() {
        assert_eq!(actions_width(0), px(0.));
        assert_eq!(actions_width(1), px(20.));
        assert_eq!(actions_width(2), px(42.));
    }

    #[test]
    fn header_only_reserves_the_actions_present() {
        assert_eq!(header_inset(0), px(0.));
        assert_eq!(header_inset(1), px(28.));
        assert_eq!(header_inset(2), px(50.));
        assert_eq!(header_inset(3), px(72.));
    }

    fn rfc3339_local(year: i32, month: u32, day: u32, hour: u32, min: u32, sec: u32) -> String {
        Local
            .with_ymd_and_hms(year, month, day, hour, min, sec)
            .single()
            .expect("valid local datetime")
            .to_rfc3339()
    }

    #[test]
    fn groups_same_sender_within_five_minutes_on_same_day() {
        let t0 = rfc3339_local(2026, 6, 15, 10, 0, 0);
        let t_within = rfc3339_local(2026, 6, 15, 10, 4, 59);
        let t_exact = rfc3339_local(2026, 6, 15, 10, 5, 0);
        let t_over = rfc3339_local(2026, 6, 15, 10, 5, 1);

        assert!(should_group_consecutive(true, Some(&t0), Some(&t_within)));
        assert!(should_group_consecutive(true, Some(&t0), Some(&t_exact)));
        assert!(!should_group_consecutive(true, Some(&t0), Some(&t_over)));
    }

    #[test]
    fn rejects_grouping_across_sender_day_or_invalid_timestamps() {
        let t_late = rfc3339_local(2026, 6, 15, 23, 59, 0);
        let t_next_day = rfc3339_local(2026, 6, 16, 0, 1, 0);
        let t_earlier = rfc3339_local(2026, 6, 15, 23, 58, 0);

        assert!(!should_group_consecutive(
            false,
            Some(&t_earlier),
            Some(&t_late)
        ));
        assert!(!should_group_consecutive(
            true,
            Some(&t_late),
            Some(&t_next_day)
        ));
        assert!(!should_group_consecutive(
            true,
            Some(&t_late),
            Some(&t_earlier)
        ));
        assert!(!should_group_consecutive(true, None, Some(&t_late)));
        assert!(!should_group_consecutive(true, Some(&t_late), None));
        assert!(!should_group_consecutive(
            true,
            Some("not-a-timestamp"),
            Some(&t_late)
        ));
    }

    #[test]
    fn message_clock_time_formats_local_hh_mm() {
        let local_sample = Local
            .with_ymd_and_hms(2026, 6, 15, 9, 7, 42)
            .single()
            .expect("valid local datetime");
        let utc_iso = local_sample.with_timezone(&Utc).to_rfc3339();
        assert_eq!(message_clock_time(Some(&utc_iso)).as_deref(), Some("09:07"));

        let offset = FixedOffset::east_opt(0).unwrap();
        let raw_iso = offset
            .with_ymd_and_hms(2026, 6, 15, 12, 0, 0)
            .single()
            .unwrap()
            .to_rfc3339();
        let expected = DateTime::parse_from_rfc3339(&raw_iso)
            .unwrap()
            .with_timezone(&Local)
            .format("%H:%M")
            .to_string();
        assert_eq!(message_clock_time(Some(&raw_iso)), Some(expected));
        assert_eq!(message_clock_time(None), None);
        assert_eq!(message_clock_time(Some("bad")), None);
    }
}
