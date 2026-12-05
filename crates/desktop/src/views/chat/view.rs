use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use futures::FutureExt as _;
use gpui::{
    AppContext as _, Context, Entity, FollowMode, IntoElement, ListAlignment, ListState,
    ParentElement as _, Render, Styled as _, Subscription, Window, div, px,
};
use gpui_component::{
    h_flex,
    input::{InputEvent, InputState, TextareaState},
    text::TextViewStyle,
    v_flex,
};
use serde_json::Value;
use tokio::sync::mpsc;

use crate::client::dictation::{
    BridgeEvent, DictationDraftAnchor, DictationPhase, DictationWsSession, SessionUpdate,
    bridge::WebRtcBridge,
};
use crate::models::{AgentSummary, InputRequest};
use crate::state::{AppState, NavSection};
use crate::theme::RushTheme;
use crate::views::chat::bot_form::{BotFormValues, build_persist_request, validate_bot_form};
use crate::views::chat::model_picker::ModelPicker;
use crate::views::chat::composer::render_composer;
use crate::views::chat::helpers::{INITIAL_VISIBLE_TURNS, OLDER_TURNS_PAGE_SIZE};
use crate::views::chat::input_requests::RequestDraft;
use crate::views::chat::inspector::render_inspector;
use crate::views::chat::sidebar::{render_bot_editor_overlay, render_sidebar};
use crate::views::chat::transcript::{TranscriptCacheKey, TranscriptRow, render_transcript_area};
use crate::views::chat::turn_cards::build_markdown_style;

pub(crate) struct BotEditorState {
    pub name_input: Entity<InputState>,
    pub display_name_input: Entity<InputState>,
    pub description_input: Entity<InputState>,
    pub model_input: Entity<InputState>,
    pub system_prompt_input: Entity<TextareaState>,
    pub space_id: String,
    pub error: Option<String>,
    pub saving: bool,
}

/// Inspector Work rows per page (web `BotPanelWork`).
pub(crate) const WORK_PAGE_SIZE: usize = 5;

struct ActiveDictation {
    anchor: DictationDraftAnchor,
    bridge: WebRtcBridge,
    ws: DictationWsSession,
}

pub struct ChatView {
    app_state: Entity<AppState>,
    search_input: Entity<InputState>,
    composer_input: Entity<TextareaState>,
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
    markdown_style: Option<(bool, gpui::Hsla, gpui::Hsla, gpui::Hsla, TextViewStyle)>,

    search_open: bool,
    composer_has_text: bool,
    /// Inspector Setup model picker (popover body).
    model_picker: Entity<ModelPicker>,
    /// Dino's Developer section (Context, Activity Monitor), shown with Developer mode on.
    dev_panel: Entity<crate::views::chat::dev::DevPanel>,
    inspector_open: bool,
    /// Work rows shown in the inspector; grows by [`WORK_PAGE_SIZE`] with "Show more".
    work_visible: usize,
    /// Inspector "Suggested" shortcuts folded away with Hide.
    suggested_hidden: bool,
    bot_editor: Option<BotEditorState>,

    visible_turn_limit: usize,
    creating_chat: bool,
    follow_tail: bool,
    pending_scroll_to_bottom: bool,
    last_message_count: usize,
    last_conversation_id: String,
    last_composer_placeholder: String,

    request_drafts: HashMap<String, RequestDraft>,
    dictation_phase: DictationPhase,
    dictation_error: Option<String>,
    dictation_nonce: u64,
    dictation: Option<ActiveDictation>,
    dictation_task: Option<gpui::Task<()>>,

    _subscriptions: Vec<Subscription>,
}

impl ChatView {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search bots…"));
        let composer_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Message Dino…")
                .auto_grow(1, 6)
                .submit_on_enter(true)
        });

        let last_conversation_id = app_state.read(cx).active_conversation_id.clone();
        let last_message_count = app_state.read(cx).messages.len();

        let state_sub = cx.observe(&app_state, |this, state, cx| {
            this.on_app_state_changed(&state, cx);
        });

        let model_picker = cx.new(|cx| ModelPicker::new(app_state.clone(), window, cx));
        let dev_panel = cx.new(|cx| crate::views::chat::dev::DevPanel::new(app_state.clone(), cx));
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

        let composer_sub =
            cx.subscribe_in(&composer_input, window, |this, _, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Change => {
                        let has_text = !this.composer_input.read(cx).value().trim().is_empty();
                        if has_text != this.composer_has_text {
                            this.composer_has_text = has_text;
                            cx.notify();
                        }
                    }
                    InputEvent::PressEnter { shift: false, .. } => {
                        this.submit_composer(window, cx);
                    }
                    _ => {}
                }
            });

        let transcript_list = ListState::new(0, ListAlignment::Bottom, px(300.0));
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

        Self {
            app_state,
            search_input,
            composer_input,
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
            composer_has_text: false,
            model_picker,
            dev_panel,
            inspector_open: true,
            work_visible: WORK_PAGE_SIZE,
            suggested_hidden: false,
            bot_editor: None,
            visible_turn_limit: INITIAL_VISIBLE_TURNS,
            creating_chat: false,
            follow_tail: true,
            pending_scroll_to_bottom: true,
            last_message_count,
            last_conversation_id,
            last_composer_placeholder: "Message Dino…".to_owned(),
            request_drafts: HashMap::new(),
            dictation_phase: DictationPhase::Idle,
            dictation_error: None,
            dictation_nonce: 0,
            dictation: None,
            dictation_task: None,
            _subscriptions: vec![state_sub, search_sub, composer_sub, picker_sub],
        }
    }

    pub(crate) fn app_state(&self) -> &Entity<AppState> {
        &self.app_state
    }

    pub(crate) fn search_input(&self) -> &Entity<InputState> {
        &self.search_input
    }

    pub(crate) fn composer_input(&self) -> &Entity<TextareaState> {
        &self.composer_input
    }

    pub(crate) fn composer_has_text(&self) -> bool {
        self.composer_has_text
    }

    pub(crate) fn markdown_style(&mut self, rush: &RushTheme) -> TextViewStyle {
        if let Some((is_dark, sunken, fill, text, style)) = &self.markdown_style
            && *is_dark == rush.is_dark
            && *sunken == rush.sunken
            && *fill == rush.fill
            && *text == rush.text
        {
            return style.clone();
        }
        let style = build_markdown_style(rush);
        self.markdown_style = Some((rush.is_dark, rush.sunken, rush.fill, rush.text, style.clone()));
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

    pub(crate) fn dev_panel(&self) -> &Entity<crate::views::chat::dev::DevPanel> {
        &self.dev_panel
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

    pub(crate) fn dictation_phase(&self) -> DictationPhase {
        self.dictation_phase
    }

    pub(crate) fn dictation_error(&self) -> Option<&str> {
        self.dictation_error.as_deref()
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
            self.request_drafts.insert(request.request_id.clone(), draft);
        }
    }

    pub(crate) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = !self.search_open;
        if self.search_open {
            self.search_input.update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.search_input
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        cx.notify();
    }

    pub(crate) fn toggle_inspector(&mut self, cx: &mut Context<Self>) {
        self.inspector_open = !self.inspector_open;
        let open = self.inspector_open;
        self.dev_panel.update(cx, |p, cx| p.set_inspector_open(open, cx));
        cx.notify();
    }

    pub(crate) fn select_bot(&mut self, bot_id: String, cx: &mut Context<Self>) {
        self.work_visible = WORK_PAGE_SIZE;
        self.app_state
            .update(cx, |state, cx| state.select_bot(Some(bot_id), cx));
        cx.notify();
    }

    pub(crate) fn select_conversation(&mut self, conv_id: String, cx: &mut Context<Self>) {
        self.follow_tail = true;
        self.app_state
            .update(cx, |state, cx| state.select_conversation(conv_id, cx));
        cx.notify();
    }

    pub(crate) fn open_new_bot_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. qa-reviewer"));
        let display_name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("QA Reviewer"));
        let description_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("What this bot focuses on"));
        let model_input = cx.new(|cx| InputState::new(window, cx).placeholder("Connected provider's default"));
        let system_prompt_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("System instructions for this bot…")
                .auto_grow(3, 8)
        });
        name_input.update(cx, |i, cx| i.focus(window, cx));
        self.bot_editor = Some(BotEditorState {
            name_input,
            display_name_input,
            description_input,
            model_input,
            system_prompt_input,
            space_id: String::new(),
            error: None,
            saving: false,
        });
        cx.notify();
    }

    pub(crate) fn close_bot_editor(&mut self, cx: &mut Context<Self>) {
        self.bot_editor = None;
        cx.notify();
    }

    pub(crate) fn set_editor_space(&mut self, space_id: String, cx: &mut Context<Self>) {
        if let Some(editor) = &mut self.bot_editor {
            editor.space_id = space_id;
            cx.notify();
        }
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
            display_name: editor.display_name_input.read(cx).value().to_string(),
            description: editor.description_input.read(cx).value().to_string(),
            model: editor.model_input.read(cx).value().to_string(),
            system_prompt: editor.system_prompt_input.read(cx).value().to_string(),
            space_id: editor.space_id.clone(),
        };
        let state = self.app_state.read(cx);
        if let Err(err) = validate_bot_form(&values, &state.agents) {
            if let Some(ed) = &mut self.bot_editor {
                ed.error = Some(err);
            }
            cx.notify();
            return;
        }
        let Some(api) = state.api.clone() else {
            return;
        };
        let payload = build_persist_request(&values);
        if let Some(ed) = &mut self.bot_editor {
            ed.saving = true;
            ed.error = None;
        }
        cx.notify();

        let view = cx.weak_entity();
        self.app_state.update(cx, |state, cx| {
            state.spawn_tokio(
                cx,
                async move { api.persist_agent(&payload).await },
                move |state, result, cx| {
                    let mut saved_id = None;
                    let _ = view.update(cx, |this, view_cx| {
                        match result {
                            Ok(saved) => {
                                saved_id = Some(saved.id);
                                this.bot_editor = None;
                            }
                            Err(err) => {
                                if let Some(ed) = &mut this.bot_editor {
                                    ed.saving = false;
                                    ed.error = Some(err.message);
                                }
                            }
                        }
                        view_cx.notify();
                    });
                    if let Some(id) = saved_id {
                        state.select_bot(Some(id), cx);
                        state.refresh_agents(cx);
                    }
                },
            );
        });
    }

    pub(crate) fn create_new_chat(&mut self, cx: &mut Context<Self>) {
        if self.creating_chat {
            return;
        }
        self.cancel_dictation(cx);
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
        self.visible_turn_limit = self.visible_turn_limit.saturating_add(OLDER_TURNS_PAGE_SIZE);
        if should_fetch_older {
            self.app_state.update(cx, |s, cx| s.load_older_messages(cx));
        }
        cx.notify();
    }

    pub(crate) fn submit_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictation_phase.is_active() {
            return;
        }
        let text = self.composer_input.read(cx).value().to_string();
        if text.trim().is_empty() || !self.app_state.read(cx).server_status.is_ready() {
            return;
        }
        self.composer_has_text = false;
        self.composer_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.follow_tail = true;
        self.send_text(text, cx);
    }

    pub(crate) fn toggle_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.dictation_phase {
            DictationPhase::Idle => self.start_dictation(window, cx),
            DictationPhase::Listening => self.stop_dictation(cx),
            DictationPhase::Checking | DictationPhase::Connecting => self.cancel_dictation(cx),
            DictationPhase::Finalizing => {}
        }
    }

    pub(crate) fn stop_dictation(&mut self, cx: &mut Context<Self>) {
        if self.dictation_phase != DictationPhase::Listening {
            return;
        }
        self.dictation_phase = DictationPhase::Finalizing;
        if let Some(active) = &self.dictation {
            active.bridge.finish();
            active.ws.request_finish();
        }
        cx.notify();
    }

    pub(crate) fn cancel_dictation(&mut self, cx: &mut Context<Self>) {
        self.dictation_nonce = self.dictation_nonce.wrapping_add(1);
        self.dictation_task = None;
        self.dictation = None;
        if self.dictation_phase != DictationPhase::Idle {
            self.dictation_phase = DictationPhase::Idle;
            cx.notify();
        }
    }

    pub(crate) fn dismiss_dictation_error(&mut self, cx: &mut Context<Self>) {
        if self.dictation_error.take().is_some() {
            cx.notify();
        }
    }

    fn start_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dictation_phase.is_active() {
            return;
        }
        let state = self.app_state.read(cx);
        if !state.server_status.is_ready() {
            return;
        }
        let Some(api) = state.api.clone() else {
            return;
        };
        let tokio_handle = state.runtime().handle().clone();
        let anchor = DictationDraftAnchor::from_draft(&self.composer_input.read(cx).value());

        self.dictation_nonce = self.dictation_nonce.wrapping_add(1);
        let nonce = self.dictation_nonce;
        self.dictation_error = None;
        self.dictation_phase = DictationPhase::Checking;
        cx.notify();

        self.dictation_task = Some(cx.spawn_in(window, async move |view, cx| {
            let caps_result = tokio_handle
                .spawn({
                    let api = api.clone();
                    async move { api.dictation_capabilities().await }
                })
                .await;

            match caps_result {
                Ok(Ok(caps)) if caps.available => {}
                Ok(Ok(caps)) => {
                    let message = caps
                        .reason
                        .filter(|r| !r.trim().is_empty())
                        .unwrap_or_else(|| {
                            "Connect OpenAI in Settings and install Codex CLI to use dictation."
                                .to_owned()
                        });
                    let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, message, cx));
                    return;
                }
                Ok(Err(err)) => {
                    let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, err.message, cx));
                    return;
                }
                Err(_) => {
                    let _ = view.update(cx, |this, cx| {
                        this.fail_dictation(
                            nonce,
                            "Could not check dictation availability. Try again.".to_owned(),
                            cx,
                        )
                    });
                    return;
                }
            }

            let (bridge_tx, mut bridge_rx) = mpsc::unbounded_channel();
            let ws_request = match api.dictation_ws_request() {
                Ok(request) => request,
                Err(err) => {
                    let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, err.message, cx));
                    return;
                }
            };

            let ws_rx_opt = view
                .update(cx, |this, cx| {
                    if this.dictation_nonce != nonce
                        || this.dictation_phase != DictationPhase::Checking
                    {
                        return None;
                    }
                    let bridge = match WebRtcBridge::start(bridge_tx) {
                        Ok(bridge) => bridge,
                        Err(message) => {
                            this.fail_dictation(nonce, message, cx);
                            return None;
                        }
                    };
                    let (ws, ws_rx) = DictationWsSession::spawn(&tokio_handle, ws_request);
                    this.dictation = Some(ActiveDictation { anchor, bridge, ws });
                    this.dictation_phase = DictationPhase::Connecting;
                    cx.notify();
                    Some(ws_rx)
                })
                .ok()
                .flatten();

            let Some(mut ws_rx) = ws_rx_opt else {
                return;
            };

            loop {
                enum Next {
                    Bridge(Option<BridgeEvent>),
                    Ws(Option<SessionUpdate>),
                }
                let next = futures::select! {
                    ev = bridge_rx.recv().fuse() => Next::Bridge(ev),
                    upd = ws_rx.recv().fuse() => Next::Ws(upd),
                };
                let keep_going = match next {
                    Next::Bridge(Some(BridgeEvent::Offer { sdp })) => view
                        .update(cx, |this, _| {
                            if this.dictation_nonce != nonce {
                                return false;
                            }
                            if let Some(active) = &this.dictation {
                                active.ws.send_offer(sdp);
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false),
                    Next::Bridge(Some(BridgeEvent::Connected)) => view
                        .update(cx, |this, _| {
                            if this.dictation_nonce != nonce {
                                return false;
                            }
                            if let Some(active) = &this.dictation {
                                active.ws.mark_connected();
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false),
                    Next::Bridge(Some(BridgeEvent::ReadyToFinish)) => view
                        .update(cx, |this, _| {
                            if this.dictation_nonce != nonce {
                                return false;
                            }
                            if let Some(active) = &this.dictation {
                                active.ws.mark_ready_to_finish();
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false),
                    Next::Bridge(Some(BridgeEvent::Failed(message))) => {
                        let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, message, cx));
                        false
                    }
                    Next::Bridge(None) => false,
                    Next::Ws(Some(SessionUpdate::Answer { sdp })) => view
                        .update(cx, |this, cx| {
                            if this.dictation_nonce != nonce {
                                return false;
                            }
                            if let Some(active) = &this.dictation {
                                if let Err(message) = active.bridge.apply_answer(&sdp) {
                                    this.fail_dictation(nonce, message, cx);
                                    return false;
                                }
                                true
                            } else {
                                false
                            }
                        })
                        .unwrap_or(false),
                    Next::Ws(Some(SessionUpdate::Phase(phase))) => view
                        .update(cx, |this, cx| {
                            if this.dictation_nonce != nonce {
                                return false;
                            }
                            this.dictation_phase = phase;
                            if phase == DictationPhase::Finalizing
                                && let Some(active) = &this.dictation
                            {
                                active.bridge.finish();
                            }
                            cx.notify();
                            true
                        })
                        .unwrap_or(false),
                    Next::Ws(Some(SessionUpdate::Transcript { text, .. })) => view
                        .update_in(cx, |this, window, cx| {
                            if this.dictation_nonce != nonce {
                                return false;
                            }
                            this.apply_dictation_transcript(&text, window, cx);
                            true
                        })
                        .unwrap_or(false),
                    Next::Ws(Some(SessionUpdate::Finished { heard_speech })) => {
                        let _ = view.update_in(cx, |this, window, cx| {
                            this.finish_dictation_cleanly(nonce, heard_speech, window, cx);
                        });
                        false
                    }
                    Next::Ws(Some(SessionUpdate::Error(message))) => {
                        let _ = view.update(cx, |this, cx| this.fail_dictation(nonce, message, cx));
                        false
                    }
                    Next::Ws(None) => {
                        let _ = view.update(cx, |this, cx| {
                            this.fail_dictation(
                                nonce,
                                "The dictation connection closed. Your draft is ready to review."
                                    .to_owned(),
                                cx,
                            );
                        });
                        false
                    }
                };
                if !keep_going {
                    break;
                }
            }
        }));
    }

    fn apply_dictation_transcript(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if text.trim().is_empty() {
            return;
        }
        let Some(active) = &self.dictation else {
            return;
        };
        let updated = active.anchor.splice_transcript(text);
        self.composer_has_text = !updated.trim().is_empty();
        self.composer_input.update(cx, |input, cx| {
            input.set_value(updated, window, cx);
        });
        cx.notify();
    }

    fn finish_dictation_cleanly(
        &mut self,
        nonce: u64,
        heard_speech: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dictation_nonce != nonce {
            return;
        }
        self.dictation_nonce = self.dictation_nonce.wrapping_add(1);
        self.dictation = None;
        self.dictation_task = None;
        self.dictation_phase = DictationPhase::Idle;
        if !heard_speech {
            self.dictation_error =
                Some("No speech was detected. Check your microphone and try again.".to_owned());
        }
        self.composer_input.update(cx, |input, cx| {
            input.focus(window, cx);
        });
        cx.notify();
    }

    fn fail_dictation(&mut self, nonce: u64, message: String, cx: &mut Context<Self>) {
        if self.dictation_nonce != nonce {
            return;
        }
        self.dictation_nonce = self.dictation_nonce.wrapping_add(1);
        self.dictation = None;
        self.dictation_task = None;
        self.dictation_phase = DictationPhase::Idle;
        self.dictation_error = Some(message);
        cx.notify();
    }

    pub(crate) fn send_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.follow_tail = true;
        self.app_state
            .update(cx, |state, cx| state.send_message(text, cx));
        self.scroll_to_bottom(cx);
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
        cx: &mut Context<Self>,
    ) {
        if let Some(draft) = self.request_drafts.get_mut(request_id) {
            if multi {
                draft.other_on = !draft.other_on;
            } else {
                draft.other_on = true;
                draft.selected_options.clear();
            }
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
            self.cancel_dictation(cx);
            self.last_conversation_id = state_entity.read(cx).active_conversation_id.clone();
            self.visible_turn_limit = INITIAL_VISIBLE_TURNS;
            self.follow_tail = true;
            self.pending_scroll_to_bottom = true;
        }
        let state = state_entity.read(cx);

        let pending_ids: HashSet<&str> = state
            .conversation_state
            .as_ref()
            .map(|s| {
                s.pending_input_requests
                    .iter()
                    .map(|r| r.request_id.as_str())
                    .collect()
            })
            .unwrap_or_default();
        self.request_drafts
            .retain(|id, _| pending_ids.contains(id.as_str()));

        let msg_count = state.messages.len();
        if msg_count != self.last_message_count {
            self.last_message_count = msg_count;
            if self.follow_tail {
                self.pending_scroll_to_bottom = true;
            }
        }
        if state.active_section == NavSection::Chat {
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
                .find(|a| a.id == bot_id)
                .map(|a| a.name.trim())
                .filter(|n| !n.is_empty())
                .unwrap_or(if bot_id == "main" { "Dino" } else { bot_id });
            format!("Message {bot_name}…")
        };
        if next_placeholder != self.last_composer_placeholder {
            self.last_composer_placeholder = next_placeholder.clone();
            self.composer_input
                .update(cx, |input, cx| input.set_placeholder(next_placeholder, window, cx));
        }

        let sidebar = render_sidebar(self, window, cx);
        let transcript = render_transcript_area(self, window, cx);
        let composer = render_composer(self, window, cx);
        let inspector = render_inspector(self, window, cx);
        let editor_overlay = render_bot_editor_overlay(self, window, cx);
        let rush = *crate::theme::RushTheme::global(cx);

        div()
            .size_full()
            .relative()
            .child(
                h_flex()
                    .size_full()
                    .child(sidebar)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .bg(rush.canvas)
                            .rounded_tl(crate::theme::RADIUS_WORK).rounded_bl(crate::theme::RADIUS_WORK)
                            .child(transcript)
                            .child(composer),
                    )
                    .children(inspector),
            )
            .children(editor_overlay)
    }
}
