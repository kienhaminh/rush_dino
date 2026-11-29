use std::future::Future;
use std::sync::{Arc, Mutex};

use gpui::{Context, Window};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{ApiClient, BackendProcess, ConversationFeed, FeedSnapshot};
use crate::dev_state;
use crate::models::{
    AgentSummary, BundledSpaceSpec, ChatMessage, ChatSteering, ConversationSelection,
    ConversationState, ConversationSummary, HealthResponse, SpaceView, SubscriptionMetrics,
    SystemCapabilitiesResponse, TeamMessage,
};
use crate::theme::{ActiveRushTheme, AppearancePreference, apply_appearance};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSectionKind {
    #[default]
    General,
    Providers,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavSection {
    #[default]
    Chat,
    Team,
    Spaces,
    Settings,
}

impl NavSection {
    pub const ALL: [Self; 4] = [Self::Chat, Self::Team, Self::Spaces, Self::Settings];

    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Home",
            Self::Team => "Team",
            Self::Spaces => "Spaces",
            Self::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerStatus {
    Starting,
    Ready(HealthResponse),
    Error(String),
    Stopped,
}

impl ServerStatus {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready(_))
    }
}

/// Shared GPUI application state entity bridging a Tokio runtime to GPUI views.
pub struct AppState {
    runtime: Arc<tokio::runtime::Runtime>,
    backend: Arc<Mutex<Option<BackendProcess>>>,
    feed: Option<Arc<ConversationFeed>>,

    pub active_section: NavSection,
    pub active_settings_section: SettingsSectionKind,
    pub appearance: AppearancePreference,
    pub server_status: ServerStatus,
    pub health: Option<HealthResponse>,
    pub api: Option<Arc<ApiClient>>,
    pub web_base_url: Option<String>,

    pub conversations: Vec<ConversationSummary>,
    pub active_conversation_id: String,
    pub active_bot_id: Option<String>,
    pub agents: Vec<AgentSummary>,
    pub spaces: Vec<SpaceView>,
    pub space_catalog: Vec<BundledSpaceSpec>,
    pub subscriptions: Vec<SubscriptionMetrics>,
    pub capabilities: Option<SystemCapabilitiesResponse>,
    pub thinking_level: String,

    pub messages: Vec<ChatMessage>,
    pub team_activity: Vec<TeamMessage>,
    pub direct_bot_messages: Vec<TeamMessage>,
    pub direct_bot_cursor: Option<String>,
    pub conversation_state: Option<ConversationState>,
    pub feed_connected: bool,
    pub feed_error: Option<String>,
    pub last_error: Option<String>,
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl AppState {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut state = Self::new_idle();
        if let Some(saved) = dev_state::load() {
            state.active_section = saved.active_section;
            state.active_settings_section = saved.active_settings_section;
            state.appearance = saved.appearance;
            if let Some(bot_id) = saved.active_bot_id.filter(|id| !id.trim().is_empty()) {
                state.active_bot_id = Some(bot_id);
            }
            if let Some(conv_id) = saved
                .active_conversation_id
                .filter(|id| !id.trim().is_empty())
            {
                state.active_conversation_id = conv_id;
            }
        }
        state.boot(cx);
        state
    }

    fn persist_dev_state(&self) {
        let active_section = self.active_section;
        let active_settings_section = self.active_settings_section;
        let appearance = self.appearance;
        let active_bot_id = self.active_bot_id.clone();
        let active_conversation_id = Some(self.active_conversation_id.clone());

        dev_state::update(|saved| {
            saved.active_section = active_section;
            saved.active_settings_section = active_settings_section;
            saved.appearance = appearance;
            saved.active_bot_id = active_bot_id;
            saved.active_conversation_id = active_conversation_id;
        });
    }

    pub fn new_idle() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("rushdino-tokio")
            .build()
            .expect("failed to construct Tokio runtime");

        Self {
            runtime: Arc::new(runtime),
            backend: Arc::new(Mutex::new(None)),
            feed: None,
            active_section: NavSection::Chat,
            active_settings_section: SettingsSectionKind::General,
            appearance: AppearancePreference::System,
            server_status: ServerStatus::Starting,
            health: None,
            api: None,
            web_base_url: None,
            conversations: Vec::new(),
            active_conversation_id: ConversationSelection::DESKTOP_DEFAULT_ID.to_owned(),
            active_bot_id: Some("main".to_owned()),
            agents: Vec::new(),
            spaces: Vec::new(),
            space_catalog: Vec::new(),
            subscriptions: Vec::new(),
            capabilities: None,
            thinking_level: "medium".to_owned(),
            messages: Vec::new(),
            team_activity: Vec::new(),
            direct_bot_messages: Vec::new(),
            direct_bot_cursor: None,
            conversation_state: None,
            feed_connected: false,
            feed_error: None,
            last_error: None,
        }
    }

    pub fn runtime(&self) -> &Arc<tokio::runtime::Runtime> {
        &self.runtime
    }

    /// Runs an async future on the shared Tokio runtime and applies its result on the GPUI foreground thread.
    pub fn spawn_tokio<F, T, C>(&self, cx: &mut Context<Self>, fut: F, on_complete: C)
    where
        F: Future<Output = T> + Send + 'static,
        T: Send + 'static,
        C: FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.runtime.spawn(async move {
            let result = fut.await;
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |state, cx| {
                    on_complete(state, result, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn boot(&mut self, cx: &mut Context<Self>) {
        self.server_status = ServerStatus::Starting;
        self.last_error = None;
        let backend_slot = Arc::clone(&self.backend);

        self.spawn_tokio(
            cx,
            async move {
                let (process, health) = BackendProcess::connect_or_start().await?;
                let api = Arc::new(ApiClient::new(
                    process.base_url.clone(),
                    &process.secret_hex,
                ));
                let web_base_url = process.web_base_url.clone();
                if let Ok(mut guard) = backend_slot.lock() {
                    if let Some(mut old) = guard.take() {
                        old.stop();
                    }
                    *guard = Some(process);
                }
                Ok::<_, anyhow::Error>((api, web_base_url, health))
            },
            |state, result, cx| match result {
                Ok((api, web_base_url, health)) => {
                    state.api = Some(api);
                    state.web_base_url = web_base_url;
                    state.health = Some(health.clone());
                    state.server_status = ServerStatus::Ready(health);
                    state.last_error = None;
                    state.refresh_all(cx);
                    state.start_feed(cx);
                }
                Err(err) => {
                    let msg = err.to_string();
                    state.server_status = ServerStatus::Error(msg.clone());
                    state.last_error = Some(msg);
                }
            },
        );
    }

    pub fn retry_connect(&mut self, cx: &mut Context<Self>) {
        self.stop_feed();
        self.boot(cx);
        cx.notify();
    }

    pub fn clear_last_error(&mut self, cx: &mut Context<Self>) {
        if self.last_error.take().is_some() {
            cx.notify();
        }
    }

    pub fn navigate(&mut self, section: NavSection, cx: &mut Context<Self>) {
        if self.active_section != section {
            self.active_section = section;
            self.persist_dev_state();
            cx.notify();
        }
    }

    pub fn navigate_settings(&mut self, section: SettingsSectionKind, cx: &mut Context<Self>) {
        let changed =
            self.active_section != NavSection::Settings || self.active_settings_section != section;
        self.active_section = NavSection::Settings;
        self.active_settings_section = section;
        self.persist_dev_state();
        if changed {
            cx.notify();
        }
    }

    pub fn set_appearance(
        &mut self,
        preference: AppearancePreference,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.appearance = preference;
        apply_appearance(preference, window, cx);
        self.persist_dev_state();
        cx.notify();
    }

    pub fn toggle_theme(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        let next = if cx.rush_theme().is_dark {
            AppearancePreference::Light
        } else {
            AppearancePreference::Dark
        };
        self.set_appearance(next, window, cx);
    }

    pub fn select_conversation(&mut self, id: impl Into<String>, cx: &mut Context<Self>) {
        let next = id.into();
        if self.active_conversation_id == next {
            return;
        }
        self.active_conversation_id = next;
        self.messages.clear();
        self.conversation_state = None;
        self.feed_error = None;
        self.persist_dev_state();
        self.start_feed(cx);
        cx.notify();
    }

    pub fn select_bot(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        if self.active_bot_id != id {
            self.active_bot_id = id.clone();
            self.persist_dev_state();
            if let Some(bot_id) = id.filter(|id| id != "main") {
                self.direct_bot_messages.clear();
                self.direct_bot_cursor = None;
                self.refresh_direct_bot_messages(bot_id, cx);
            } else {
                self.refresh_team_activity(cx);
            }
            cx.notify();
        }
    }

    pub fn is_using_credits(&self) -> bool {
        self.subscriptions
            .iter()
            .any(SubscriptionMetrics::is_using_credits)
    }

    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.refresh_conversations(cx);
        self.refresh_agents(cx);
        self.refresh_team_activity(cx);
        if let Some(bot_id) = self.active_bot_id.clone().filter(|id| id != "main") {
            self.refresh_direct_bot_messages(bot_id, cx);
        }
        self.refresh_spaces(cx);
        self.refresh_usage(cx);
        self.refresh_capabilities(cx);
    }

    pub fn refresh_team_activity(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.list_team_activity(None, None, 100).await },
            |state, result, _| {
                if let Ok(page) = result {
                    state.team_activity = page.items;
                }
            },
        );
    }

    pub fn refresh_direct_bot_messages(&mut self, agent_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let target_id = agent_id.clone();
        self.spawn_tokio(
            cx,
            async move { api.list_team_activity(Some(&agent_id), None, 50).await },
            move |state, result, _| {
                if state.active_bot_id.as_deref() != Some(target_id.as_str()) {
                    return;
                }
                if let Ok(mut page) = result {
                    page.items.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                    state.direct_bot_messages = page.items;
                    state.direct_bot_cursor = page.next_cursor;
                }
            },
        );
    }

    pub fn refresh_capabilities(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.get_capabilities().await },
            |state, result, _| {
                if let Ok(caps) = result {
                    state.capabilities = Some(caps);
                }
            },
        );
    }

    pub fn refresh_conversations(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.list_conversations().await },
            |state, result, cx| match result {
                Ok(resp) => {
                    let resolved = ConversationSelection::resolve(
                        Some(&state.active_conversation_id),
                        &resp.items,
                    );
                    let changed = resolved != state.active_conversation_id;
                    state.conversations = resp.items;
                    if changed {
                        state.active_conversation_id = resolved;
                        state.start_feed(cx);
                    }
                }
                Err(err) => {
                    state.last_error = Some(err.message);
                }
            },
        );
    }

    pub fn refresh_agents(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.list_agents().await },
            |state, result, _| match result {
                Ok(resp) => state.agents = resp.items,
                Err(err) => state.last_error = Some(err.message),
            },
        );
    }

    pub fn refresh_spaces(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move {
                let spaces = api.list_spaces().await?;
                let catalog = api.list_space_catalog().await.unwrap_or_default();
                Ok::<_, crate::client::ApiError>((spaces, catalog))
            },
            |state, result, _| match result {
                Ok((spaces, catalog)) => {
                    state.spaces = spaces;
                    state.space_catalog = catalog;
                }
                Err(err) => state.last_error = Some(err.message),
            },
        );
    }

    pub fn refresh_usage(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.get_provider_usage().await },
            |state, result, _| match result {
                Ok(usage) => state.subscriptions = usage,
                Err(err) => {
                    eprintln!("warning: failed to refresh subscription usage: {err}");
                    if err.status_code != Some(404) && state.last_error.is_none() {
                        state.last_error = Some(err.message);
                    }
                }
            },
        );
    }

    pub fn send_message(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let message = text.into();
        if message.trim().is_empty() {
            return;
        }
        if let Some(bot_id) = self.active_bot_id.clone().filter(|id| id != "main") {
            let target_bot = bot_id.clone();
            self.spawn_tokio(
                cx,
                async move { api.assign_agent_work(&bot_id, &message).await },
                move |state, result, cx| match result {
                    Ok(_) => {
                        state.refresh_direct_bot_messages(target_bot, cx);
                        state.refresh_team_activity(cx);
                        state.refresh_agents(cx);
                    }
                    Err(err) => {
                        state.last_error = Some(err.message);
                    }
                },
            );
            return;
        }
        let conversation_id = self.active_conversation_id.clone();
        let steering = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .filter(|r| r.is_active())
            .map(|r| ChatSteering::new(&r.id));
        let feed = self.feed.clone();

        self.spawn_tokio(
            cx,
            async move {
                let run = api
                    .submit_chat(&message, &conversation_id, steering.as_ref())
                    .await?;
                if let Some(feed) = feed {
                    feed.observe_admission(&run).await;
                    feed.refresh().await;
                }
                Ok::<_, crate::client::ApiError>(run)
            },
            |state, result, _| {
                if let Err(err) = result {
                    state.last_error = Some(err.message);
                }
            },
        );
    }

    pub fn abort_active_run(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(run_id) = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .map(|r| r.id.clone())
        else {
            return;
        };
        let feed = self.feed.clone();
        self.spawn_tokio(
            cx,
            async move {
                let run = api.abort_run(&run_id).await?;
                if let Some(feed) = feed {
                    feed.refresh().await;
                }
                Ok::<_, crate::client::ApiError>(run)
            },
            |state, result, _| {
                if let Err(err) = result {
                    state.last_error = Some(err.message);
                }
            },
        );
    }

    pub fn resolve_input_request(
        &mut self,
        request_id: String,
        values: Option<Value>,
        displayed_command: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let feed = self.feed.clone();
        self.spawn_tokio(
            cx,
            async move {
                let res = api
                    .answer_chat_input(&request_id, values, displayed_command.as_deref())
                    .await?;
                if let Some(feed) = feed {
                    feed.refresh().await;
                }
                Ok::<_, crate::client::ApiError>(res)
            },
            |state, result, _| {
                if let Err(err) = result {
                    state.last_error = Some(err.message);
                }
            },
        );
    }

    pub fn toggle_space(
        &mut self,
        space_id: String,
        enabled: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.toggle_space(&space_id, enabled).await },
            |state, result, cx| match result {
                Ok(_) => {
                    state.refresh_spaces(cx);
                    state.refresh_agents(cx);
                }
                Err(err) => state.last_error = Some(err.message),
            },
        );
    }

    pub fn install_space(&mut self, source: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.install_space(&source).await },
            |state, result, cx| match result {
                Ok(_) => {
                    state.refresh_spaces(cx);
                    state.refresh_agents(cx);
                }
                Err(err) => state.last_error = Some(err.message),
            },
        );
    }

    pub fn open_external_url(&mut self, url: &str) {
        if let Err(err) = open::that(url) {
            self.last_error = Some(format!("Failed to open URL: {err}"));
        }
    }

    pub fn open_web_workspace(&mut self, path: impl Into<String>, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let path = path.into();
        let web_base = self
            .web_base_url
            .clone()
            .unwrap_or_else(|| api.base_url.clone());
        self.spawn_tokio(
            cx,
            async move {
                let token = api.issue_web_launch_token().await?;
                let sep = if path.contains('?') { '&' } else { '?' };
                let target = format!("{web_base}{path}{sep}launch={}", token.token);
                open::that(&target)
                    .map_err(|e| crate::client::ApiError::new(e.to_string(), None, None))?;
                Ok::<_, crate::client::ApiError>(())
            },
            |state, result, _| {
                if let Err(err) = result {
                    state.last_error = Some(err.message);
                }
            },
        );
    }

    pub fn shutdown(&mut self) {
        self.stop_feed();
        if let Ok(mut guard) = self.backend.lock()
            && let Some(mut child) = guard.take()
        {
            child.stop();
        }
        if self.server_status.is_ready() {
            self.server_status = ServerStatus::Stopped;
        }
    }

    fn stop_feed(&mut self) {
        if let Some(feed) = self.feed.take() {
            let rt = Arc::clone(&self.runtime);
            rt.spawn(async move {
                feed.stop().await;
            });
        }
    }

    fn start_feed(&mut self, cx: &mut Context<Self>) {
        self.stop_feed();
        let Some(api) = self.api.clone() else {
            return;
        };
        let (feed, mut rx) =
            ConversationFeed::start(&self.runtime, api, self.active_conversation_id.clone());
        let feed_for_refresh = Arc::clone(&feed);
        self.runtime.spawn(async move {
            feed_for_refresh.refresh().await;
        });
        self.feed = Some(feed);

        cx.spawn(async move |this, cx| {
            while let Some(snapshot) = rx.recv().await {
                let updated = this.update(cx, |state, cx| {
                    if state.apply_feed_snapshot(snapshot) {
                        state.refresh_team_activity(cx);
                        if let Some(bot_id) = state.active_bot_id.clone().filter(|id| id != "main") {
                            state.refresh_direct_bot_messages(bot_id, cx);
                        }
                    }
                    cx.notify();
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_feed_snapshot(&mut self, snapshot: FeedSnapshot) -> bool {
        if snapshot.conversation_id != self.active_conversation_id {
            return false;
        }
        let prev_len = self.messages.len();
        let prev_run = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .map(|r| (r.id.clone(), r.state.clone()));

        self.messages = snapshot.messages;
        if snapshot.state.is_some() {
            self.conversation_state = snapshot.state;
        }
        self.feed_connected = snapshot.connected;
        self.feed_error = snapshot.error;
        if let Some(failed) = snapshot.failed_runs.into_iter().last() {
            self.last_error = failed
                .error
                .or_else(|| Some(format!("Run {} failed", failed.id)));
        }

        let next_run = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .map(|r| (r.id.clone(), r.state.clone()));
        self.messages.len() != prev_len || prev_run != next_run
    }
}
