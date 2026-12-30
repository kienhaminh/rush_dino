//! Same view in the interactive gallery and the visual snapshot runner.
use gpui::{
    AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement, Render, StatefulInteractiveElement as _, Styled, Window, div, px,
};
use gpui_component::{
    Disableable,
    color_picker::ColorPickerState,
    h_flex,
    input::{Input, InputState, TextareaState},
    slider::SliderState,
    v_flex,
};
use gpui_kit_assets::IconName;
use rushdino_desktop::theme::menu::{DropdownMenu as _, MenuItem};
use rushdino_desktop::theme::{
    self as t, ActiveRushTheme as _, AppearancePreference, DotTone, RushTheme, TagTone,
    TypeScale as _,
};

pub const PAGES: [&str; 7] = [
    "Buttons",
    "Fields",
    "Selection",
    "Feedback",
    "Foundations",
    "Details",
    "Sizes",
];

pub struct Gallery {
    pub(super) page: usize,
    fields: [Entity<InputState>; 4],
    notes: Entity<TextareaState>,
    amounts: [Entity<SliderState>; 2],
    color: Entity<ColorPickerState>,
    period: usize,
    region: &'static str,
    checked: bool,
    enabled: bool,
    feedback: String,
}

fn row(name: &'static str, r: &RushTheme) -> Div {
    h_flex()
        .w_full()
        .items_center()
        .gap_4()
        .min_h(px(44.))
        .child(
            div()
                .w(px(136.))
                .flex_shrink_0()
                .type_size(t::TYPE_SECONDARY)
                .text_color(r.text_muted)
                .child(name),
        )
}

impl Gallery {
    pub fn new(page: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            page,
            fields: [
                "Name your workspace",
                "Search files",
                "Required",
                "Read only",
            ]
            .map(|p| cx.new(|cx| InputState::new(window, cx).placeholder(p))),
            notes: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 4)
                    .placeholder("Add a note…")
            }),
            amounts: [(0.0, 40.0), (-50.0, -15.0)].map(|(min, amount)| {
                cx.new(|_| {
                    SliderState::new()
                        .min(min)
                        .max(min + 100.0)
                        .step(1.0)
                        .default_value(amount)
                })
            }),
            color: cx.new(|cx| {
                ColorPickerState::new(window, cx).default_value(RushTheme::light().accent)
            }),
            period: 1,
            region: "This computer",
            checked: true,
            enabled: false,
            feedback: String::new(),
        }
    }

    fn buttons(&self, r: &RushTheme, cx: &mut Context<Self>) -> Div {
        let mut content = v_flex().gap_3();
        for (i, name) in ["Primary", "Secondary", "Ghost", "Destructive", "Removal"]
            .into_iter()
            .enumerate()
        {
            let make = |state| {
                let id = ("sample", i * 3 + state);
                let button = match i {
                    0 => t::primary_button(id),
                    1 => t::secondary_button(id),
                    2 => t::ghost_button(id),
                    3 => t::destructive_button(id),
                    _ => t::removal_button(id),
                };
                button
                    .label(["Connect", "Edit", "Cancel", "Delete", "Remove"][i])
                    .disabled(state == 1)
                    .loading(state == 2)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.feedback = format!("{name} pressed");
                        cx.notify();
                    }))
            };
            content = content
                .child(row(name, r).children((0..3).map(|s| h_flex().flex_1().child(make(s)))));
        }
        content
            .child(
                row("Icon buttons", r)
                    .child(
                        t::action_icon("copy", IconName::Copy, "Copy").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.feedback = "Copy pressed".into();
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        t::corner_icon("corner", IconName::Code, "View source").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.feedback = "View source pressed".into();
                                cx.notify();
                            }),
                        ),
                    )
                    .child(t::action_icon("off", IconName::Copy, "Unavailable").disabled(true)),
            )
            .child(t::note(
                if self.feedback.is_empty() {
                    "Try a button or use Tab to inspect focus."
                } else {
                    &self.feedback
                },
                r,
            ))
    }

    fn fields(&self, r: &RushTheme) -> Div {
        v_flex()
            .gap_3()
            .child(
                row("Default", r).child(
                    div()
                        .flex_1()
                        .child(t::field_control(Input::new(&self.fields[0]), r)),
                ),
            )
            .child(
                row("Compact", r).child(
                    div()
                        .flex_1()
                        .child(t::field_control(Input::new(&self.fields[1]), r)),
                ),
            )
            .child(
                row("Invalid", r).child(
                    v_flex()
                        .flex_1()
                        .gap_1p5()
                        .child(t::field_invalid(
                            t::field_control(Input::new(&self.fields[2]), r),
                            true,
                            r,
                        ))
                        .child(t::error_line("Enter a workspace name.", r)),
                ),
            )
            .child(
                row("Disabled", r).child(div().flex_1().child(t::field_disabled(
                    t::field_control(Input::new(&self.fields[3]), r),
                    true,
                    r,
                ))),
            )
            .child(row("Multiline", r).child(div().flex_1().child(t::field_area(&self.notes, r))))
            .child(
                row("Command", r).child(div().flex_1().child(t::command_field(
                    "rushdino start",
                    t::action_icon("command", IconName::Copy, "Copy command").on_click(
                        |_, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                "rushdino start".into(),
                            ))
                        },
                    ),
                    r,
                ))),
            )
    }

    fn selection(&self, r: &RushTheme, window: &Window, cx: &mut Context<Self>) -> Div {
        let model = cx.entity();
        let owner = cx.entity();
        let region = self.region;
        let choices = [(0, "Day"), (1, "Week"), (2, "Month")];
        v_flex()
            .gap_3()
            .child(row("Segmented", r).child(t::segmented_control(
                "period",
                &choices,
                self.period,
                r,
                move |p, _, cx| {
                    model.update(cx, |this, cx| {
                        this.period = p;
                        cx.notify();
                    })
                },
            )))
            .child(
                row("Disabled", r)
                    .child(t::segmented("locked", &choices, 0, r, |_, _, _| {}).disabled(true)),
            )
            .child(row("Select", r).child(div().w(px(220.)).child(
                t::select_button("server", region, r).dropdown_menu(move |menu, _, _| {
                    let mut menu = menu.min_w(px(220.));
                    for name in ["This computer", "Remote server"] {
                        let owner = owner.clone();
                        menu = menu.item(MenuItem::new(name).checked(name == region).on_click(
                            move |_, _, cx| {
                                owner.update(cx, |g, cx| {
                                    g.region = name;
                                    cx.notify();
                                })
                            },
                        ));
                    }
                    menu
                }),
            )))
            .child(
                row("Color", r)
                    .child(div().w(px(220.)).child(t::color_select(
                        &self.color,
                        Vec::new(),
                        "Fill",
                        r,
                        window,
                        cx,
                    )))
                    .child(div().w(px(220.)).child(t::select_button_led(
                        "named-color",
                        Some(t::swatch(r.accent, r).into_any_element()),
                        "accent",
                        r,
                    ))),
            )
            .child(
                row("Checkbox", r)
                    .child(
                        t::checkbox("checkbox")
                            .label("Include files")
                            .checked(self.checked)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.checked = *v;
                                cx.notify();
                            })),
                    )
                    .child(t::checkbox("partial").label("Mixed").indeterminate(true))
                    .child(t::checkbox("inactive").label("Disabled").disabled(true)),
            )
            .child(
                row("Switch", r)
                    .child(
                        t::toggle("switch", r)
                            .accessibility_label("Notifications")
                            .checked(self.enabled)
                            .on_change(cx.listener(|this, v: &bool, _, cx| {
                                this.enabled = *v;
                                cx.notify();
                            })),
                    )
                    .child(
                        t::toggle("locked-switch", r)
                            .accessibility_label("Locked")
                            .checked(true)
                            .disabled(true),
                    ),
            )
            .child(
                row("Slider", r).child(
                    h_flex()
                        .w(px(440.))
                        .gap_4()
                        .child(t::slider_row("Smooth", &self.amounts[0], r))
                        .child(t::slider_row("Chin", &self.amounts[1], r)),
                ),
            )
            .child(
                row("Playback", r).child(
                    v_flex().w(px(320.)).gap_2()
                        .child(t::playback_track("Video", &self.amounts[0], &[], r))
                        .child(t::playback_track("Audio", &self.amounts[1], &[0.2,0.7,0.4,0.6,0.9,0.3,0.1], r))
                ),
            )
            .child(
                row("Choice card", r).child(
                    t::choice_card("choice", r)
                        .child(t::choice_question(
                            "Which branch should I merge?",
                            Some("Both pass their checks.".into()),
                            r,
                        ))
                        .child(t::choice_row(
                            "choice-dev",
                            "dev",
                            Some("Ships with the next release".into()),
                            true,
                            t::ChoicePick::Answer,
                            r,
                        ))
                        .child(t::choice_row(
                            "choice-main",
                            "main",
                            None,
                            false,
                            t::ChoicePick::Answer,
                            r,
                        ))
                        .child(t::choice_footer(
                            "Or reply in chat",
                            [t::ghost_button("choice-skip")
                                .label("Skip")
                                .into_any_element()],
                            r,
                        )),
                ),
            )
            .child(row("Table", r).child({
                let headers: Vec<String> =
                    ["Bot", "Model", "Runs", "Cost"].map(String::from).to_vec();
                let rows: Vec<Vec<String>> = [
                    ["Architect", "claude-opus-5-5", "3", "$4.21"],
                    ["Builder", "gpt-5.5-codex", "17", "$12.80"],
                    ["Reviewer", "claude-sonnet-5-6", "41", "$20.05"],
                ]
                .map(|row| row.map(String::from).to_vec())
                .to_vec();
                let sized: Vec<String> = headers
                    .iter()
                    .map(|name| format!("{name}{}", t::SORT_MARK_ROOM))
                    .collect();
                let columns = t::table_columns(&sized, &rows);
                let text = t::table_text(&headers, &rows);
                let cell = |text: &String| gpui::div().child(text.clone()).into_any_element();
                t::data_table(
                    "table",
                    &columns,
                    headers
                        .iter()
                        .enumerate()
                        .map(|(ix, name)| {
                            t::sort_heading(
                                ("table-sort", ix),
                                name.clone(),
                                (ix == 3).then_some(true),
                                columns[ix],
                                r,
                            )
                            .into_any_element()
                        })
                        .collect(),
                    rows.iter()
                        .map(|row| row.iter().map(cell).collect())
                        .collect(),
                    r,
                )
                .copyable(move || text.clone())
            }))
            .child(
                row("Notes", r).child(
                    v_flex()
                        .w(px(420.))
                        .gap_2()
                        .child(t::callout(
                            IconName::Info,
                            TagTone::Accent,
                            Some("A new version is ready".into()),
                            div().child("It opens the next time you start the app."),
                            r,
                        ))
                        .child(t::callout(
                            IconName::TriangleAlert,
                            TagTone::Attention,
                            None,
                            div().child("The disk is nearly full. 1.2 GB is left for backups, and one takes about 600 MB."),
                            r,
                        )),
                ),
            )
            .child(
                row("Shares and marks", r).child(
                    v_flex()
                        .w(px(320.))
                        .gap_4()
                        .child(t::named_value(
                            "Storage",
                            "62%",
                            t::share_bar(0.62, r.accent, r),
                            r,
                        ))
                        .child(t::named_value(
                            "Only just started",
                            "1%",
                            t::share_bar(0.01, r.accent, r),
                            r,
                        ))
                        .child(h_flex().gap_2().children(r.series_marks().into_iter().map(
                            |color| {
                                div()
                                    .w(px(28.))
                                    .h(px(28.))
                                    .rounded_t(t::BAR_CORNER)
                                    .bg(color)
                            },
                        ))),
                ),
            )
            .child(row("Table too wide to fit", r).child({
                let headers: Vec<String> = ["Host", "Good for", "What to prepare", "Main risk"]
                    .map(String::from)
                    .to_vec();
                let rows: Vec<Vec<String>> = [
                    [
                        "Railway",
                        "A server that stays on without a machine to look after",
                        "A deploy token, a volume for the database, a domain name",
                        "Without a volume, every deploy starts from an empty database",
                    ],
                    [
                        "Own VPS",
                        "Full control over the machine and its network",
                        "Docker, a certificate, a daily backup somewhere else",
                        "Updates and disk space are yours to watch",
                    ],
                ]
                .map(|row| row.map(String::from).to_vec())
                .to_vec();
                let columns = t::table_columns(&headers, &rows);
                let cells = move || {
                    let draw = |row: &Vec<String>| {
                        row.iter()
                            .map(|text| gpui::div().child(text.clone()).into_any_element())
                            .collect::<Vec<_>>()
                    };
                    (draw(&headers), rows.iter().map(draw).collect())
                };
                let (header, body) = cells();
                t::data_table("wide-table", &columns, header, body, r)
                    .viewable(cells)
                    .menu(|menu, _, _| {
                        menu.item(t::menu::MenuItem::new("Copy as CSV"))
                            .item(t::menu::MenuItem::new("Copy as TSV"))
                    })
            }))
            .child(
                row("Pick several", r).child(
                    t::choice_card("ticks", r)
                        .child(t::choice_question("Which checks should run?", None, r))
                        .child(t::choice_row(
                            "tick-tests",
                            "Tests",
                            None,
                            false,
                            t::ChoicePick::Tick(true),
                            r,
                        ))
                        .child(t::choice_row(
                            "tick-lint",
                            "Lint",
                            None,
                            false,
                            t::ChoicePick::Tick(false),
                            r,
                        ))
                        .child(t::choice_footer(
                            "Or reply in chat",
                            [
                                t::ghost_button("ticks-skip")
                                    .label("Skip")
                                    .into_any_element(),
                                t::primary_button("ticks-send")
                                    .label("Send")
                                    .into_any_element(),
                            ],
                            r,
                        )),
                ),
            )
            .child(t::detail_heading("Servers", r))
            .child(t::detail_list(
                ["Personal", "Studio", "Archive"]
                    .into_iter()
                    .enumerate()
                    .map(|(i, name)| {
                        t::list_row()
                            .child(t::status_dot(
                                [DotTone::Ok, DotTone::Live, DotTone::Idle][i],
                                r,
                            ))
                            .child(div().flex_1().child(name))
                            .child(t::note(["Connected", "Syncing", "Offline"][i], r))
                            .into_any_element()
                    }),
                r,
            ))
    }

    fn feedback(&self, r: &RushTheme, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_3()
            .child(
                row("Tags", r)
                    .child(t::tag("Shared", TagTone::Neutral, r))
                    .child(t::tag("Needs review", TagTone::Attention, r))
                    .child(t::tag("Connected", TagTone::Success, r))
                    .child(t::tag("Failed", TagTone::Danger, r)),
            )
            .child(
                row("Status", r).children(
                    [
                        (DotTone::Ok, "Ready"),
                        (DotTone::Idle, "Idle"),
                        (DotTone::Live, "Live"),
                        (DotTone::Attention, "Review"),
                        (DotTone::Bad, "Error"),
                        (DotTone::Stopped, "Stopped"),
                    ]
                    .map(|(tone, label)| {
                        h_flex()
                            .gap_1p5()
                            .child(t::status_dot(tone, r))
                            .child(label)
                    }),
                ),
            )
            .child(row("Activity", r).child(t::live_label("Reading files", r)))
            .child(row("Loading", r).child(t::loading_line("Looking for servers…", r)))
            .child(
                row("Skeleton", r).child(div().w(px(240.0)).children((0..2).map(|n| {
                    t::skeleton_row(
                        "gallery-skeleton",
                        n,
                        Some(px(32.0)),
                        t::TYPE_BODY,
                        Some(t::TYPE_MICRO),
                        r,
                        cx,
                    )
                    .py(px(6.0))
                }))),
            )
            .child(
                row("Section error", r).child(div().flex_1().child(t::section_error(
                    "The server took too long to answer.",
                    t::retry_button("retry").on_click(cx.listener(|this, _, _, cx| {
                        this.feedback = "Retry requested".into();
                        cx.notify();
                    })),
                    r,
                ))),
            )
            .child(
                row("Confirmation", r).child(
                    t::removal_button("confirm")
                        .label("Remove server…")
                        .on_click(|_, window, cx| {
                            t::confirm_dialog(
                                t::Confirm {
                                    title: "Remove server?".into(),
                                    body: "This preview won’t change your saved servers.".into(),
                                    action: "Remove".into(),
                                    destructive: true,
                                },
                                |_, _| {},
                                window,
                                cx,
                            )
                        }),
                ),
            )
            .child(t::note(self.feedback.clone(), r))
            .child(div().h(px(130.)).child(t::notice(
                "No matching tasks",
                "Try a shorter search or clear the filter.",
                None,
                r,
            )))
    }

    fn details(&self, r: &RushTheme, cx: &mut Context<Self>) -> Div {
        use rushdino_desktop::views::settings::{settings_group, settings_row};
        let edit = if self.feedback == "editing" {
            h_flex()
                .gap_2()
                .child(
                    div()
                        .w(px(180.))
                        .child(t::field_control(Input::new(&self.fields[0]), r)),
                )
                .child(t::ghost_button("done").label("Done").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.feedback.clear();
                        cx.notify();
                    },
                )))
        } else {
            let name = self.fields[0].read(cx).value();
            h_flex()
                .gap_2()
                .child(
                    t::note(
                        if name.trim().is_empty() {
                            "Studio"
                        } else {
                            name.trim()
                        },
                        r,
                    )
                    .max_w(px(180.))
                    .truncate(),
                )
                .child(
                    t::action_icon("edit", IconName::Pencil, "Edit name").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.feedback = "editing".into();
                            cx.notify();
                        },
                    )),
                )
        };
        let rows = [
            settings_row(
                "Name",
                None,
                Some("The name shown in your sidebar.".into()),
                [edit.into_any_element()],
                r,
            )
            .into_any_element(),
            settings_row(
                "Connection",
                None,
                Some("Where your workspace runs.".into()),
                [t::note(self.region, r).into_any_element()],
                r,
            )
            .into_any_element(),
            settings_row(
                "Notifications",
                None,
                Some("Let me know when a task finishes.".into()),
                [t::toggle("details-notifications", r)
                    .checked(self.enabled)
                    .on_change(cx.listener(|this, v: &bool, _, cx| {
                        this.enabled = *v;
                        cx.notify();
                    }))
                    .into_any_element()],
                r,
            )
            .into_any_element(),
            settings_row(
                "Version",
                None,
                None,
                [t::note(env!("CARGO_PKG_VERSION"), r).into_any_element()],
                r,
            )
            .into_any_element(),
        ];
        let mut group = settings_group(Some("Workspace"), None, None, rows, r);
        if let Some(meta) = t::meta_row(["Dino", "1 task", "2 occurrences"], r) {
            group = group.child(meta);
        }
        let open = self.checked;
        group
            .child(
                v_flex()
                    .w_full()
                    .child(
                        t::disclosure_row("details-checks", "Checks", "3 passing", open, r)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.checked = !this.checked;
                                cx.notify();
                            })),
                    )
                    .child(t::reveal(
                        "details-checks-part",
                        open,
                        div()
                            .pl(t::DISCLOSURE_INSET)
                            .py_1()
                            .child(t::note("What the row opens unfolds from it.", r)),
                    )),
            )
            .child(v_flex().w(px(320.)).children(
                [("Release notes", true), ("Code review", false)].map(|(name, open)| {
                    t::pick_row(h_flex().id(name).px_2().py_2(), open, r).child(name)
                }),
            ))
            .child(
                t::sheet_surface(v_flex().w(px(320.)).p_2(), r)
                    .child(t::option_heading(None, "Used by Your Bots", r))
                    .child(
                        t::option_row("option-on", "Everyday model", true, true, r)
                            .child(t::option_note("Dino", r)),
                    )
                    .child(
                        t::option_row("option-off", "Careful model", false, false, r)
                            .child(t::tag("Free", TagTone::Success, r)),
                    )
                    .child(t::option_led(
                        "option-act",
                        Some(t::option_mark(IconName::Settings, r).into_any_element()),
                        "Manage Providers",
                        false,
                        r,
                    )),
            )
    }

    /// Every control at the one size, then the same size in a dialog, a row and a toolbar
    /// (`DESIGN_RULES.md` "Controls").
    fn sizes(&self, r: &RushTheme, cx: &mut Context<Self>) -> Div {
        let choices = [(0, "Day"), (1, "Week"), (2, "Month")];
        let pick = |_: usize, _: &mut Window, _: &mut gpui::App| {};
        let buttons = h_flex()
            .gap_2()
            .child(t::primary_button("size-primary").label("Save"))
            .child(t::secondary_button("size-secondary").label("Duplicate"))
            .child(t::ghost_button("size-ghost").label("Install Guide"))
            .child(t::destructive_button("size-destructive").label("Delete"))
            .child(t::removal_button("size-removal").label("Remove"))
            .child(t::action_icon("size-icon", IconName::Copy, "Copy"));
        let inputs = h_flex()
            .gap_2()
            .child(
                div()
                    .w(px(200.))
                    .child(t::field_control(Input::new(&self.fields[0]), r)),
            )
            .child(
                div()
                    .w(px(150.))
                    .child(t::select_button("size-select", self.region, r)),
            )
            .child(t::segmented("size-seg", &choices, self.period, r, pick));
        let dialog = t::floating_surface(v_flex().w(px(420.)).p_5().gap_3(), r)
            .child(t::toolbar_title(div()).child("Rename workspace"))
            .child(t::form_field(
                "Name",
                t::field_control(Input::new(&self.fields[0]), r),
                r,
            ))
            .child(
                t::dialog_footer()
                    .child(t::cancel_button("size-dialog-cancel"))
                    .child(t::primary_button("size-dialog-save").label("Save")),
            );
        let list_row = h_flex()
            .w(px(520.))
            .rounded(t::RADIUS_LG)
            .bg(r.item)
            .h(t::LIST_ROW_HEIGHT)
            .px_4()
            .gap_3()
            .items_center()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child("Telegram")
                    .child(t::note("Chat with this bot", r)),
            )
            .child(t::secondary_button("size-row-edit").label("Connect"))
            .child(t::action_icon("size-row-more", IconName::Ellipsis, "More"));
        // A page's header row: the title bare, the controls on capsules grouped by what they do.
        let header = h_flex()
            .gap_2()
            .items_center()
            .on_children_prepainted(|bounds, _, _| {
                let [title, controls @ ..] = bounds.as_slice() else {
                    return;
                };
                for control in controls {
                    debug_assert_eq!(control.size.height, t::TOOLBAR_HEIGHT);
                    debug_assert!((control.center().y - title.center().y).abs() <= px(0.5));
                }
            })
            .child(t::toolbar_title(div()).child("My Space"))
            .child(t::segmented("size-header-seg", &choices, self.period, r, pick).toolbar())
            .child(div().w(px(120.)).child(
                t::toolbar_search(&self.fields[1], r).on_children_prepainted(|bounds, _, _| {
                    if let [glass, input] = bounds.as_slice() {
                        debug_assert_eq!(glass.center().y, input.center().y);
                        debug_assert_eq!(input.size.height, t::TOOLBAR_HEIGHT);
                    }
                }),
            ))
            .child(t::toolbar_group(
                [
                    t::action_icon("size-header-undo", IconName::Undo2, "Undo"),
                    t::action_icon("size-header-redo", IconName::Redo2, "Redo").disabled(true),
                ],
                r,
            ))
            .child(t::toolbar_button("size-header-sort", r).child(t::menu_label("Newest first", r)))
            .child(t::toolbar_primary("size-header-export").label("Export"));
        let toolbar = h_flex()
            .gap_2()
            .child(div().w(px(180.)).child(t::search_field(&self.fields[1], r)))
            .child(
                t::secondary_button("size-toolbar-filters")
                    .icon(IconName::ListFilter)
                    .label("Filters"),
            )
            .child(
                t::menu_button("size-toolbar-menu", "All files", r).dropdown_menu(|menu, _, _| {
                    menu.min_w(px(200.))
                        .item(
                            MenuItem::new("New folder")
                                .icon(IconName::Folder)
                                .keys("⇧⌘N"),
                        )
                        .item(MenuItem::new("Copy").keys("⌘C"))
                }),
            )
            .child(t::segmented(
                "size-toolbar-seg",
                &choices,
                self.period,
                r,
                pick,
            ));
        let _ = cx;
        v_flex()
            .gap_3()
            .child(row("Buttons (28)", r).child(buttons))
            .child(row("Inputs (28)", r).child(inputs))
            .child(t::detail_heading("The same size everywhere", r))
            .child(row("Dialog", r).child(dialog))
            .child(row("Row", r).child(list_row))
            .child(row("Toolbar", r).child(toolbar))
            .child(row("Header (36)", r).child(header))
    }

    fn foundations(&self, r: &RushTheme) -> Div {
        let scale = [
            ("Heading", t::TYPE_HEADING),
            ("Title", t::TYPE_TITLE),
            ("Headline", t::TYPE_HEADLINE),
            ("Body", t::TYPE_BODY),
            ("Secondary", t::TYPE_SECONDARY),
            ("Micro", t::TYPE_MICRO),
            ("Eyebrow", t::TYPE_EYEBROW),
        ];
        v_flex()
            .gap_1()
            .children(scale.map(|(name, size)| {
                row(name, r)
                    .child(div().type_size(size).child("RushDino  Aa 0123"))
                    .child(t::note(
                        format!("{} / {}", f32::from(size), f32::from(t::line_height(size))),
                        r,
                    ))
            }))
            .child(
                row("Surfaces", r).children(
                    [
                        ("Chrome", r.chrome),
                        ("Item", r.item),
                        ("Fill", r.fill),
                        ("Selected", r.selection),
                        ("Accent", r.accent_surface),
                    ]
                    .map(|(s, c)| div().rounded(t::RADIUS_MD).px_3().py_2().bg(c).child(s)),
                ),
            )
            .child(
                row("Elevation", r)
                    .child(
                        div()
                            .px_4()
                            .py_3()
                            .rounded(t::RADIUS_LG)
                            .bg(r.surface)
                            .border_1()
                            .border_color(r.hair)
                            .shadow(r.shadow_lift())
                            .child("Lifted"),
                    )
                    .child(t::floating_surface(div().px_4().py_3(), r).child("Floating surface")),
            )
            .child(
                row("Stage and dock", r).child(
                    div()
                        .relative()
                        .w(px(360.))
                        .h(px(140.))
                        .child(t::stage_glow(r))
                        .child(t::dock(
                            [
                                t::action_icon("dock-out", IconName::Minus, "Zoom out")
                                    .into_any_element(),
                                t::dock_number("100%".into(), 44., r),
                                t::action_icon("dock-in", IconName::Plus, "Zoom in")
                                    .into_any_element(),
                                t::dock_gap(r).into_any_element(),
                                t::action_icon("dock-fit", IconName::Maximize, "Fit")
                                    .into_any_element(),
                            ],
                            r,
                        )),
                ),
            )
            .child(
                row("Portrait light", r).child(div().p_4().child(t::portrait_aura(
                    div().size(px(72.)).rounded(t::RADIUS_PILL).bg(r.accent),
                    px(72.),
                    r.accent,
                    r,
                ))),
            )
    }
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let r = *cx.rush_theme();
        let model = cx.entity();
        let content = match self.page {
            0 => self.buttons(&r, cx),
            1 => self.fields(&r),
            2 => self.selection(&r, window, cx),
            3 => self.feedback(&r, cx),
            4 => self.foundations(&r),
            5 => self.details(&r, cx),
            _ => self.sizes(&r, cx),
        };
        t::toolbar_page(v_flex().size_full(), &r)
            .text_color(r.text)
            .type_size(t::TYPE_SECONDARY)
            .child(
                h_flex()
                    .flex_shrink_0()
                    .h(px(72.))
                    .px_8()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(r.hair)
                    .child(
                        h_flex()
                            .gap_3()
                            .child(t::page_title(div()).child("RushDino"))
                            .child(t::note("Component gallery", &r)),
                    )
                    .child(t::segmented_control(
                        "appearance",
                        &[(false, "Light"), (true, "Dark")],
                        r.is_dark,
                        &r,
                        |dark, w, cx| {
                            t::apply_appearance(
                                if dark {
                                    AppearancePreference::Dark
                                } else {
                                    AppearancePreference::Light
                                },
                                Some(w),
                                cx,
                            );
                            cx.refresh_windows();
                        },
                    )),
            )
            .child(
                v_flex()
                    .id(("gallery-page", self.page))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px_8()
                    .py_6()
                    .gap_6()
                    .child(t::segmented_control(
                        "gallery-tabs",
                        &PAGES.map(|p| (p, p)),
                        PAGES[self.page],
                        &r,
                        move |tab, _, cx| {
                            model.update(cx, |this, cx| {
                                this.page = PAGES.iter().position(|p| *p == tab).unwrap();
                                this.feedback.clear();
                                cx.notify();
                            })
                        },
                    ))
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .type_size(t::TYPE_HEADING)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(PAGES[self.page]),
                            )
                            .child(t::note(
                                [
                                    "Available, disabled and loading, from left to right.",
                                    "Click or tab into each field to inspect focus.",
                                    "Try the controls with a mouse or keyboard.",
                                    "Status, recovery and confirmation patterns.",
                                    "The system's typeface — Type size / line height in pixels.",
                                    "Edit the workspace name or toggle notifications to try the controls.",
                                    "One size, 28px, for every button, field, select and segmented control, wherever it sits.",
                                ][self.page],
                                &r,
                            )),
                    )
                    .child(content.flex_shrink_0()),
            )
    }
}
