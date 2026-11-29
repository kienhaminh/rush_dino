use std::collections::{HashMap, HashSet};

use gpui::{
    AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, ScrollHandle,
    Styled as _, Subscription, Window, div, point, px,
};
use gpui_component::{
    h_flex,
    input::{InputEvent, InputState, TextareaState},
    v_flex,
};
use serde_json::Value;

use crate::models::{AgentSummary, ChatMessage, InputRequest};
use crate::state::AppState;
use crate::theme::ActiveRushTheme as _;
use crate::views::chat::composer::render_composer;
use crate::views::chat::helpers::{
    INITIAL_VISIBLE_TURNS, OLDER_TURNS_PAGE_SIZE, normalize_thinking_level,
};
use crate::views::chat::input_requests::RequestDraft;
use crate::views::chat::inspector::render_inspector;
use crate::views::chat::sidebar::{render_bot_editor_overlay, render_sidebar};
use crate::views::chat::transcript::render_transcript_area;
use crate::views::team::helpers::{BotFormValues, build_persist_request, validate_bot_form};

pub(crate) struct BotEditorState {
    pub editing_id: Option<String>,
    pub name_input: Entity<InputState>,
    pub display_name_input: Entity<InputState>,
    pub description_input: Entity<InputState>,
    pub model_input: Entity<InputState>,
    pub system_prompt_input: Entity<TextareaState>,
    pub space_id: String,
    pub is_space_lead: bool,
    pub error: Option<String>,
    pub saving: bool,
}

pub struct ChatView {
    app_state: Entity<AppState>,
    search_input: Entity<InputState>,
    composer_input: Entity<TextareaState>,
    transcript_scroll: ScrollHandle,

    search_open: bool,
    inspector_open: bool,
    composer_menu_open: bool,
    bot_editor: Option<BotEditorState>,
    deleting_bot: bool,

    visible_turn_limit: usize,
    older_cursor: Option<String>,
    older_messages: Vec<ChatMessage>,
    loading_older: bool,
    creating_chat: bool,
    compacting: bool,
    compact_notice: Option<String>,
    follow_tail: bool,
    pending_scroll_to_bottom: bool,
    last_message_count: usize,
    last_conversation_id: String,

    request_drafts: HashMap<String, RequestDraft>,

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

        let search_sub = cx.subscribe(&search_input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });

        let composer_sub =
            cx.subscribe_in(&composer_input, window, |this, _, event: &InputEvent, window, cx| {
                match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { shift: false, .. } => {
                        this.submit_composer(window, cx);
                    }
                    _ => {}
                }
            });

        Self {
            app_state,
            search_input,
            composer_input,
            transcript_scroll: ScrollHandle::default(),
            search_open: false,
            inspector_open: true,
            composer_menu_open: false,
            bot_editor: None,
            deleting_bot: false,
            visible_turn_limit: INITIAL_VISIBLE_TURNS,
            older_cursor: None,
            older_messages: Vec::new(),
            loading_older: false,
            creating_chat: false,
            compacting: false,
            compact_notice: None,
            follow_tail: true,
            pending_scroll_to_bottom: true,
            last_message_count,
            last_conversation_id,
            request_drafts: HashMap::new(),
            _subscriptions: vec![state_sub, search_sub, composer_sub],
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

    pub(crate) fn transcript_scroll(&self) -> &ScrollHandle {
        &self.transcript_scroll
    }

    pub(crate) fn search_open(&self) -> bool {
        self.search_open
    }

    pub(crate) fn inspector_open(&self) -> bool {
        self.inspector_open
    }

    pub(crate) fn composer_menu_open(&self) -> bool {
        self.composer_menu_open
    }

    pub(crate) fn bot_editor(&self) -> Option<&BotEditorState> {
        self.bot_editor.as_ref()
    }

    pub(crate) fn deleting_bot(&self) -> bool {
        self.deleting_bot
    }

    pub(crate) fn visible_turn_limit(&self) -> usize {
        self.visible_turn_limit
    }

    pub(crate) fn older_cursor(&self) -> Option<&str> {
        self.older_cursor.as_deref()
    }

    pub(crate) fn older_messages(&self) -> &[ChatMessage] {
        &self.older_messages
    }

    pub(crate) fn loading_older(&self) -> bool {
        self.loading_older
    }

    pub(crate) fn compacting(&self) -> bool {
        self.compacting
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
        cx.notify();
    }

    pub(crate) fn toggle_composer_menu(&mut self, cx: &mut Context<Self>) {
        self.composer_menu_open = !self.composer_menu_open;
        cx.notify();
    }

    pub(crate) fn select_bot(&mut self, bot_id: String, cx: &mut Context<Self>) {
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
        let model_input = cx.new(|cx| InputState::new(window, cx).placeholder("Auto / default"));
        let system_prompt_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("System instructions for this bot…")
                .auto_grow(3, 8)
        });
        name_input.update(cx, |i, cx| i.focus(window, cx));
        self.bot_editor = Some(BotEditorState {
            editing_id: None,
            name_input,
            display_name_input,
            description_input,
            model_input,
            system_prompt_input,
            space_id: String::new(),
            is_space_lead: false,
            error: None,
            saving: false,
        });
        cx.notify();
    }

    pub(crate) fn open_edit_bot_editor(
        &mut self,
        agent: &AgentSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(agent.id.clone(), window, cx);
            input
        });
        let display_name_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(agent.name.clone(), window, cx);
            input
        });
        let description_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(agent.description.clone(), window, cx);
            input
        });
        let model_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(agent.model.clone().unwrap_or_default(), window, cx);
            input
        });
        let system_prompt_input = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx).auto_grow(3, 8);
            input.set_value(agent.system_prompt.clone(), window, cx);
            input
        });
        self.bot_editor = Some(BotEditorState {
            editing_id: Some(agent.id.clone()),
            name_input,
            display_name_input,
            description_input,
            model_input,
            system_prompt_input,
            space_id: agent.space_id.clone().unwrap_or_default(),
            is_space_lead: agent.space_lead,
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
            if editor.space_id.is_empty() {
                editor.is_space_lead = false;
            }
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
            editing_id: editor.editing_id.clone(),
            name: editor.name_input.read(cx).value().to_string(),
            display_name: editor.display_name_input.read(cx).value().to_string(),
            description: editor.description_input.read(cx).value().to_string(),
            model: editor.model_input.read(cx).value().to_string(),
            effort: String::new(),
            system_prompt: editor.system_prompt_input.read(cx).value().to_string(),
            space_id: editor.space_id.clone(),
            is_space_lead: editor.is_space_lead,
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
        let existing = values
            .editing_id
            .as_deref()
            .and_then(|id| state.agents.iter().find(|a| a.id == id));
        let payload = build_persist_request(&values, existing);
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
                        state.active_bot_id = Some(id);
                        state.refresh_agents(cx);
                    }
                },
            );
        });
    }

    pub(crate) fn delete_bot(&mut self, agent_id: String, cx: &mut Context<Self>) {
        if self.deleting_bot || agent_id == "main" {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.deleting_bot = true;
        cx.notify();

        let view = cx.weak_entity();
        self.app_state.update(cx, |state, cx| {
            state.spawn_tokio(
                cx,
                async move { api.delete_agent(&agent_id).await },
                move |state, result, cx| {
                    let mut deleted = false;
                    let _ = view.update(cx, |this, view_cx| {
                        this.deleting_bot = false;
                        match result {
                            Ok(_) => deleted = true,
                            Err(err) => state.last_error = Some(err.message),
                        }
                        view_cx.notify();
                    });
                    if deleted {
                        state.active_bot_id = Some("main".to_owned());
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
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.creating_chat = true;
        self.composer_menu_open = false;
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
        if self.loading_older {
            return;
        }
        self.visible_turn_limit = self.visible_turn_limit.saturating_add(OLDER_TURNS_PAGE_SIZE);
        let Some(cursor) = self.older_cursor.clone() else {
            cx.notify();
            return;
        };
        let state = self.app_state.read(cx);
        let Some(api) = state.api.clone() else {
            cx.notify();
            return;
        };
        let conv_id = state.active_conversation_id.clone();
        self.loading_older = true;
        cx.notify();

        let view = cx.weak_entity();
        self.app_state.update(cx, |state, cx| {
            state.spawn_tokio(
                cx,
                async move { api.conversation_history(&conv_id, &cursor).await },
                move |state, result, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.loading_older = false;
                        match result {
                            Ok(page) => {
                                this.older_cursor = page.older_cursor;
                                let mut prepended: Vec<ChatMessage> =
                                    page.messages.into_iter().map(|d| d.message).collect();
                                prepended.append(&mut this.older_messages);
                                this.older_messages = prepended;
                            }
                            Err(err) => {
                                state.last_error = Some(err.message);
                            }
                        }
                        cx.notify();
                    });
                },
            );
        });
    }

    pub(crate) fn populate_composer(
        &mut self,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer_input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(crate) fn submit_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer_input.read(cx).value().to_string();
        if text.trim().is_empty() || !self.app_state.read(cx).server_status.is_ready() {
            return;
        }
        self.composer_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.follow_tail = true;
        self.send_text(text, cx);
    }

    pub(crate) fn send_text(&mut self, text: String, cx: &mut Context<Self>) {
        self.compact_notice = None;
        self.follow_tail = true;
        self.app_state
            .update(cx, |state, cx| state.send_message(text, cx));
        self.scroll_to_bottom(cx);
    }

    pub(crate) fn abort_active_run(&mut self, cx: &mut Context<Self>) {
        self.app_state
            .update(cx, |state, cx| state.abort_active_run(cx));
    }

    pub(crate) fn cycle_thinking_level(&mut self, cx: &mut Context<Self>) {
        let current = normalize_thinking_level(&self.app_state.read(cx).thinking_level);
        let next = match current {
            "off" => "low",
            "low" => "medium",
            "medium" => "high",
            _ => "off",
        };
        self.set_thinking_level(next.to_owned(), cx);
    }

    pub(crate) fn set_thinking_level(&mut self, level: String, cx: &mut Context<Self>) {
        let normalized = normalize_thinking_level(&level).to_owned();
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.app_state
                .update(cx, |s, cx| {
                    s.thinking_level = normalized;
                    cx.notify();
                });
            return;
        };
        self.app_state.update(cx, |state, cx| {
            state.thinking_level = normalized.clone();
            cx.notify();
            state.spawn_tokio(
                cx,
                async move { api.set_thinking_level(&normalized).await },
                |state, result, _| match result {
                    Ok(resp) => state.thinking_level = resp.level,
                    Err(err) => state.last_error = Some(err.message),
                },
            );
        });
    }

    pub(crate) fn compact_active_conversation(&mut self, cx: &mut Context<Self>) {
        if self.compacting {
            return;
        }
        let state = self.app_state.read(cx);
        let Some(api) = state.api.clone() else {
            return;
        };
        let conv_id = state.active_conversation_id.clone();
        self.compacting = true;
        self.composer_menu_open = false;
        self.compact_notice = None;
        cx.notify();

        let view = cx.weak_entity();
        self.app_state.update(cx, |state, cx| {
            state.spawn_tokio(
                cx,
                async move { api.compact_conversation(&conv_id).await },
                move |state, result, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.compacting = false;
                        match result {
                            Ok(resp) => {
                                this.compact_notice = Some(if resp.status == "compacted" {
                                    "Conversation compacted".to_owned()
                                } else {
                                    "Conversation already compact".to_owned()
                                });
                            }
                            Err(err) => {
                                state.last_error = Some(err.message);
                            }
                        }
                        cx.notify();
                    });
                },
            );
        });
    }

    pub(crate) fn resolve_input_request(
        &mut self,
        request_id: String,
        values: Option<Value>,
        displayed_command: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.request_drafts.remove(&request_id);
        self.app_state.update(cx, |state, cx| {
            state.resolve_input_request(request_id, values, displayed_command, cx);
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
        let max_y = self.transcript_scroll.max_offset().y;
        self.transcript_scroll.set_offset(point(px(0.0), -max_y));
        cx.notify();
    }

    fn on_app_state_changed(&mut self, state_entity: &Entity<AppState>, cx: &mut Context<Self>) {
        let state = state_entity.read(cx);
        if state.active_conversation_id != self.last_conversation_id {
            self.last_conversation_id = state.active_conversation_id.clone();
            self.visible_turn_limit = INITIAL_VISIBLE_TURNS;
            self.older_cursor = None;
            self.older_messages.clear();
            self.compact_notice = None;
            self.follow_tail = true;
            self.pending_scroll_to_bottom = true;
        }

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
        cx.notify();
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_scroll_to_bottom {
            self.pending_scroll_to_bottom = false;
            let scroll = self.transcript_scroll.clone();
            window.on_next_frame(move |_, _| {
                let max_y = scroll.max_offset().y;
                scroll.set_offset(point(px(0.0), -max_y));
            });
        }

        let rush = *cx.rush_theme();
        let sidebar = render_sidebar(self, window, cx);
        let transcript = render_transcript_area(self, window, cx);
        let composer = render_composer(self, window, cx);
        let inspector = render_inspector(self, window, cx);
        let editor_overlay = render_bot_editor_overlay(self, window, cx);

        div()
            .size_full()
            .relative()
            .bg(rush.canvas)
            .child(
                h_flex()
                    .size_full()
                    .bg(rush.canvas)
                    .child(sidebar)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .bg(rush.canvas)
                            .child(transcript)
                            .child(composer),
                    )
                    .children(inspector),
            )
            .children(editor_overlay)
    }
}
