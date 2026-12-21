use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FollowMode, InteractiveElement as _, IntoElement,
    ListAlignment, ListState, ParentElement as _, Pixels, Render, SharedString, StyleRefinement,
    Styled as _, Subscription, WeakEntity, Window, div, prelude::FluentBuilder as _, px, relative,
};
use gpui_base::motion::Presence;
use gpui_component::{
    Icon, h_flex,
    input::{InputEvent, InputState},
    text::TextViewStyle,
    v_flex,
};
use serde_json::Value;

use crate::models::{AgentSummary, InputRequest};
use crate::state::{AppState, NavSection, SettingsSectionKind};
use crate::theme::TypeScale as _;
use crate::theme::{RADIUS_LG, RushTheme, TYPE_MICRO, TYPE_SECONDARY, primary_button};
use crate::views::chat::bot_form::{BotFormValues, build_persist_request, validate_bot_form};
use crate::views::chat::helpers::{
    INITIAL_VISIBLE_TURNS, OLDER_TURNS_PAGE_SIZE, active_bot_option, build_bot_options,
};
use crate::views::chat::input_requests::RequestDraft;
use crate::views::chat::inspector::render_inspector;
use crate::views::chat::model_picker::ModelPicker;
use crate::views::chat::motion::StackPushReveal;
use crate::views::chat::presence::{BotPresence, Work, render_pinned_status_bar};
use crate::views::chat::transcript::{
    TranscriptCacheKey, TranscriptRow, is_peer_working, is_provider_in_center,
    render_transcript_area, run_just_spoke, should_show_active_run_bubble,
};
use crate::views::chat::turn_cards::{build_markdown_style, trace_button};
use crate::views::composer::{Composer, ComposerEvent, ComposerMessage};

pub(crate) struct BotEditorState {
    pub name_input: Entity<InputState>,
    pub avatar: Option<super::avatar::ResolvedBotAvatar>,
    identity: Rc<()>,
    pub error: Option<String>,
    /// The error is about the name (empty or taken), so the Name field shows it.
    pub name_invalid: bool,
    pub saving: bool,
    /// Enter in Name saves.
    _submit_on_enter: Subscription,
}

/// Inspector Work rows per page (web `BotPanelWork`).
pub(crate) const WORK_PAGE_SIZE: usize = 5;

#[derive(Clone)]
pub(crate) struct PinnedStatusData {
    pub element_id: SharedString,
    pub agent: Option<AgentSummary>,
    pub bot_id: String,
    pub presence: BotPresence,
    pub step: Option<String>,
    pub work_tool: Option<String>,
    pub work_replying: bool,
    pub trace_id: Option<String>,
}

#[cfg(any(test, feature = "visual-snapshot"))]
static TRANSCRIPT_RENDER_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);
#[cfg(any(test, feature = "visual-snapshot"))]
static INSPECTOR_RENDER_COUNT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(any(test, feature = "visual-snapshot"))]
pub fn transcript_render_count() -> usize {
    TRANSCRIPT_RENDER_COUNT.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(any(test, feature = "visual-snapshot"))]
pub fn inspector_render_count() -> usize {
    INSPECTOR_RENDER_COUNT.load(std::sync::atomic::Ordering::Relaxed)
}

#[cfg(any(test, feature = "visual-snapshot"))]
pub fn reset_chat_render_counts() {
    TRANSCRIPT_RENDER_COUNT.store(0, std::sync::atomic::Ordering::Relaxed);
    INSPECTOR_RENDER_COUNT.store(0, std::sync::atomic::Ordering::Relaxed);
}

/// Independent cached sibling view for the scrolling chat transcript so keystrokes in
/// [`Composer`] and mascot animation frames in the inspector never re-render message rows.
struct ChatTranscriptView {
    chat: WeakEntity<ChatView>,
    _subscriptions: Vec<Subscription>,
}

impl Render for ChatTranscriptView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "visual-snapshot"))]
        TRANSCRIPT_RENDER_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(chat) = self.chat.upgrade() else {
            return div().size_full().into_any_element();
        };
        chat.update(cx, |view, view_cx| {
            let (transcript, _) = render_transcript_area(view, window, view_cx);
            transcript
        })
    }
}

/// Independent cached sibling view for the right-hand bot inspector so typing in [`Composer`]
/// never re-renders the inspector column.
struct ChatInspectorView {
    chat: WeakEntity<ChatView>,
    _subscriptions: Vec<Subscription>,
}

impl Render for ChatInspectorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "visual-snapshot"))]
        INSPECTOR_RENDER_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let Some(chat) = self.chat.upgrade() else {
            return div().size_full().into_any_element();
        };
        chat.update(cx, |view, view_cx| {
            render_inspector(view, view_cx).unwrap_or_else(|| div().size_full().into_any_element())
        })
    }
}

pub struct ChatView {
    app_state: Entity<AppState>,
    search_input: Entity<InputState>,
    composer: Entity<Composer>,
    transcript_view: Entity<ChatTranscriptView>,
    inspector_view: Entity<ChatInspectorView>,
    window_handle: gpui::AnyWindowHandle,
    pub(crate) composer_height: Pixels,
    pub(crate) pinned_status_height: Pixels,
    pinned_status_full_height: Pixels,
    pub(crate) last_pinned_status: Option<PinnedStatusData>,
    pub(crate) transcript_list: ListState,
    pub(crate) transcript_rows: Arc<Vec<TranscriptRow>>,
    pub(crate) transcript_row_keys: Vec<String>,
    /// Rows that just arrived, so they play their enter transition once.
    pub(crate) transcript_entering: crate::views::chat::motion::EnteringRows,
    pub(crate) transcript_sync_key: String,
    pub(crate) transcript_tail_fp: u64,
    pub(crate) transcript_cache_key: Option<TranscriptCacheKey>,
    pub(crate) transcript_agents: Arc<Vec<AgentSummary>>,
    pub(crate) transcript_agents_version: Option<(u64, usize)>,
    markdown_style: Option<(RushTheme, TextViewStyle)>,

    search_open: bool,
    /// Inspector Setup model picker (popover body).
    model_picker: Entity<ModelPicker>,
    inspector_open: bool,
    /// Work rows shown in the inspector; grows by [`WORK_PAGE_SIZE`] with "Show more".
    work_visible: usize,
    /// Inspector "Suggested" shortcuts folded away with Hide.
    suggested_hidden: bool,
    bot_editor: Option<BotEditorState>,
    /// Whether the New bot dialog is open, so a render opens or closes it once.
    pub(crate) bot_editor_dialog_open: bool,
    pub(crate) identity_edit: Option<super::main_name::IdentityEdit>,

    visible_turn_limit: usize,
    creating_chat: bool,
    follow_tail: bool,
    pending_scroll_to_bottom: bool,
    last_message_count: usize,
    last_conversation_id: String,
    last_composer_placeholder: String,

    request_drafts: HashMap<String, RequestDraft>,
    client_request_state: super::client_request::ClientRequestState,
    pub(crate) widget_code_views: HashSet<String>,
    /// Team lines the operator opened, by [`TeamActivity::key`](super::team_line::TeamActivity::key).
    pub(crate) team_lines_open: HashSet<String>,

    drag_over: bool,
    drag_icon: gpui_kit_assets::IconName,
    drag_label: String,

    _subscriptions: Vec<Subscription>,
}

impl ChatView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search bots…"));
        let composer = cx.new(|cx| {
            let mut composer = Composer::new(
                app_state.clone(),
                "chat-composer",
                "Message Dino…",
                window,
                cx,
            );
            composer.set_draft_scope(app_state.read(cx).chat_draft_scope(), window, cx);
            composer
        });

        let last_conversation_id = app_state.read(cx).active_conversation_id.clone();
        let last_message_count = app_state.read(cx).messages.len();

        let state_sub = cx.observe_in(&app_state, window, |this, state, window, cx| {
            let scope = state.read(cx).chat_draft_scope();
            this.composer.update(cx, |composer, cx| {
                composer.set_draft_scope(scope, window, cx)
            });
            this.on_app_state_changed(&state, cx);
        });

        let model_picker = cx.new(|cx| ModelPicker::new(app_state.clone(), window, cx));
        let mut last_picker_open = model_picker.read(cx).is_open();
        let picker_sub = cx.observe(&model_picker, move |_, picker, cx| {
            let open = picker.read(cx).is_open();
            if open != last_picker_open {
                last_picker_open = open;
                cx.notify();
            }
        });
        let search_sub = cx.subscribe(&search_input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });

        let composer_sub = cx.subscribe(&composer, |this, _, event: &ComposerEvent, cx| {
            if let ComposerEvent::Send(message) = event {
                this.send_composed(message.clone(), cx);
            }
        });

        let transcript_list = ListState::new(0, ListAlignment::Top, px(300.0));
        transcript_list.set_follow_mode(FollowMode::Tail);
        let weak_for_scroll = cx.weak_entity();
        let last_following = Rc::new(Cell::new(true));
        transcript_list.set_scroll_handler(move |event, _, cx| {
            let following = event.is_following_tail;
            if last_following.replace(following) != following {
                let _ = weak_for_scroll.update(cx, |this, cx| {
                    this.follow_tail = following;
                    cx.notify();
                });
            }
        });

        let chat_entity = cx.entity();
        let chat_weak = cx.weak_entity();
        let transcript_view = cx.new(|cx| {
            let chat_sub = cx.observe(&chat_entity, |_, _, cx| cx.notify());
            let theme_sub = cx.observe_global::<RushTheme>(|_, cx| cx.notify());
            ChatTranscriptView {
                chat: chat_weak.clone(),
                _subscriptions: vec![chat_sub, theme_sub],
            }
        });
        let inspector_view = cx.new(|cx| {
            let chat_sub = cx.observe(&chat_entity, |_, _, cx| cx.notify());
            let theme_sub = cx.observe_global::<RushTheme>(|_, cx| cx.notify());
            ChatInspectorView {
                chat: chat_weak,
                _subscriptions: vec![chat_sub, theme_sub],
            }
        });

        Self {
            app_state,
            search_input,
            composer,
            transcript_view,
            inspector_view,
            window_handle: window.window_handle(),
            composer_height: px(0.0),
            pinned_status_height: px(0.0),
            pinned_status_full_height: px(40.0),
            last_pinned_status: None,
            transcript_list,
            transcript_rows: Arc::new(Vec::new()),
            transcript_row_keys: Vec::new(),
            transcript_entering: Default::default(),
            transcript_sync_key: String::new(),
            transcript_tail_fp: 0,
            transcript_cache_key: None,
            transcript_agents: Arc::new(Vec::new()),
            transcript_agents_version: None,
            markdown_style: None,
            search_open: false,
            model_picker,
            inspector_open: true,
            work_visible: WORK_PAGE_SIZE,
            suggested_hidden: false,
            bot_editor: None,
            bot_editor_dialog_open: false,
            identity_edit: None,
            visible_turn_limit: INITIAL_VISIBLE_TURNS,
            creating_chat: false,
            follow_tail: true,
            pending_scroll_to_bottom: true,
            last_message_count,
            last_conversation_id,
            last_composer_placeholder: "Message Dino…".to_owned(),
            request_drafts: HashMap::new(),
            client_request_state: Default::default(),
            widget_code_views: HashSet::new(),
            team_lines_open: HashSet::new(),
            drag_over: false,
            drag_icon: gpui_kit_assets::IconName::Upload,
            drag_label: String::new(),
            _subscriptions: vec![state_sub, search_sub, composer_sub, picker_sub],
        }
    }

    pub(crate) fn app_state(&self) -> &Entity<AppState> {
        &self.app_state
    }

    pub(crate) fn search_input(&self) -> &Entity<InputState> {
        &self.search_input
    }

    #[cfg(feature = "visual-snapshot")]
    pub(crate) fn composer_text(&self, cx: &gpui::App) -> String {
        self.composer.read(cx).input.read(cx).value().to_string()
    }

    pub(crate) fn markdown_style(&mut self, rush: &RushTheme) -> TextViewStyle {
        if let Some((built_for, style)) = &self.markdown_style
            && built_for == rush
        {
            return style.clone();
        }
        let style = build_markdown_style(rush);
        self.markdown_style = Some((*rush, style.clone()));
        style
    }

    pub(crate) fn search_open(&self) -> bool {
        self.search_open
    }

    pub(crate) fn inspector_open(&self) -> bool {
        self.inspector_open
    }

    pub(crate) fn model_picker(&self) -> &Entity<ModelPicker> {
        &self.model_picker
    }

    pub(crate) fn work_visible(&self) -> usize {
        self.work_visible
    }

    pub(crate) fn show_more_work(&mut self, cx: &mut Context<Self>) {
        self.work_visible += WORK_PAGE_SIZE;
        cx.notify();
    }

    pub(crate) fn suggested_hidden(&self) -> bool {
        self.suggested_hidden
    }

    pub(crate) fn toggle_suggested(&mut self, cx: &mut Context<Self>) {
        self.suggested_hidden = !self.suggested_hidden;
        cx.notify();
    }

    pub(crate) fn bot_editor(&self) -> Option<&BotEditorState> {
        self.bot_editor.as_ref()
    }

    pub(crate) fn visible_turn_limit(&self) -> usize {
        self.visible_turn_limit
    }

    pub(crate) fn request_draft(&self, request_id: &str) -> Option<&RequestDraft> {
        self.request_drafts.get(request_id)
    }

    pub(crate) fn ensure_request_draft(
        &mut self,
        request: &InputRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.request_drafts.contains_key(&request.request_id) {
            let draft = RequestDraft::ensure_for_request(request, window, cx);
            self.request_drafts
                .insert(request.request_id.clone(), draft);
        }
    }

    pub(crate) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = !self.search_open;
        if self.search_open {
            self.search_input
                .update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.search_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        cx.notify();
    }

    pub(crate) fn toggle_inspector(&mut self, cx: &mut Context<Self>) {
        self.inspector_open = !self.inspector_open;
        if self.inspector_open {
            self.app_state
                .update(cx, |state, cx| state.refresh_work(cx));
        }
        cx.notify();
    }

    pub(crate) fn select_bot(&mut self, bot_id: String, cx: &mut Context<Self>) {
        self.work_visible = WORK_PAGE_SIZE;
        self.app_state
            .update(cx, |state, cx| state.select_bot(Some(bot_id), cx));
        cx.notify();
    }

    /// The roster's bot row: shows Home with that bot's chat.
    pub(crate) fn show_bot(&mut self, bot_id: String, cx: &mut Context<Self>) {
        self.app_state
            .update(cx, |state, cx| state.navigate(NavSection::Chat, cx));
        self.select_bot(bot_id, cx);
    }

    /// A conversation hit in the roster: Home with Main's chat on that conversation.
    pub(crate) fn show_conversation(&mut self, conv_id: String, cx: &mut Context<Self>) {
        self.show_bot("main".to_owned(), cx);
        self.select_conversation(conv_id, cx);
    }

    /// The roster's New bot button: Home with the New bot editor open.
    pub(crate) fn show_new_bot_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.app_state
            .update(cx, |state, cx| state.navigate(NavSection::Chat, cx));
        self.open_new_bot_editor(window, cx);
    }

    pub(crate) fn select_conversation(&mut self, conv_id: String, cx: &mut Context<Self>) {
        self.follow_tail = true;
        self.app_state
            .update(cx, |state, cx| state.select_conversation(conv_id, cx));
        cx.notify();
    }

    pub(crate) fn open_new_bot_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. QA Reviewer"));
        let submit_on_enter = cx.subscribe(&name_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.save_bot_editor(cx);
            } else if matches!(event, InputEvent::Change)
                && let Some(editor) = this.bot_editor.as_mut()
                && editor.name_invalid
            {
                editor.error = None;
                editor.name_invalid = false;
                cx.notify();
            }
        });
        name_input.update(cx, |i, cx| i.focus(window, cx));
        self.bot_editor = Some(BotEditorState {
            name_input,
            avatar: None,
            identity: Rc::new(()),
            error: None,
            name_invalid: false,
            saving: false,
            _submit_on_enter: submit_on_enter,
        });
        cx.notify();
    }

    pub(crate) fn choose_bot_avatar_shape(
        &mut self,
        shape: super::avatar::BotAvatarShape,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.bot_editor {
            let mut avatar = editor
                .avatar
                .unwrap_or_else(|| super::avatar::resolve_bot_avatar("new-bot", None));
            avatar.shape = shape;
            editor.avatar = Some(avatar);
            cx.notify();
        }
    }

    pub(crate) fn choose_bot_avatar_color(
        &mut self,
        color: &'static crate::theme::BotAvatarColorSpec,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = &mut self.bot_editor {
            let mut avatar = editor
                .avatar
                .unwrap_or_else(|| super::avatar::resolve_bot_avatar("new-bot", None));
            avatar.color = color;
            editor.avatar = Some(avatar);
            cx.notify();
        }
    }

    pub(crate) fn close_bot_editor(&mut self, cx: &mut Context<Self>) {
        self.bot_editor = None;
        cx.notify();
    }

    pub(crate) fn save_bot_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.bot_editor else {
            return;
        };
        if editor.saving {
            return;
        }
        let values = BotFormValues {
            name: editor.name_input.read(cx).value().to_string(),
            avatar: editor
                .avatar
                .map(|avatar| crate::models::agents::BotAvatarSpec {
                    shape: avatar.shape.as_str().to_owned(),
                    expression: avatar.expression.as_str().to_owned(),
                    color: avatar.color.id.to_owned(),
                }),
        };
        let state = self.app_state.read(cx);
        if let Err(err) = validate_bot_form(&values, &state.agents) {
            if let Some(ed) = &mut self.bot_editor {
                ed.error = Some(err);
                ed.name_invalid = true;
            }
            cx.notify();
            return;
        }
        let Some(api) = state.api.clone() else {
            return;
        };
        let payload = build_persist_request(&values, &state.agents);
        let generation = state.connection_generation;
        let identity = Rc::clone(&editor.identity);
        if let Some(ed) = &mut self.bot_editor {
            ed.saving = true;
            ed.error = None;
            ed.name_invalid = false;
        }
        cx.notify();

        let view = cx.weak_entity();
        self.app_state.update(cx, |state, cx| {
            state.spawn_tokio(
                cx,
                async move { api.persist_agent(&payload).await },
                move |state, result, cx| {
                    if state.connection_generation != generation {
                        let _ = view.update(cx, |this, cx| {
                            if let Some(editor) = &mut this.bot_editor
                                && Rc::ptr_eq(&editor.identity, &identity)
                            {
                                editor.saving = false;
                                editor.error = Some("The active server changed. Try again.".into());
                                cx.notify();
                            }
                        });
                        return;
                    }
                    let mut selected_id = None;
                    let mut saved_bot = None;
                    let _ = view.update(cx, |this, view_cx| {
                        let same_editor = this
                            .bot_editor
                            .as_ref()
                            .is_some_and(|editor| Rc::ptr_eq(&editor.identity, &identity));
                        match result {
                            Ok(saved) => {
                                if same_editor {
                                    selected_id = Some(saved.id.clone());
                                    this.bot_editor = None;
                                }
                                saved_bot = Some(saved);
                            }
                            Err(err) if same_editor => {
                                if let Some(ed) = &mut this.bot_editor {
                                    ed.saving = false;
                                    ed.error = Some(err.message);
                                }
                            }
                            Err(_) => {}
                        }
                        view_cx.notify();
                    });
                    if let Some(saved) = saved_bot {
                        if !state.agents.iter().any(|agent| agent.id == saved.id) {
                            state.agents.push(saved);
                            state.agents_version = state.agents_version.wrapping_add(1);
                        }
                        state.refresh_agents(cx);
                    }
                    if let Some(id) = selected_id {
                        state.navigate(NavSection::Chat, cx);
                        state.select_bot(Some(id), cx);
                    }
                },
            );
        });
    }

    pub(crate) fn create_new_chat(&mut self, cx: &mut Context<Self>) {
        if self.creating_chat {
            return;
        }
        self.composer
            .update(cx, |composer, cx| composer.cancel_dictation(cx));
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.creating_chat = true;
        cx.notify();

        let view = cx.weak_entity();
        self.app_state.update(cx, |state, cx| {
            state.spawn_tokio(
                cx,
                async move { api.create_conversation(None, Some("desktop")).await },
                move |state, result, cx| {
                    match result {
                        Ok(conv) => {
                            let new_id = conv.id.clone();
                            if !state.conversations.iter().any(|c| c.id == new_id) {
                                state.conversations.insert(0, conv);
                            }
                            state.select_conversation(new_id, cx);
                            state.refresh_conversations(cx);
                        }
                        Err(err) => {
                            state.last_error = Some(err.message);
                        }
                    }
                    let _ = view.update(cx, |this, cx| {
                        this.creating_chat = false;
                        this.follow_tail = true;
                        cx.notify();
                    });
                },
            );
        });
    }

    pub(crate) fn load_older_history(&mut self, cx: &mut Context<Self>) {
        let should_fetch_older = {
            let has_older = self.app_state.read(cx).has_older_messages;
            if !has_older {
                false
            } else {
                match self.transcript_rows.first() {
                    Some(TranscriptRow::LoadOlder { hidden_turns }) => {
                        *hidden_turns <= OLDER_TURNS_PAGE_SIZE
                    }
                    _ => true,
                }
            }
        };
        self.visible_turn_limit = self
            .visible_turn_limit
            .saturating_add(OLDER_TURNS_PAGE_SIZE);
        if should_fetch_older {
            self.app_state.update(cx, |s, cx| s.load_older_messages(cx));
        }
        cx.notify();
    }

    /// Upload attachments before sending the message that references them.
    fn send_composed(&mut self, message: ComposerMessage, cx: &mut Context<Self>) {
        let state = self.app_state.read(cx);
        let scope = state
            .active_bot_id
            .as_deref()
            .filter(|id| *id != "main")
            .map_or_else(
                || state.active_conversation_id.clone(),
                |id| format!("desktop-peer:{id}"),
            );
        self.client_request_state
            .record_message(state.connection_generation, scope, &message.text);
        if message.attachments.is_empty() {
            self.send_text(message.into_text(), cx);
            return;
        }
        self.follow_tail = true;
        let request_id = message.request_id.clone();
        let composer = self.composer.clone();
        let handle = self.window_handle;
        self.app_state.update(cx, |state, cx| {
            state.send_message_with_files(
                message,
                move |_, ok, cx| {
                    cx.defer(move |cx| {
                        let _ = handle.update(cx, |_, window, cx| {
                            composer.update(cx, |composer, cx| {
                                composer.finish_send_for(&request_id, ok, window, cx)
                            });
                        });
                    });
                },
                cx,
            )
        });
        self.scroll_to_bottom(cx);
    }

    pub(crate) fn send_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.follow_tail = true;
        self.app_state
            .update(cx, |state, cx| state.send_message(text, cx));
        self.scroll_to_bottom(cx);
    }

    pub(crate) fn toggle_widget_code(&mut self, widget_id: String, cx: &mut Context<Self>) {
        if !self.widget_code_views.remove(&widget_id) {
            self.widget_code_views.insert(widget_id);
        }
        self.transcript_list
            .remeasure_items(0..self.transcript_rows.len());
        cx.notify();
    }

    /// Opens or closes a team line's messages.
    pub(crate) fn toggle_team_line(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.team_lines_open.remove(&key) {
            self.team_lines_open.insert(key);
        }
        self.transcript_list
            .remeasure_items(0..self.transcript_rows.len());
        cx.notify();
    }

    pub(crate) fn resolve_input_request(
        &mut self,
        request_id: String,
        values: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        self.request_drafts.remove(&request_id);
        self.app_state.update(cx, |state, cx| {
            state.resolve_input_request(request_id, values, cx);
        });
        cx.notify();
    }

    pub(crate) fn toggle_question_option(
        &mut self,
        request_id: &str,
        option_value: &str,
        multi: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.request_drafts.get_mut(request_id) {
            if multi {
                if !draft.selected_options.remove(option_value) {
                    draft.selected_options.insert(option_value.to_owned());
                }
            } else {
                draft.selected_options.clear();
                draft.selected_options.insert(option_value.to_owned());
                draft.other_on = false;
            }
            cx.notify();
        }
    }

    pub(crate) fn select_question_other(
        &mut self,
        request_id: &str,
        multi: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.request_drafts.get_mut(request_id) {
            if multi {
                draft.other_on = !draft.other_on;
            } else {
                draft.other_on = true;
                draft.selected_options.clear();
            }
            if draft.other_on
                && let Some(input) = draft.other_input.as_ref()
            {
                input.update(cx, |state, cx| state.focus(window, cx));
            }
            cx.notify();
        }
    }

    pub(crate) fn on_question_other_focused(
        &mut self,
        request_id: &str,
        multi: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.request_drafts.get_mut(request_id) {
            let mut changed = false;
            if !multi {
                if !draft.other_on || !draft.selected_options.is_empty() {
                    draft.other_on = true;
                    draft.selected_options.clear();
                    changed = true;
                }
            } else if !draft.other_on {
                draft.other_on = true;
                changed = true;
            }
            if changed {
                cx.notify();
            }
        }
    }

    pub(crate) fn on_question_other_changed(
        &mut self,
        request_id: &str,
        multi: bool,
        has_text: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.request_drafts.get_mut(request_id) {
            if !multi {
                if has_text {
                    draft.other_on = true;
                    draft.selected_options.clear();
                }
            } else if has_text {
                draft.other_on = true;
            }
            cx.notify();
        }
    }

    pub(crate) fn toggle_approval_command(&mut self, request_id: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.request_drafts.get_mut(request_id) {
            draft.command_expanded = !draft.command_expanded;
            cx.notify();
        }
    }

    pub(crate) fn toggle_approval_paths(&mut self, request_id: &str, cx: &mut Context<Self>) {
        if let Some(draft) = self.request_drafts.get_mut(request_id) {
            draft.paths_expanded = !draft.paths_expanded;
            cx.notify();
        }
    }

    pub(crate) fn set_form_value(
        &mut self,
        request_id: &str,
        field_name: &str,
        value: Value,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.request_drafts.get_mut(request_id) {
            draft.form_values.insert(field_name.to_owned(), value);
            cx.notify();
        }
    }

    pub(crate) fn toggle_form_multiselect(
        &mut self,
        request_id: &str,
        field_name: &str,
        option_value: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.request_drafts.get_mut(request_id) {
            let mut set: Vec<String> = draft
                .form_values
                .get(field_name)
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            if let Some(pos) = set.iter().position(|v| v == option_value) {
                set.remove(pos);
            } else {
                set.push(option_value.to_owned());
            }
            set.sort();
            draft.form_values.insert(
                field_name.to_owned(),
                Value::Array(set.into_iter().map(Value::String).collect()),
            );
            cx.notify();
        }
    }

    pub(crate) fn scroll_to_bottom(&mut self, cx: &mut Context<Self>) {
        self.follow_tail = true;
        self.pending_scroll_to_bottom = true;
        self.transcript_list.set_follow_mode(FollowMode::Tail);
        self.transcript_list.scroll_to_end();
        cx.notify();
    }

    fn on_app_state_changed(&mut self, state_entity: &Entity<AppState>, cx: &mut Context<Self>) {
        if state_entity.read(cx).active_conversation_id != self.last_conversation_id {
            self.composer
                .update(cx, |composer, cx| composer.cancel_dictation(cx));
            self.last_conversation_id = state_entity.read(cx).active_conversation_id.clone();
            self.visible_turn_limit = INITIAL_VISIBLE_TURNS;
            self.follow_tail = true;
            self.pending_scroll_to_bottom = true;
        }
        let state = state_entity.read(cx);

        let requests = state.selected_input_requests();
        let pending_ids: HashSet<&str> = requests.iter().map(|r| r.request_id.as_str()).collect();
        self.request_drafts
            .retain(|id, _| pending_ids.contains(id.as_str()));
        self.client_request_state.retain(
            state.connection_generation,
            state.selected_input_scope().as_deref(),
            requests,
        );

        let msg_count = state.messages.len();
        if msg_count != self.last_message_count {
            self.last_message_count = msg_count;
            if self.follow_tail {
                self.pending_scroll_to_bottom = true;
            }
        }
        let visible = state.active_section == NavSection::Chat;
        if !requests.is_empty() {
            let pending = requests.to_vec();
            super::client_request::ClientRequestHost::dispatch_cli(self, &pending, cx);
        }
        if visible {
            cx.notify();
        }
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_scroll_to_bottom {
            self.pending_scroll_to_bottom = false;
            self.transcript_list.set_follow_mode(FollowMode::Tail);
            self.transcript_list.scroll_to_end();
        }
        let next_placeholder = {
            let state = self.app_state.read(cx);
            let bot_id = state.active_bot_id.as_deref().unwrap_or("main");
            let bot_name = state
                .agents
                .iter()
                .find(|a| a.matches_id(bot_id))
                .map(|a| a.name.trim())
                .filter(|n| !n.is_empty())
                .unwrap_or(if bot_id == "main" { "Dino" } else { bot_id });
            format!("Message {bot_name}…")
        };
        if next_placeholder != self.last_composer_placeholder {
            self.last_composer_placeholder = next_placeholder.clone();
            self.composer.update(cx, |composer, cx| {
                composer.set_placeholder(next_placeholder, window, cx)
            });
        }

        // With no model to run on, the chat box gives way to the one step that unlocks it.
        let needs_provider = self.app_state.read(cx).needs_model_provider();
        let current_pinned: Option<PinnedStatusData> = (!needs_provider)
            .then(|| {
                let (
                    is_main,
                    bot_id,
                    active_agent,
                    active_run,
                    has_live_draft,
                    draft_run_id,
                    has_pending_requests,
                    developer_mode,
                    run_spoke,
                    peer_working,
                ) = {
                    let state = self.app_state.read(cx);
                    let bot_options = build_bot_options(&state.agents);
                    let active_bot =
                        active_bot_option(&bot_options, state.active_bot_id.as_deref());
                    let active_agent = state
                        .agents
                        .iter()
                        .find(|a| a.matches_id(&active_bot.id))
                        .cloned();
                    let active_run = state
                        .conversation_state
                        .as_ref()
                        .and_then(|s| s.active_run.clone());
                    let has_pending_requests = !state.selected_input_requests().is_empty();
                    let has_live_draft = active_bot.is_main
                        && state
                            .live_draft
                            .as_ref()
                            .is_some_and(|d| !d.text.is_empty() || !d.thinking.is_empty());
                    let draft_run_id = state.live_draft.as_ref().map(|d| d.run_id.clone());
                    let run_spoke = active_run
                        .as_ref()
                        .is_some_and(|run| run_just_spoke(run, &state.messages));
                    let peer_working = !active_bot.is_main
                        && is_peer_working(
                            &active_bot.id,
                            active_agent.as_ref(),
                            &state.direct_bot_messages,
                        );
                    (
                        active_bot.is_main,
                        active_bot.id,
                        active_agent,
                        active_run,
                        has_live_draft,
                        draft_run_id,
                        has_pending_requests,
                        state.developer_mode,
                        run_spoke,
                        peer_working,
                    )
                };

                if is_main {
                    if let Some(run) = active_run.as_ref().filter(|run| {
                        should_show_active_run_bubble(true, Some(run), has_pending_requests)
                            && !run_spoke
                    }) {
                        let presence = BotPresence::of_run(Some(run), has_live_draft);
                        let step = run.current_step().map(str::to_owned);
                        let work_tool = run
                            .active_tool
                            .as_deref()
                            .map(str::trim)
                            .filter(|t| !t.is_empty())
                            .map(str::to_owned);
                        let trace_id = run.trace_id.clone().filter(|_| developer_mode);
                        return Some(PinnedStatusData {
                            element_id: SharedString::from(format!(
                                "pinned-run-presence-{}",
                                run.id
                            )),
                            agent: active_agent,
                            bot_id: "main".to_owned(),
                            presence,
                            step,
                            work_tool,
                            work_replying: has_live_draft,
                            trace_id,
                        });
                    }
                    if active_run.is_none() && !has_pending_requests && has_live_draft {
                        return Some(PinnedStatusData {
                            element_id: SharedString::from(format!(
                                "pinned-draft-presence-{}",
                                draft_run_id.as_deref().unwrap_or("main")
                            )),
                            agent: active_agent,
                            bot_id: "main".to_owned(),
                            presence: BotPresence::Working,
                            step: None,
                            work_tool: None,
                            work_replying: true,
                            trace_id: None,
                        });
                    }
                } else if !has_pending_requests && peer_working {
                    let step = active_agent
                        .as_ref()
                        .and_then(|a| a.current_step.as_deref())
                        .map(str::to_owned);
                    return Some(PinnedStatusData {
                        element_id: SharedString::from(format!("pinned-peer-presence-{bot_id}")),
                        agent: active_agent,
                        bot_id,
                        presence: BotPresence::Working,
                        step,
                        work_tool: None,
                        work_replying: false,
                        trace_id: None,
                    });
                }
                None
            })
            .flatten();

        if current_pinned.is_some() {
            self.last_pinned_status = current_pinned.clone();
        }
        let status_duration = if crate::theme::motion_allowed(cx) {
            crate::theme::MOTION_PANEL
        } else {
            std::time::Duration::ZERO
        };
        let status_presence =
            Presence::new("chat-pinned-status-presence", current_pinned.is_some())
                .transition(crate::theme::ease_out(status_duration))
                .sample(window, cx);
        if !status_presence.should_render() {
            self.last_pinned_status = None;
        }
        let status_progress = status_presence.progress;
        self.pinned_status_height = if status_presence.should_render() {
            self.pinned_status_full_height * status_progress
        } else {
            px(0.0)
        };

        let provider_in_center = is_provider_in_center(self.app_state.read(cx));
        let transcript = self
            .transcript_view
            .clone()
            .cached(StyleRefinement::default().flex_1().min_h_0().w_full());
        let pinned_status: Option<AnyElement> = status_presence
            .should_render()
            .then(|| {
                let data = current_pinned
                    .as_ref()
                    .or(self.last_pinned_status.as_ref())?;
                let trailing = data
                    .trace_id
                    .clone()
                    .map(|trace| trace_button("active-run", trace, cx));
                let bar = render_pinned_status_bar(
                    data.element_id.clone(),
                    data.agent.as_ref(),
                    &data.bot_id,
                    data.presence,
                    data.step.as_deref(),
                    Work::new(data.work_tool.as_deref(), data.work_replying),
                    trailing,
                    cx,
                );
                Some(
                    StackPushReveal::new(
                        "chat-pinned-status-reveal",
                        status_progress,
                        (1.0 - status_progress) * 4.0,
                        div()
                            .w_full()
                            .pt(px(2.0))
                            .pb(px(8.0))
                            .opacity(status_progress)
                            .child(bar)
                            .into_any_element(),
                    )
                    .into_any_element(),
                )
            })
            .flatten();
        let padding = crate::theme::page_content_padding(window);
        let subagent_strip = render_subagent_strip(&self.app_state, cx);
        let view = cx.weak_entity();
        let composer = (!provider_in_center).then(|| {
            v_flex()
                .absolute()
                .bottom(padding)
                .left(padding)
                .right(padding)
                .items_center()
                .child(
                    v_flex()
                        .w_full()
                        .on_children_prepainted(move |bounds, window, cx| {
                            let Some(box_bounds) = bounds.last() else {
                                return;
                            };
                            let status_full_height = (bounds.len() >= 2 && status_progress >= 0.99)
                                .then(|| bounds[0].size.height)
                                .filter(|h| *h > px(1.0));
                            let _ = view.update(cx, |this, cx| {
                                let mut changed = false;
                                if let Some(full_h) = status_full_height
                                    && (f32::from(this.pinned_status_full_height)
                                        - f32::from(full_h))
                                    .abs()
                                        > 0.5
                                {
                                    this.pinned_status_full_height = full_h;
                                    changed = true;
                                }
                                if (f32::from(this.composer_height)
                                    - f32::from(box_bounds.size.height))
                                .abs()
                                    > 0.5
                                {
                                    this.composer_height = box_bounds.size.height;
                                    changed = true;
                                }
                                if changed {
                                    let chat = cx.entity_id();
                                    window.on_next_frame(move |_, cx| cx.notify(chat));
                                }
                            });
                        })
                        .children(pinned_status)
                        .children(subagent_strip)
                        .child(div().w_full().block_mouse_except_scroll().child(
                            if needs_provider {
                                render_connect_provider(self.app_state.clone(), cx)
                            } else {
                                self.composer.clone().into_any_element()
                            },
                        )),
                )
        });
        let inspector = self.inspector_open.then(|| {
            self.inspector_view.clone().cached(
                StyleRefinement::default()
                    .w(relative(0.34))
                    .min_w(px(340.0))
                    .max_w(px(400.0))
                    .h_full()
                    .flex_shrink_0(),
            )
        });
        self.sync_bot_editor_dialog(window, cx);
        let rush = *RushTheme::global(cx);
        if self.drag_over && !cx.has_active_drag() {
            self.drag_over = false;
            self.drag_icon = gpui_kit_assets::IconName::Upload;
            self.drag_label.clear();
        }
        let show_drop_overlay = !needs_provider && self.drag_over && cx.has_active_drag();
        let drop_icon = self.drag_icon;
        let drop_label = self.drag_label.clone();

        div().size_full().relative().child(
            h_flex()
                .size_full()
                .child(crate::shell::work_area(
                    v_flex()
                        .id("chat-drop-zone")
                        .relative()
                        .size_full()
                        .when(!needs_provider, |pane| {
                            pane.on_drag_move::<gpui::ExternalPaths>(cx.listener(
                                |this, event: &gpui::DragMoveEvent<gpui::ExternalPaths>, _, cx| {
                                    let over = event.bounds.contains(&event.event.position);
                                    let (icon, label) = crate::views::composer::drop_overlay_copy(
                                        event.drag(cx).paths(),
                                    );
                                    if over != this.drag_over
                                        || icon != this.drag_icon
                                        || label != this.drag_label
                                    {
                                        this.drag_over = over;
                                        this.drag_icon = icon;
                                        this.drag_label = label;
                                        cx.notify();
                                    }
                                },
                            ))
                            .on_file_drop_exit(cx.listener(|this, _, _, cx| {
                                if this.drag_over {
                                    this.drag_over = false;
                                    this.drag_icon = gpui_kit_assets::IconName::Upload;
                                    this.drag_label.clear();
                                    cx.notify();
                                }
                            }))
                            .on_drop(cx.listener(
                                |this, paths: &gpui::ExternalPaths, _, cx| {
                                    this.drag_over = false;
                                    this.drag_icon = gpui_kit_assets::IconName::Upload;
                                    this.drag_label.clear();
                                    let items: Vec<_> = paths.paths().to_vec();
                                    this.composer.update(cx, |composer, cx| {
                                        composer.add_attachments(items, cx);
                                    });
                                    cx.notify();
                                },
                            ))
                        })
                        .child(transcript)
                        .children(composer)
                        .when(show_drop_overlay, |pane| {
                            pane.child(
                                h_flex()
                                    .absolute()
                                    .inset_3()
                                    .rounded(crate::theme::RADIUS_LG)
                                    .border_1()
                                    .border_color(rush.accent)
                                    .bg(rush.accent_surface.opacity(0.92))
                                    .gap_2()
                                    .items_center()
                                    .justify_center()
                                    .type_size(crate::theme::TYPE_SECONDARY)
                                    .text_color(rush.accent_text)
                                    .child(Icon::new(drop_icon).size(crate::theme::ICON_LG))
                                    .child(drop_label),
                            )
                        })
                        .into_any_element(),
                    rush,
                    self.app_state.read(cx),
                    window,
                ))
                .children(inspector),
        )
    }
}

/// Quiet inline strip shown above the composer only when the open conversation owns active
/// child subagent runs.
fn render_subagent_strip(
    app_state: &Entity<AppState>,
    cx: &mut Context<ChatView>,
) -> Option<AnyElement> {
    let active_conv = app_state.read(cx).active_conversation_id.clone();
    let runs: Vec<_> = app_state
        .read(cx)
        .active_subagents
        .iter()
        .filter(|run| {
            run.source.starts_with("subagent:")
                && run.parent_session_id.as_deref() == Some(active_conv.as_str())
        })
        .cloned()
        .collect();
    if runs.is_empty() {
        return None;
    }
    let rush = *RushTheme::global(cx);
    let mut rows = v_flex().w_full().gap_1().pb_2();
    for (idx, run) in runs.into_iter().enumerate() {
        let mode_label = if run.source == "subagent:fork" {
            "Fork"
        } else {
            "Fresh"
        };
        let raw_title = run
            .title
            .strip_prefix("Subagent (fork): ")
            .or_else(|| run.title.strip_prefix("Subagent (fresh): "))
            .unwrap_or(run.title.as_str())
            .trim();
        let label = if raw_title.is_empty() {
            "Subagent".to_owned()
        } else {
            raw_title.to_owned()
        };
        let run_id = run.id.clone();
        let state_for_stop = app_state.clone();
        rows = rows.child(
            h_flex()
                .id(("chat-subagent-row", idx))
                .w_full()
                .gap_2()
                .px_2p5()
                .py_1()
                .items_center()
                .rounded(crate::theme::RADIUS_MD)
                .bg(rush.surface)
                .border_1()
                .border_color(rush.hair)
                .child(crate::theme::status_dot(crate::theme::DotTone::Live, &rush))
                .child(crate::theme::tag(
                    mode_label,
                    crate::theme::TagTone::Neutral,
                    &rush,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(label),
                )
                .child(
                    crate::theme::action_icon(
                        ("chat-subagent-stop", idx),
                        gpui_kit_assets::IconName::Square,
                        "Stop subagent",
                    )
                    .on_click(move |_, _, cx| {
                        state_for_stop.update(cx, |s, cx| {
                            s.abort_subagent_run(run_id.clone(), cx);
                        });
                    }),
                ),
        );
    }
    Some(rows.into_any_element())
}

pub(super) fn connect_provider_button(app_state: Entity<AppState>) -> impl IntoElement {
    primary_button("chat-connect-provider-open")
        .label("Connect provider")
        .on_click(move |_, _, cx| {
            app_state.update(cx, |s, cx| {
                s.navigate_settings(SettingsSectionKind::Providers, cx)
            });
        })
}

/// Stands in for the chat box while the server has no subscription or signed-in coding CLI
/// (a fresh install): what is missing, and the button to Settings › Providers.
fn render_connect_provider(app_state: Entity<AppState>, cx: &mut Context<ChatView>) -> AnyElement {
    let rush = *RushTheme::global(cx);
    h_flex()
        .id("chat-connect-provider")
        .w_full()
        .gap_4()
        .pl_4()
        .pr_2p5()
        .py_2p5()
        .items_center()
        .rounded(RADIUS_LG)
        .bg(rush.surface)
        .border_1()
        .border_color(rush.hair2)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap_0p5()
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(rush.text)
                        .child("Connect a model to chat"),
                )
                .child(
                    div()
                        .type_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(
                            "Sign in to OpenAI or Anthropic, or to a coding CLI like Claude Code or Codex.",
                        ),
                ),
        )
        .child(connect_provider_button(app_state))
        .into_any_element()
}

impl super::client_request::ClientRequestHost for ChatView {
    fn client_request_app_state(&self) -> &Entity<AppState> {
        &self.app_state
    }
    fn client_request_state(&self) -> &super::client_request::ClientRequestState {
        &self.client_request_state
    }
    fn client_request_state_mut(&mut self) -> &mut super::client_request::ClientRequestState {
        &mut self.client_request_state
    }
    fn client_request_sent(&mut self, cx: &mut Context<Self>) {
        self.app_state.read(cx).refresh_selected_input_requests();
    }
    fn client_request_present(&self, request: &InputRequest, cx: &gpui::App) -> bool {
        self.app_state
            .read(cx)
            .selected_input_requests()
            .contains(request)
    }
}
