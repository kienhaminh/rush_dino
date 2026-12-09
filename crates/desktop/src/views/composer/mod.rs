//! The chat box every bot chat and file window uses (RushDino Mock, Composer-States).
//!
//! One line by default; from two lines, or with attachments, it becomes a rectangle with its
//! actions on a row below. No bot picker and no @ button: the placeholder hints @, which opens
//! a picker of files, folders and Spaces anchored right above the box. + attaches files. An
//! empty box shows a round mic (dictation); typing swaps it for a round up-arrow send that pops
//! in; while the team works and the box is empty, a round stop ends the turn.

mod dictation;
pub mod mention;

use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, AnyElement, AppContext as _, Context, Entity, EventEmitter,
    ExternalPaths, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, canvas, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Icon, IconName, h_flex,
    input::{
        Enter, Escape, InlineToken, InputEvent, InputToken, MoveDown, MoveUp, Textarea,
        TextareaState,
    },
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::client::dictation::{
    DictationDraftAnchor, DictationPhase, DictationWsSession, bridge::WebRtcBridge,
};
use crate::models::spaces::FileKind;
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme as _, EmbeddedField, RADIUS_CONTROL_SM, RADIUS_LG, RADIUS_PILL, RADIUS_TRACK,
    RADIUS_XS, RushTheme, TYPE_BODY, TYPE_MICRO, TYPE_SECONDARY,
};
use mention::{
    MentionItem, MentionList, item_place, mention_items, mention_query, token_reference, walk_query,
};

/// Round action buttons (mic, send, stop).
const ROUND: f32 = 28.0;
/// How long the send arrow takes to pop in over the mic.
const POP_IN: Duration = Duration::from_millis(180);
/// Rows of text before the box scrolls.
const MAX_LINES: usize = 8;

pub(crate) struct ActiveDictation {
    anchor: DictationDraftAnchor,
    bridge: WebRtcBridge,
    ws: DictationWsSession,
}

/// A local file or folder attached with + or by dropping it on the box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
}

impl Attachment {
    pub fn from_path(path: &std::path::Path) -> Self {
        Self {
            path: path.to_string_lossy().into_owned(),
            name: path.file_name().map_or_else(
                || path.to_string_lossy().into_owned(),
                |n| n.to_string_lossy().into_owned(),
            ),
            is_dir: path.is_dir(),
        }
    }
}

/// What a send carries: the text with each tag written as a Space file link, and the
/// attached local files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerMessage {
    pub text: String,
    pub attachments: Vec<Attachment>,
}

impl ComposerMessage {
    /// The message as one text: attachments listed after it by their local paths.
    pub fn into_text(self) -> String {
        let paths: Vec<String> = self.attachments.into_iter().map(|a| a.path).collect();
        attached_text(&self.text, &paths)
    }

    /// The attached files' local paths, to send to a server on another machine.
    pub fn attachment_paths(&self) -> Vec<std::path::PathBuf> {
        self.attachments
            .iter()
            .map(|a| std::path::PathBuf::from(&a.path))
            .collect()
    }
}

/// `text` with the attached files listed after it by `paths`.
pub fn attached_text(text: &str, paths: &[String]) -> String {
    if paths.is_empty() {
        return text.to_owned();
    }
    let list: Vec<String> = paths.iter().map(|path| format!("- {path}")).collect();
    format!("{text}\n\nAttached:\n{}", list.join("\n"))
}

pub enum ComposerEvent {
    Send(ComposerMessage),
    Stop,
}

/// The @ picker while it is open: the list and which row Enter picks.
struct Mention {
    at: usize,
    list: MentionList,
    highlighted: usize,
}

pub struct Composer {
    app_state: Entity<AppState>,
    pub(crate) input: Entity<TextareaState>,
    pub(crate) has_text: bool,
    /// Bumped each time the box gains text, so the send arrow pops in once per time.
    pop_generation: u64,
    attachments: Vec<Attachment>,
    /// A file window's selection, attached by itself ("Chorus, line 2").
    selection: Option<String>,
    /// The team works on the turn: an empty box offers Stop.
    working: bool,
    /// The line above the box while the team works ("Designer is editing App.canvas").
    working_label: Option<String>,
    mention: Option<Mention>,
    /// The host clears the box itself once the server took the message (`finish_send`), so a
    /// failed send keeps the text; while a send is out, another one waits.
    hold_until_sent: bool,
    /// The text of the send that is out, when the host holds the box.
    in_flight: Option<String>,
    drag_over: bool,
    /// How many files the drag over the box carries.
    drag_count: usize,
    /// The text column's width last frame, to tell when one line wraps.
    text_width: Pixels,
    id: SharedString,

    pub(crate) dictation_phase: DictationPhase,
    pub(crate) dictation_error: Option<String>,
    pub(crate) dictation_nonce: u64,
    pub(crate) dictation: Option<ActiveDictation>,
    pub(crate) dictation_task: Option<gpui::Task<()>>,
    dictation_started: Option<Instant>,

    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<ComposerEvent> for Composer {}

impl Focusable for Composer {
    fn focus_handle(&self, cx: &gpui::App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

impl Composer {
    pub fn new(
        app_state: Entity<AppState>,
        id: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(placeholder)
                .auto_grow(1, MAX_LINES)
                .submit_on_enter(true)
        });
        let input_sub = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.on_change(cx),
                InputEvent::PressEnter { shift: false, .. } => {
                    if this.mention.is_some() {
                        this.pick_highlighted(window, cx);
                    } else {
                        this.send(window, cx);
                    }
                }
                _ => {}
            },
        );
        Self {
            app_state,
            input,
            has_text: false,
            pop_generation: 0,
            attachments: Vec::new(),
            selection: None,
            working: false,
            working_label: None,
            mention: None,
            hold_until_sent: false,
            in_flight: None,
            drag_over: false,
            drag_count: 0,
            text_width: px(0.0),
            id: id.into(),
            dictation_phase: DictationPhase::Idle,
            dictation_error: None,
            dictation_nonce: 0,
            dictation: None,
            dictation_task: None,
            dictation_started: None,
            _subscriptions: vec![input_sub],
        }
    }

    pub fn set_placeholder(
        &mut self,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placeholder = placeholder.into();
        self.input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx)
        });
    }

    /// Keep the text until the host calls [`Self::finish_send`].
    pub fn hold_until_sent(mut self) -> Self {
        self.hold_until_sent = true;
        self
    }

    /// The held send landed (`ok`) or failed. On success the box clears, unless the user has
    /// typed something else since.
    pub fn finish_send(&mut self, ok: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sent) = self.in_flight.take() else {
            return;
        };
        if ok && self.message_text(cx) == sent {
            self.clear(window, cx);
        }
        cx.notify();
    }

    pub fn set_working(&mut self, working: bool, label: Option<String>, cx: &mut Context<Self>) {
        if self.working != working || self.working_label != label {
            self.working = working;
            self.working_label = label;
            cx.notify();
        }
    }

    pub fn set_selection(&mut self, selection: Option<String>, cx: &mut Context<Self>) {
        if self.selection != selection {
            self.selection = selection;
            cx.notify();
        }
    }

    /// Clears the box after a send the server accepted.
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.attachments.clear();
        self.has_text = false;
        self.mention = None;
        cx.notify();
    }

    pub fn add_attachments(
        &mut self,
        paths: impl IntoIterator<Item = std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) {
        for path in paths {
            let attachment = Attachment::from_path(&path);
            if !self.attachments.contains(&attachment) {
                self.attachments.push(attachment);
            }
        }
        cx.notify();
    }

    fn on_change(&mut self, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let input = self.input.read(cx);
            (input.value().to_string(), input.cursor())
        };
        let has_text = !text.trim().is_empty();
        if has_text != self.has_text {
            self.has_text = has_text;
            if has_text {
                self.pop_generation = self.pop_generation.wrapping_add(1);
            }
        }
        self.mention = mention_query(&text, cursor).map(|(at, query)| {
            let list = mention_items(&self.app_state.read(cx).spaces, query);
            let highlighted = self
                .mention
                .as_ref()
                .filter(|m| m.at == at)
                .map_or(0, |m| m.highlighted);
            Mention {
                at,
                highlighted: highlighted.min(list.items.len().saturating_sub(1)),
                list,
            }
        });
        cx.notify();
    }

    fn move_highlight(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(mention) = self.mention.as_mut().filter(|m| !m.list.items.is_empty()) else {
            return false;
        };
        let len = mention.list.items.len() as isize;
        mention.highlighted = (mention.highlighted as isize + delta).rem_euclid(len) as usize;
        cx.notify();
        true
    }

    fn pick_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self
            .mention
            .as_ref()
            .and_then(|m| m.list.items.get(m.highlighted).cloned())
        else {
            self.mention = None;
            cx.notify();
            return;
        };
        self.pick(item, window, cx);
    }

    /// Tags a file, folder or Space at the `@query`, or walks into a folder.
    fn pick(&mut self, item: MentionItem, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.mention.as_ref().map(|m| m.at) else {
            return;
        };
        let cursor = self.input.read(cx).cursor();
        if item.walks_in() {
            if let Some(query) = walk_query(&item) {
                self.input.update(cx, |input, cx| {
                    input.set_selected_range(at + 1..cursor, cx);
                    input.replace(query, window, cx);
                });
            }
            return;
        }
        let label = format!("@{}", item.token_label());
        let token = InlineToken::new(item.token_id(), label.clone());
        self.input.update(cx, |input, cx| {
            if input
                .replace_range_with_token(at..cursor, token, window, cx)
                .is_ok()
            {
                input.insert(" ", window, cx);
            }
        });
        self.mention = None;
        cx.notify();
    }

    /// The text with each tag written out as its Space file link.
    fn message_text(&self, cx: &gpui::App) -> String {
        let input = self.input.read(cx);
        let text = input.value().to_string();
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for span in input.tokens() {
            let range = span.range();
            out.push_str(&text[last..range.start]);
            out.push_str(&token_reference(span.token().id(), span.token().text()));
            last = range.end;
        }
        out.push_str(&text[last..]);
        out.trim().to_owned()
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictation_phase.is_active() || !self.app_state.read(cx).server_status.is_ready() {
            return;
        }
        let text = self.message_text(cx);
        if text.is_empty() && self.attachments.is_empty() {
            return;
        }
        if self.in_flight.is_some() {
            return;
        }
        let message = ComposerMessage {
            text: text.clone(),
            attachments: self.attachments.clone(),
        };
        if self.hold_until_sent {
            self.in_flight = Some(text);
            cx.emit(ComposerEvent::Send(message));
            cx.notify();
        } else {
            cx.emit(ComposerEvent::Send(message));
            self.clear(window, cx);
        }
    }

    fn attach_with_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = this.update(cx, |this, cx| this.add_attachments(paths, cx));
            }
        })
        .detach();
    }

    /// From two lines on, or with attachments, the box is a rectangle.
    fn is_tall(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.attachments.is_empty() {
            return true;
        }
        let text = self.input.read(cx).value().to_string();
        if text.contains('\n') {
            return true;
        }
        if self.text_width <= px(0.0) || text.is_empty() {
            return false;
        }
        let run = gpui::TextRun {
            len: text.len(),
            font: window.text_style().font(),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = window
            .text_system()
            .shape_line(text.into(), TYPE_BODY, &[run], None);
        line.width > self.text_width
    }

    fn render_round_button(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let id = self.id.clone();
        let base = |suffix: &str| {
            div()
                .id(SharedString::from(format!("{id}-{suffix}")))
                .flex_shrink_0()
                .size(px(ROUND))
                .rounded(RADIUS_PILL)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
        };
        let server_ready = self.app_state.read(cx).server_status.is_ready();
        if self.has_text || !self.attachments.is_empty() {
            let button = base("send")
                .bg(rush.primary)
                .text_color(rush.on_primary)
                .hover(|s| s.bg(rush.primary_hover))
                .when(!server_ready, |s| s.opacity(0.45))
                .tooltip(|window, cx| {
                    gpui_component::tooltip::Tooltip::new("Send").build(window, cx)
                })
                .on_click(cx.listener(|this, _, window, cx| this.send(window, cx)))
                .child(Icon::new(IconName::ArrowUp).size(px(15.0)));
            // The arrow scales in with a small overshoot, then settles.
            return button
                .with_animation(
                    SharedString::from(format!("{}-pop-{}", self.id, self.pop_generation)),
                    Animation::new(POP_IN),
                    |el, t| {
                        let scale = if t < 0.66 {
                            0.4 + 0.7 * (t / 0.66)
                        } else {
                            1.1 - 0.1 * ((t - 0.66) / 0.34)
                        };
                        el.size(px(ROUND * scale)).opacity(t.min(1.0))
                    },
                )
                .into_any_element();
        }
        if self.working {
            return base("stop")
                .bg(rush.primary)
                .text_color(rush.on_primary)
                .hover(|s| s.bg(rush.primary_hover))
                .tooltip(|window, cx| {
                    gpui_component::tooltip::Tooltip::new("Stop").build(window, cx)
                })
                .on_click(cx.listener(|_, _, _, cx| cx.emit(ComposerEvent::Stop)))
                .child(div().size(px(9.0)).rounded(px(2.0)).bg(rush.on_primary))
                .into_any_element();
        }
        let busy = matches!(
            self.dictation_phase,
            DictationPhase::Checking | DictationPhase::Connecting
        );
        base("mic")
            .bg(rush.fill)
            .text_color(rush.icon)
            .hover(|s| s.bg(rush.selection).text_color(rush.text))
            .when(!server_ready || busy, |s| s.opacity(0.45))
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new("Dictate").build(window, cx)
            })
            .on_click(cx.listener(|this, _, window, cx| this.toggle_dictation(window, cx)))
            .child(Icon::new(KitIcon::Mic).size(px(15.0)))
            .into_any_element()
    }

    fn render_plus(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(SharedString::from(format!("{}-attach", self.id)))
            .flex_shrink_0()
            .size(px(ROUND))
            .rounded(RADIUS_PILL)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(rush.icon)
            .hover(|s| s.bg(rush.fill).text_color(rush.text))
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new("Attach files").build(window, cx)
            })
            .on_click(cx.listener(|this, _, window, cx| this.attach_with_picker(window, cx)))
            .child(Icon::new(IconName::Plus).size(px(15.0)))
            .into_any_element()
    }

    fn render_textarea(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let entity = cx.entity().downgrade();
        let width_probe = canvas(
            move |bounds, _, cx| {
                let _ = entity.update(cx, |this, _| this.text_width = bounds.size.width);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .text_size(TYPE_BODY)
            .text_color(rush.text)
            .child(width_probe)
            .child(
                Textarea::new(&self.input)
                    .appearance(false)
                    .bordered(false)
                    .token(move |context, _, _| {
                        let kind_icon = token_icon(context.token().id());
                        InputToken::new(context)
                            .icon(Icon::new(kind_icon))
                            .text_color(rush.accent_text)
                            .bg(rush.accent_surface)
                            .border_color(rush.accent_surface)
                    }),
            )
            .into_any_element()
    }

    fn render_chips(&self, rush: RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let chips = self.attachments.iter().enumerate().map(|(ix, a)| {
            let icon = if a.is_dir {
                KitIcon::Folder
            } else {
                KitIcon::File
            };
            h_flex()
                .h(px(28.0))
                .pl_2()
                .pr(px(6.0))
                .gap_1p5()
                .items_center()
                .rounded(RADIUS_TRACK)
                .bg(rush.item)
                .text_size(TYPE_MICRO)
                .text_color(rush.text)
                .child(Icon::new(icon).size(px(14.0)).text_color(rush.icon))
                .child(div().max_w(px(180.0)).truncate().child(if a.is_dir {
                    format!("{}/", a.name)
                } else {
                    a.name.clone()
                }))
                .child(
                    div()
                        .id(SharedString::from(format!("{}-chip-{ix}", self.id)))
                        .size(px(18.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(RADIUS_XS)
                        .cursor_pointer()
                        .text_color(rush.icon)
                        .hover(|s| s.bg(rush.fill).text_color(rush.text))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if ix < this.attachments.len() {
                                this.attachments.remove(ix);
                                cx.notify();
                            }
                        }))
                        .child(Icon::new(IconName::Close).size(px(11.0))),
                )
        });
        h_flex()
            .flex_wrap()
            .gap_1p5()
            .children(chips)
            .into_any_element()
    }

    fn render_mention(&self, rush: RushTheme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let mention = self.mention.as_ref()?;
        let mut rows: Vec<AnyElement> = Vec::new();
        if let Some((space, folder)) = &mention.list.folder {
            rows.push(
                h_flex()
                    .h(px(30.0))
                    .px_3()
                    .gap_1()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .border_b_1()
                    .border_color(rush.hair)
                    .child(space.clone())
                    .child("/")
                    .child(div().text_color(rush.text).child(folder.clone()))
                    .child(div().ml_auto().child("↵ pick · → open folder"))
                    .into_any_element(),
            );
        } else if !mention.list.items.is_empty() {
            rows.push(
                div()
                    .px_3()
                    .pt_2()
                    .pb_1()
                    .text_size(TYPE_MICRO)
                    .text_color(rush.text_subtle)
                    .child("Files · recent first")
                    .into_any_element(),
            );
        }
        let mut shown_spaces_label = false;
        for (ix, item) in mention.list.items.iter().enumerate() {
            if matches!(item, MentionItem::Space(_))
                && mention.list.folder.is_none()
                && !shown_spaces_label
            {
                shown_spaces_label = true;
                rows.push(
                    div()
                        .px_3()
                        .pt_2()
                        .pb_1()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_subtle)
                        .child("Spaces")
                        .into_any_element(),
                );
            }
            let selected = ix == mention.highlighted;
            let (icon, name) = match item {
                MentionItem::WholeFolder { path, .. } => (
                    KitIcon::Folder,
                    format!(
                        "Tag the whole folder {}/",
                        crate::models::spaces::file_name(path)
                    ),
                ),
                MentionItem::Space(space) => (KitIcon::Folder, space.name.clone()),
                other => (kind_icon(other.kind()), other.token_label()),
            };
            let item_for_click = item.clone();
            rows.push(
                h_flex()
                    .id(SharedString::from(format!("{}-mention-{ix}", self.id)))
                    .mx_1()
                    .h(px(30.0))
                    .px_2()
                    .gap_2()
                    .items_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .when(selected, |s| s.bg(rush.fill))
                    .hover(|s| s.bg(rush.fill))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.pick(item_for_click.clone(), window, cx)
                    }))
                    .child(Icon::new(icon).size(px(14.0)).text_color(rush.icon))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(TYPE_SECONDARY)
                            .text_color(rush.text)
                            .child(name),
                    )
                    .child(
                        div()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(item_place(item)),
                    )
                    .into_any_element(),
            );
        }
        if mention.list.items.is_empty() {
            rows.push(
                div()
                    .px_3()
                    .py_2()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_subtle)
                    .child("No files match")
                    .into_any_element(),
            );
        }
        Some(
            v_flex()
                .absolute()
                .bottom_full()
                .left_0()
                .right_0()
                .mb_1()
                .pb_1()
                .rounded(RADIUS_LG)
                .bg(rush.raised)
                .shadow(rush.shadow_float())
                .children(rows)
                .into_any_element(),
        )
    }

    fn render_dictation(&self, rush: RushTheme, tall: bool, cx: &mut Context<Self>) -> AnyElement {
        let elapsed = self.dictation_started.map_or(0, |t| t.elapsed().as_secs());
        let timer = format!("{}:{:02}", elapsed / 60, elapsed % 60);
        let finishing = self.dictation_phase == DictationPhase::Finalizing;
        let bars = h_flex()
            .gap(px(2.0))
            .items_center()
            .h(px(16.0))
            .children((0..7).map(|i| {
                let base = [6.0, 12.0, 16.0, 10.0, 14.0, 8.0, 5.0][i];
                div()
                    .w(px(2.0))
                    .h(px(base))
                    .rounded(px(1.0))
                    .bg(rush.accent)
                    .with_animation(
                        SharedString::from(format!("{}-wave-{i}", self.id)),
                        Animation::new(Duration::from_millis(900 + i as u64 * 70)).repeat(),
                        move |el, t| {
                            let wave = (t * std::f32::consts::TAU).sin().abs();
                            el.h(px(4.0 + (base - 4.0) * wave))
                        },
                    )
            }));
        let cancel = div()
            .id(SharedString::from(format!("{}-dictation-cancel", self.id)))
            .size(px(ROUND))
            .flex()
            .items_center()
            .justify_center()
            .rounded(RADIUS_PILL)
            .cursor_pointer()
            .text_color(rush.icon)
            .hover(|s| s.bg(rush.fill))
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new("Cancel dictation").build(window, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| this.cancel_dictation(cx)))
            .child(Icon::new(IconName::Close).size(px(14.0)));
        let done = div()
            .id(SharedString::from(format!("{}-dictation-done", self.id)))
            .size(px(ROUND))
            .flex()
            .items_center()
            .justify_center()
            .rounded(RADIUS_PILL)
            .cursor_pointer()
            .bg(rush.primary)
            .text_color(rush.on_primary)
            .when(finishing, |s| s.opacity(0.45))
            .tooltip(|window, cx| {
                gpui_component::tooltip::Tooltip::new("Finish dictation").build(window, cx)
            })
            .on_click(cx.listener(|this, _, _, cx| this.stop_dictation(cx)))
            .child(Icon::new(IconName::Check).size(px(14.0)));
        let meta = h_flex()
            .gap_2()
            .items_center()
            .flex_shrink_0()
            .child(bars)
            .child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_subtle)
                    .child(timer),
            );
        if tall {
            v_flex()
                .w_full()
                .gap_2()
                .child(self.render_textarea(rush, cx))
                .child(
                    h_flex()
                        .items_center()
                        .child(meta)
                        .child(div().flex_1())
                        .child(cancel)
                        .child(done),
                )
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .gap_2()
                .items_center()
                .child(meta)
                .child(self.render_textarea(rush, cx))
                .child(cancel)
                .child(done)
                .into_any_element()
        }
    }
}

/// The icon a tag shows: a folder for a folder or Space, else its file kind's.
fn token_icon(token_id: &str) -> KitIcon {
    let path = token_id.split_once('\u{1f}').map_or("", |(_, p)| p);
    if path.is_empty() || !crate::models::spaces::file_name(path).contains('.') {
        KitIcon::Folder
    } else {
        kind_icon(FileKind::from_name(path))
    }
}

/// The icon each file kind wears in lists, chips and tags.
pub fn kind_icon(kind: FileKind) -> KitIcon {
    match kind {
        FileKind::Folder => KitIcon::Folder,
        FileKind::Canvas => KitIcon::PanelsTopLeft,
        FileKind::Song => KitIcon::Music,
        FileKind::Doc | FileKind::Text | FileKind::Pdf => KitIcon::FileText,
        FileKind::Code => KitIcon::FileCode,
        FileKind::Image => KitIcon::Image,
        FileKind::Audio => KitIcon::AudioLines,
        FileKind::Other => KitIcon::File,
    }
}

impl Render for Composer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        if self.dictation_phase == DictationPhase::Listening && self.dictation_started.is_none() {
            self.dictation_started = Some(Instant::now());
        } else if !self.dictation_phase.is_active() {
            self.dictation_started = None;
        }
        if self.dictation_phase == DictationPhase::Listening {
            // The timer ticks while listening.
            window.request_animation_frame();
        }
        let tall = self.is_tall(window, cx);
        let dictating = self.dictation_phase.is_active();

        let body = if dictating {
            self.render_dictation(rush, tall, cx)
        } else if tall {
            v_flex()
                .w_full()
                .gap_2()
                .when(!self.attachments.is_empty(), |this| {
                    this.child(self.render_chips(rush, cx))
                })
                .child(self.render_textarea(rush, cx))
                .child(
                    h_flex()
                        .items_center()
                        .child(self.render_plus(rush, cx))
                        .child(div().flex_1())
                        .child(self.render_round_button(rush, cx)),
                )
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .items_center()
                .child(self.render_plus(rush, cx))
                .child(self.render_textarea(rush, cx))
                .child(self.render_round_button(rush, cx))
                .into_any_element()
        };

        let drag_over = self.drag_over;
        let drag_count = self.drag_count;
        let field = div()
            .id(SharedString::from(format!("{}-field", self.id)))
            .relative()
            .w_full()
            .bg(rush.surface)
            .border_color(rush.hair2)
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_color(rush.accent))
            .when(drag_over, |s| s.bg(rush.accent_surface))
            .map(|this| {
                if tall {
                    this.rounded(RADIUS_LG).px_2p5().py_2()
                } else {
                    this.rounded(RADIUS_PILL).px_1p5().py_0p5()
                }
            })
            .on_drag_move::<ExternalPaths>(cx.listener(
                |this, event: &gpui::DragMoveEvent<ExternalPaths>, _, cx| {
                    let over = event.bounds.contains(&event.event.position);
                    let count = event.drag(cx).paths().len();
                    if over != this.drag_over || count != this.drag_count {
                        this.drag_over = over;
                        this.drag_count = count;
                        cx.notify();
                    }
                },
            ))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.drag_over = false;
                this.add_attachments(paths.paths().iter().cloned(), cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                if this.move_highlight(-1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                if this.move_highlight(1, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                if this.mention.take().is_some() {
                    cx.notify();
                    cx.stop_propagation();
                } else if this.dictation_phase.is_active() {
                    this.cancel_dictation(cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                if this.mention.is_some() {
                    this.pick_highlighted(window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                // → walks into the highlighted folder.
                if event.keystroke.key == "right"
                    && let Some(item) = this
                        .mention
                        .as_ref()
                        .and_then(|m| m.list.items.get(m.highlighted).cloned())
                    && item.walks_in()
                {
                    this.pick(item, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(body)
            .when(drag_over, |this| {
                // Over the box while files are dragged in: what letting go does.
                this.child(
                    h_flex()
                        .absolute()
                        .inset_0()
                        .gap_2()
                        .items_center()
                        .justify_center()
                        .rounded(if tall { RADIUS_LG } else { RADIUS_PILL })
                        .bg(rush.accent_surface)
                        .text_size(TYPE_SECONDARY)
                        .text_color(rush.accent_text)
                        .child(Icon::new(KitIcon::Upload).size(px(16.0)))
                        .child(match drag_count {
                            1 => "Drop to attach 1 file".to_owned(),
                            n if n > 1 => format!("Drop to attach {n} files"),
                            _ => "Drop to attach".to_owned(),
                        }),
                )
            })
            .children(self.render_mention(rush, cx));

        v_flex()
            .w_full()
            .gap_1p5()
            .when_some(self.dictation_error.clone(), |this, message| {
                this.child(
                    h_flex()
                        .gap_2()
                        .px_1()
                        .items_center()
                        .text_size(TYPE_MICRO)
                        .text_color(rush.danger)
                        .child(Icon::new(IconName::CircleAlert).size(px(13.0)))
                        .child(div().flex_1().min_w_0().child(message))
                        .child(
                            div()
                                .id(SharedString::from(format!("{}-dictation-dismiss", self.id)))
                                .cursor_pointer()
                                .text_color(rush.text_subtle)
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.dismiss_dictation_error(cx)),
                                )
                                .child(Icon::new(IconName::Close).size(px(12.0))),
                        ),
                )
            })
            .when_some(
                self.working_label.clone().filter(|_| self.working),
                |this, label| {
                    this.child(
                        h_flex()
                            .px_1()
                            .gap_1p5()
                            .items_center()
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_subtle)
                            .child(div().size(px(6.0)).rounded(RADIUS_PILL).bg(rush.accent))
                            .child(label),
                    )
                },
            )
            .when_some(self.selection.clone(), |this, selection| {
                this.child(
                    h_flex().child(
                        h_flex()
                            .h(px(22.0))
                            .px_2()
                            .gap_1p5()
                            .items_center()
                            .rounded(RADIUS_CONTROL_SM)
                            .bg(rush.item)
                            .text_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(Icon::new(KitIcon::MousePointer2).size(px(12.0)))
                            .child(selection),
                    ),
                )
            })
            .child(EmbeddedField::new(field, self.input.clone()))
    }
}

#[cfg(test)]
#[path = "composer_tests.rs"]
mod tests;
