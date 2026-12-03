use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};

use gpui::{Context, Window};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::profiles::{
    is_loopback_url, load_saved_servers, save_saved_servers,
};
use crate::client::{
    ApiClient, BackendProcess, ConversationFeed, FeedSnapshot, SavedServers, SecretStore,
    ServerKind, default_secret_store,
};
use crate::dev_state;
use crate::models::{
    AgentSetupPatch, AgentSummary, AttentionItem, AvailableModel, BotTask, BotTelegramStatus, BundledSpaceSpec, ChatMessage, ChatSteering, ConversationSelection,
    ConversationState, ConversationSummary, HealthResponse, ProviderProfileSummary, SpaceView, SubscriptionMetrics,
    SystemCapabilitiesResponse, TeamMessage, board_open_task,
};
use crate::theme::{AppearancePreference, apply_appearance};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSectionKind {
    #[default]
    #[serde(alias = "security")]
    General,
    Providers,
    Metrics,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavSection {
    #[default]
    #[serde(alias = "team")]
    Chat,
    Brain,
    Board,
    Channels,
    Spaces,
    Settings,
}

impl NavSection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Home",
            Self::Brain => "Brain",
            Self::Board => "Board",
            Self::Channels => "Channels",
            Self::Spaces => "Spaces",
            Self::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerStatus {
    Unconfigured,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveServerInfo {
    pub profile_id: Option<String>,
    pub name: String,
    pub kind: ServerKind,
    pub api_url: Option<String>,
    pub from_env: bool,
}

/// Shared GPUI application state entity bridging a Tokio runtime to GPUI views.
pub struct AppState {
    runtime: Arc<tokio::runtime::Runtime>,
    backend: Arc<Mutex<Option<BackendProcess>>>,
    feed: Option<Arc<ConversationFeed>>,

    pub active_section: NavSection,
    pub active_settings_section: SettingsSectionKind,
    pub appearance: AppearancePreference,
    /// Developer mode: shows debugging and tuning tools; off by default, kept like the theme.
    pub developer_mode: bool,
    pub saved_servers: SavedServers,
    pub active_server: Option<ActiveServerInfo>,
    pub local_binary_available: bool,
    pub show_server_connect: bool,
    secret_store: Arc<dyn SecretStore>,
    pub server_status: ServerStatus,
    pub health: Option<HealthResponse>,
    pub api: Option<Arc<ApiClient>>,

    pub conversations: Vec<ConversationSummary>,
    pub active_conversation_id: String,
    pub active_bot_id: Option<String>,
    pub agents: Vec<AgentSummary>,
    pub spaces: Vec<SpaceView>,
    pub space_catalog: Vec<BundledSpaceSpec>,
    pub subscriptions: Vec<SubscriptionMetrics>,
    pub capabilities: Option<SystemCapabilitiesResponse>,

    pub messages: Vec<ChatMessage>,
    pub team_activity: Vec<TeamMessage>,
    pub direct_bot_messages: Vec<TeamMessage>,
    pub conversation_state: Option<ConversationState>,
    pub feed_connected: bool,
    pub feed_error: Option<String>,
    pub last_error: Option<String>,
    /// Board tasks and attention items behind the inspector's Work list.
    pub bot_tasks: Vec<BotTask>,
    pub attention_items: Vec<AttentionItem>,
    /// Whether the first Work load finished (success or error).
    pub work_loaded: bool,
    pub work_error: Option<String>,
    /// Task whose Board drawer is open; the drawer reads it from `bot_tasks` each render.
    pub board_task_id: Option<String>,
    /// The Brain page's data (`views::brain` loads it).
    pub brain: crate::models::brain::BrainData,
    /// The open Space page and each desktop Space page's data (`views::spaces` loads it).
    pub space_pages: crate::models::space_pages::SpacePages,
    /// Telegram status per bot id, for the inspector's Communication row.
    pub telegram_status: HashMap<String, BotTelegramStatus>,
    /// Provider profiles and their model catalogs for the inspector's Setup selects.
    pub provider_profiles: Vec<ProviderProfileSummary>,
    pub provider_models: HashMap<String, Vec<AvailableModel>>,
    pub failed_provider_models: HashSet<String>,
    /// Incremented on every server connection change so views never rely on pointer addresses.
    pub connection_generation: u64,
    /// Bot whose Setup change is in flight (its selects are locked meanwhile).
    pub setup_saving: Option<String>,
    inspector_refresh_started: bool,
    board_refresh_started: bool,
}

/// How often the inspector's Work and Telegram data refresh while the server is ready.
const INSPECTOR_REFRESH: std::time::Duration = std::time::Duration::from_secs(10);
/// How often board tasks refresh while the Board is open (web `refetchInterval`).
const BOARD_REFRESH: std::time::Duration = std::time::Duration::from_secs(5);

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
            state.developer_mode = saved.developer_mode;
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
        state.saved_servers = load_saved_servers();
        state.local_binary_available = BackendProcess::resolve_server_binary().is_ok();
        state.boot(cx);
        state
    }

    fn persist_dev_state(&self) {
        let active_section = self.active_section;
        let active_settings_section = self.active_settings_section;
        let appearance = self.appearance;
        let developer_mode = self.developer_mode;
        let active_bot_id = self.active_bot_id.clone();
        let active_conversation_id = Some(self.active_conversation_id.clone());

        dev_state::update(|saved| {
            saved.active_section = active_section;
            saved.active_settings_section = active_settings_section;
            saved.appearance = appearance;
            saved.developer_mode = developer_mode;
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
            developer_mode: false,
            saved_servers: SavedServers::default(),
            active_server: None,
            local_binary_available: false,
            show_server_connect: false,
            secret_store: default_secret_store(),
            server_status: ServerStatus::Starting,
            health: None,
            api: None,
            conversations: Vec::new(),
            active_conversation_id: ConversationSelection::DESKTOP_DEFAULT_ID.to_owned(),
            active_bot_id: Some("main".to_owned()),
            agents: Vec::new(),
            spaces: Vec::new(),
            space_catalog: Vec::new(),
            subscriptions: Vec::new(),
            capabilities: None,
            messages: Vec::new(),
            team_activity: Vec::new(),
            direct_bot_messages: Vec::new(),
            conversation_state: None,
            feed_connected: false,
            feed_error: None,
            last_error: None,
            bot_tasks: Vec::new(),
            attention_items: Vec::new(),
            work_loaded: false,
            work_error: None,
            board_task_id: None,
            brain: Default::default(),
            space_pages: Default::default(),
            telegram_status: HashMap::new(),
            provider_profiles: Vec::new(),
            provider_models: HashMap::new(),
            failed_provider_models: HashSet::new(),
            connection_generation: 0,
            setup_saving: None,
            inspector_refresh_started: false,
            board_refresh_started: false,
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
        enum BootTarget {
            Remote {
                base_url: String,
                secret_hex: String,
            },
            Local,
        }

        let target = if let Some((base_url, secret_hex)) = BackendProcess::env_override() {
            let is_local = is_loopback_url(&base_url);
            self.active_server = Some(ActiveServerInfo {
                profile_id: None,
                name: if is_local {
                    "Local server".to_owned()
                } else {
                    base_url.clone()
                },
                kind: if is_local {
                    ServerKind::Local
                } else {
                    ServerKind::Remote
                },
                api_url: Some(base_url.clone()),
                from_env: true,
            });
            BootTarget::Remote {
                base_url,
                secret_hex,
            }
        } else if let Some(profile) = self.saved_servers.active_profile().cloned() {
            self.active_server = Some(ActiveServerInfo {
                profile_id: Some(profile.id.clone()),
                name: profile.name.clone(),
                kind: profile.kind,
                api_url: profile.api_url.clone(),
                from_env: false,
            });
            match profile.kind {
                ServerKind::Local => BootTarget::Local,
                ServerKind::Remote => {
                    let Some(api_url) = profile.api_url.clone() else {
                        let msg = "Saved server profile has no address. Pair this server again."
                            .to_owned();
                        self.server_status = ServerStatus::Error(msg.clone());
                        self.last_error = Some(msg);
                        return;
                    };
                    match self.secret_store.load_secret(&profile.id) {
                        Ok(Some(secret_hex)) if !secret_hex.trim().is_empty() => BootTarget::Remote {
                            base_url: api_url,
                            secret_hex,
                        },
                        Ok(_) => {
                            let msg = "Saved credential is missing from your OS keychain. Switch server or pair again."
                                .to_owned();
                            self.server_status = ServerStatus::Error(msg.clone());
                            self.last_error = Some(msg);
                            return;
                        }
                        Err(err) => {
                            let msg = format!("Could not read credential from OS keychain: {err}");
                            self.server_status = ServerStatus::Error(msg.clone());
                            self.last_error = Some(msg);
                            return;
                        }
                    }
                }
            }
        } else {
            self.active_server = None;
            self.api = None;
            self.health = None;
            self.server_status = ServerStatus::Unconfigured;
            self.last_error = None;
            return;
        };

        self.server_status = ServerStatus::Starting;
        self.last_error = None;
        let backend_slot = Arc::clone(&self.backend);

        self.spawn_tokio(
            cx,
            async move {
                let (process, health) = match target {
                    BootTarget::Remote {
                        base_url,
                        secret_hex,
                    } => BackendProcess::connect_remote(&base_url, &secret_hex).await?,
                    BootTarget::Local => BackendProcess::start().await?,
                };
                let api = Arc::new(
                    ApiClient::new(process.base_url.clone(), &process.secret_hex)
                        .map_err(|err| anyhow::anyhow!(err.message))?,
                );
                if let Ok(mut guard) = backend_slot.lock() {
                    if let Some(mut old) = guard.take() {
                        old.stop();
                    }
                    *guard = Some(process);
                }
                Ok::<_, anyhow::Error>((api, health))
            },
            |state, result, cx| match result {
                Ok((api, health)) => {
                    state.connection_generation = state.connection_generation.wrapping_add(1);
                    state.api = Some(api);
                    state.health = Some(health.clone());
                    state.server_status = ServerStatus::Ready(health);
                    state.last_error = None;
                    state.refresh_all(cx);
                    state.start_feed(cx);
                    state.start_inspector_refresh(cx);
                    state.start_board_refresh(cx);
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

    pub fn open_server_connect(&mut self, cx: &mut Context<Self>) {
        self.local_binary_available = BackendProcess::resolve_server_binary().is_ok();
        self.show_server_connect = true;
        cx.notify();
    }

    pub fn close_server_connect(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.server_status, ServerStatus::Unconfigured) && self.show_server_connect {
            self.show_server_connect = false;
            cx.notify();
        }
    }

    pub fn use_local_server(&mut self, cx: &mut Context<Self>) {
        self.reset_server_session_state();
        self.saved_servers.ensure_local();
        if let Err(err) = save_saved_servers(&self.saved_servers) {
            self.last_error = Some(format!("Failed to save server profile: {err}"));
        }
        self.show_server_connect = false;
        self.boot(cx);
        cx.notify();
    }

    pub fn select_server_profile(&mut self, profile_id: String, cx: &mut Context<Self>) {
        if !self.saved_servers.profiles.iter().any(|p| p.id == profile_id) {
            return;
        }
        self.reset_server_session_state();
        self.saved_servers.active_profile_id = Some(profile_id);
        if let Err(err) = save_saved_servers(&self.saved_servers) {
            self.last_error = Some(format!("Failed to save server profile: {err}"));
        }
        self.show_server_connect = false;
        self.boot(cx);
        cx.notify();
    }

    pub fn complete_remote_pairing(
        &mut self,
        server_name: String,
        api_url: String,
        api_secret: String,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut next = self.saved_servers.clone();
        let profile = next.upsert_remote(server_name, api_url);
        self.secret_store
            .save_secret(&profile.id, &api_secret)
            .map_err(|err| format!("Failed to store credential in OS keychain: {err}"))?;
        save_saved_servers(&next)
            .map_err(|err| format!("Failed to save server profile: {err}"))?;

        self.reset_server_session_state();
        self.saved_servers = next;
        self.show_server_connect = false;
        self.boot(cx);
        cx.notify();
        Ok(())
    }

    pub fn remove_server_profile(&mut self, profile_id: &str, cx: &mut Context<Self>) {
        let was_active = self.saved_servers.active_profile_id.as_deref() == Some(profile_id);
        if !self.saved_servers.remove(profile_id) {
            return;
        }
        let _ = self.secret_store.delete_secret(profile_id);
        if let Err(err) = save_saved_servers(&self.saved_servers) {
            self.last_error = Some(format!("Failed to update saved servers: {err}"));
        }
        if was_active {
            self.reset_server_session_state();
            self.boot(cx);
        }
        cx.notify();
    }

    fn reset_server_session_state(&mut self) {
        self.stop_feed();
        if let Ok(mut guard) = self.backend.lock()
            && let Some(mut child) = guard.take()
        {
            child.stop();
        }
        self.connection_generation = self.connection_generation.wrapping_add(1);
        self.api = None;
        self.health = None;
        self.conversations.clear();
        self.active_conversation_id = ConversationSelection::DESKTOP_DEFAULT_ID.to_owned();
        self.active_bot_id = Some("main".to_owned());
        self.agents.clear();
        self.spaces.clear();
        self.space_catalog.clear();
        self.subscriptions.clear();
        self.capabilities = None;
        self.messages.clear();
        self.team_activity.clear();
        self.direct_bot_messages.clear();
        self.conversation_state = None;
        self.feed_connected = false;
        self.feed_error = None;
        self.last_error = None;
        self.bot_tasks.clear();
        self.attention_items.clear();
        self.work_loaded = false;
        self.work_error = None;
        self.board_task_id = None;
        self.brain = Default::default();
        self.space_pages = Default::default();
        self.telegram_status.clear();
        self.provider_profiles.clear();
        self.provider_models.clear();
        self.failed_provider_models.clear();
        self.setup_saving = None;
    }

    pub fn clear_last_error(&mut self, cx: &mut Context<Self>) {
        if self.last_error.take().is_some() {
            cx.notify();
        }
    }

    pub fn navigate(&mut self, section: NavSection, cx: &mut Context<Self>) {
        // Spaces on the rail shows the catalog, leaving any open Space page.
        let left_open_space =
            section == NavSection::Spaces && self.space_pages.active.take().is_some();
        if self.active_section != section {
            // The drawer belongs to the visit: leaving the Board closes it.
            if self.active_section == NavSection::Board {
                self.board_task_id = None;
            }
            self.active_section = section;
            self.persist_dev_state();
            self.refresh_for_section(section, cx);
            cx.notify();
        } else if left_open_space {
            self.refresh_spaces(cx);
            cx.notify();
        }
    }

    fn refresh_for_section(&mut self, section: NavSection, cx: &mut Context<Self>) {
        match section {
            NavSection::Chat => {
                self.refresh_agents(cx);
                self.refresh_conversations(cx);
                self.refresh_work(cx);
                self.refresh_setup_catalog(cx);
            }
            NavSection::Board => {
                self.refresh_work(cx);
            }
            NavSection::Spaces => {
                self.refresh_spaces(cx);
            }
            NavSection::Settings => {
                self.refresh_usage(cx);
                self.refresh_setup_catalog(cx);
            }
            NavSection::Brain | NavSection::Channels => {}
        }
    }

    /// Shows the Board with `task_id`'s drawer open (`None` closes it).
    pub fn open_board_task(&mut self, task_id: Option<String>, cx: &mut Context<Self>) {
        self.navigate(NavSection::Board, cx);
        self.board_task_id = task_id;
        cx.notify();
    }

    pub fn navigate_settings(&mut self, section: SettingsSectionKind, cx: &mut Context<Self>) {
        let section_changed = self.active_settings_section != section;
        self.active_settings_section = section;
        if self.active_section != NavSection::Settings {
            self.navigate(NavSection::Settings, cx);
        } else if section_changed {
            self.persist_dev_state();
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

    pub fn set_developer_mode(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.developer_mode != on {
            self.developer_mode = on;
            self.persist_dev_state();
            cx.notify();
        }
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
                self.refresh_direct_bot_messages(bot_id, cx);
            } else {
                self.refresh_team_activity(cx);
            }
            self.refresh_telegram(cx);
            cx.notify();
        }
    }

    pub fn is_using_credits(&self) -> bool {
        self.subscriptions
            .iter()
            .any(SubscriptionMetrics::is_using_credits)
    }

    fn active_peer_bot_id(&self) -> Option<String> {
        self.active_bot_id
            .as_deref()
            .filter(|id| *id != "main")
            .map(str::to_owned)
    }

    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.refresh_conversations(cx);
        self.refresh_agents(cx);
        self.refresh_team_activity(cx);
        if let Some(bot_id) = self.active_peer_bot_id() {
            self.refresh_direct_bot_messages(bot_id, cx);
        }
        self.refresh_spaces(cx);
        self.refresh_usage(cx);
        self.refresh_capabilities(cx);
        self.refresh_work(cx);
        self.refresh_telegram(cx);
        self.refresh_setup_catalog(cx);
    }

    /// Loads provider profiles and each one's model catalog; failed catalog fetches are
    /// recorded so the picker shows an error state rather than spinning on "Loading models…".
    pub fn refresh_setup_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move {
                let profiles = api.list_profiles().await?;
                let mut models = HashMap::new();
                let mut failed = HashSet::new();
                for profile in &profiles {
                    match api.list_provider_models(&profile.id).await {
                        Ok(list) => {
                            models.insert(profile.id.clone(), list);
                        }
                        Err(_) => {
                            failed.insert(profile.id.clone());
                        }
                    }
                }
                Ok::<_, crate::client::ApiError>((profiles, models, failed))
            },
            |state, result, _| {
                if let Ok((profiles, models, failed)) = result {
                    state.provider_profiles = profiles;
                    state.provider_models = models;
                    state.failed_provider_models = failed;
                }
            },
        );
    }

    /// Saves a bot's model or effort (inspector Setup), then reloads the bots.
    pub fn update_bot_setup(&mut self, patch: AgentSetupPatch, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if self.setup_saving.is_some() {
            return;
        }
        self.setup_saving = Some(patch.name.clone());
        if let Some(agent) = self.agents.iter_mut().find(|a| a.id == patch.name) {
            patch.apply_to(agent);
        }
        cx.notify();
        self.spawn_tokio(
            cx,
            async move { api.update_agent_setup(&patch).await },
            |state, result, cx| {
                state.setup_saving = None;
                if let Err(err) = result {
                    state.last_error = Some(err.message);
                }
                state.refresh_agents(cx);
            },
        );
    }

    /// Loads board tasks and attention items for the inspector's Work list.
    pub fn refresh_work(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move {
                let tasks = api.list_tasks().await?;
                // Attention only feeds Dino's list; a missing route leaves it empty.
                let attention = api.get_attention().await.map(|a| a.items).unwrap_or_default();
                Ok::<_, crate::client::ApiError>((tasks.items, attention))
            },
            |state, result, _| {
                state.work_loaded = true;
                match result {
                    Ok((tasks, attention)) => {
                        state.bot_tasks = tasks;
                        state.attention_items = attention;
                        state.work_error = None;
                        // The drawer closes once its task is gone from the board.
                        if board_open_task(&state.bot_tasks, state.board_task_id.as_deref()).is_none() {
                            state.board_task_id = None;
                        }
                    }
                    Err(err) => state.work_error = Some(err.message),
                }
            },
        );
    }

    /// Loads the active bot's Telegram status; a failure keeps the last known one.
    pub fn refresh_telegram(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let bot_id = self.active_bot_id.clone().unwrap_or_else(|| "main".to_owned());
        self.spawn_tokio(
            cx,
            {
                let bot_id = bot_id.clone();
                async move { api.get_agent_telegram(&bot_id).await }
            },
            // One failed read keeps the last known status instead of falling back to "Connect".
            move |state, result, _| {
                if let Ok(status) = result {
                    state.telegram_status.insert(bot_id, status);
                }
            },
        );
    }

    /// Re-polls the inspector data every [`INSPECTOR_REFRESH`] while the server is ready.
    fn start_inspector_refresh(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.inspector_refresh_started, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(INSPECTOR_REFRESH).await;
                let alive = this.update(cx, |state, cx| {
                    if state.server_status.is_ready() && state.active_section == NavSection::Chat {
                        state.refresh_agents(cx);
                        state.refresh_work(cx);
                        state.refresh_telegram(cx);
                        state.refresh_team_activity(cx);
                        if let Some(bot_id) = state.active_peer_bot_id() {
                            state.refresh_direct_bot_messages(bot_id, cx);
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Re-polls board tasks every [`BOARD_REFRESH`] while the Board is the open page.
    fn start_board_refresh(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.board_refresh_started, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BOARD_REFRESH).await;
                let alive = this.update(cx, |state, cx| {
                    if state.server_status.is_ready() && state.active_section == NavSection::Board {
                        state.refresh_work(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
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
                    if state.conversations.is_empty() {
                        state.last_error = Some(err.message);
                    }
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
            async move {
                let mut agents = api.list_agents().await?.items;
                // `/api/agents` lists the peer bots; Dino comes from `/api/agents/main`
                // (web `agentsApi.getMain`), and views find it by id `main` here.
                if !agents.iter().any(|a| a.id == "main")
                    && let Ok(main) = api.get_main_agent().await
                {
                    agents.insert(0, main);
                }
                Ok::<_, crate::client::ApiError>(agents)
            },
            |state, result, _| match result {
                Ok(agents) => state.agents = agents,
                Err(err) => {
                    if state.agents.is_empty() {
                        state.last_error = Some(err.message);
                    }
                }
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
                    state.space_pages.spaces_loaded = true;
                }
                Err(err) => {
                    if state.spaces.is_empty() {
                        state.last_error = Some(err.message);
                    }
                }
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
        if let Some(bot_id) = self.active_peer_bot_id() {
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

    pub fn resolve_input_request(
        &mut self,
        request_id: String,
        values: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let feed = self.feed.clone();
        self.spawn_tokio(
            cx,
            async move {
                let res = api.answer_chat_input(&request_id, values).await?;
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

    pub fn open_external_url(&mut self, url: &str) {
        if let Err(err) = open::that(url) {
            self.last_error = Some(format!("Failed to open URL: {err}"));
        }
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
                        state.refresh_agents(cx);
                        state.refresh_work(cx);
                        state.refresh_conversations(cx);
                        state.refresh_team_activity(cx);
                        if let Some(bot_id) = state.active_peer_bot_id() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ChatRole, ConversationRun};

    fn test_message(id: &str, role: ChatRole, content: &str) -> ChatMessage {
        ChatMessage {
            id: id.to_owned(),
            role,
            content: content.to_owned(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            created_at: None,
            trace_id: None,
        }
    }

    fn test_run(id: &str, state: &str) -> ConversationRun {
        ConversationRun {
            id: id.to_owned(),
            state: state.to_owned(),
            error: None,
            title: None,
            active_tool: None,
            provider: None,
            model: None,
            conversation_id: None,
            abort_requested: None,
            trace_id: None,
        }
    }

    #[test]
    fn feed_snapshot_marks_refresh_on_new_message_or_run_transition_only() {
        let mut state = AppState::new_idle();
        let conv_id = state.active_conversation_id.clone();

        let initial = FeedSnapshot {
            conversation_id: conv_id.clone(),
            messages: vec![test_message("m1", ChatRole::User, "rename bots")],
            state: Some(ConversationState {
                active_run: Some(test_run("r1", "running")),
                pending_input_requests: Vec::new(),
                latest_metrics: None,
                epoch_id: None,
            }),
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        assert!(state.apply_feed_snapshot(initial.clone()));
        assert!(!state.apply_feed_snapshot(initial));

        let completed = FeedSnapshot {
            conversation_id: conv_id,
            messages: vec![
                test_message("m1", ChatRole::User, "rename bots"),
                test_message("m2", ChatRole::Assistant, "done"),
            ],
            state: Some(ConversationState {
                active_run: Some(test_run("r1", "completed")),
                pending_input_requests: Vec::new(),
                latest_metrics: None,
                epoch_id: None,
            }),
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        assert!(state.apply_feed_snapshot(completed.clone()));
        assert!(!state.apply_feed_snapshot(completed.clone()));

        // Run-only transition with the same message count triggers refresh.
        let next_run = FeedSnapshot {
            conversation_id: completed.conversation_id.clone(),
            messages: completed.messages.clone(),
            state: Some(ConversationState {
                active_run: Some(test_run("r2", "running")),
                pending_input_requests: Vec::new(),
                latest_metrics: None,
                epoch_id: None,
            }),
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        assert!(state.apply_feed_snapshot(next_run));

        // Snapshot for a different conversation is ignored without overwriting messages.
        let other_conv = FeedSnapshot {
            conversation_id: "other-conv".to_owned(),
            messages: Vec::new(),
            state: None,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        assert!(!state.apply_feed_snapshot(other_conv));
        assert_eq!(state.messages.len(), 2);
    }

    #[test]
    fn active_peer_bot_id_skips_main_and_none() {
        let mut state = AppState::new_idle();
        assert_eq!(state.active_peer_bot_id(), None);

        state.active_bot_id = None;
        assert_eq!(state.active_peer_bot_id(), None);

        state.active_bot_id = Some("main".to_owned());
        assert_eq!(state.active_peer_bot_id(), None);

        state.active_bot_id = Some("researcher".to_owned());
        assert_eq!(state.active_peer_bot_id().as_deref(), Some("researcher"));
    }
}
