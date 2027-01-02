use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use gpui::Context;

use super::connect::PendingConnect;
use super::dev;
use super::types::{
    ActiveServerInfo, INSPECTOR_REFRESH, NavSection, OptimisticDirectMessage, OptimisticMessage,
    PERIODIC_REFRESH, ServerIdentity, ServerStatus, SettingsSectionKind,
};
use crate::client::profiles::load_saved_servers;
use crate::client::{
    ApiClient, BackendProcess, ConversationFeed, LiveStreamDraft, SavedServers, SecretStore,
    ServerKind, default_secret_store,
};
use crate::models::{
    AgentSummary, AvailableModel, ChatMessage, ConversationSelection, ConversationState,
    ConversationSummary, HealthResponse, ProviderProfileSummary, SystemCapabilitiesResponse,
    TeamMessage,
};
use crate::shell::tray::Watch;
use crate::theme::AppearancePreference;

/// Shared GPUI application state entity bridging a Tokio runtime to GPUI views.
pub struct AppState {
    pub(super) runtime: Arc<tokio::runtime::Runtime>,
    pub(super) backend: Option<BackendProcess>,
    pub(super) composer_session: Option<crate::client::cache::composer::ComposerDraftSession>,
    pub(super) feed: Option<Arc<ConversationFeed>>,
    pub(super) peer_feed: Option<Arc<ConversationFeed>>,
    pub(super) peer_conversation_state: Option<ConversationState>,
    pub(super) peer_feed_generation: u64,

    pub active_section: NavSection,
    pub active_settings_section: SettingsSectionKind,
    /// The page Settings' "Back to app" returns to: the one shown before Settings opened.
    pub settings_return: NavSection,
    pub appearance: AppearancePreference,
    pub operator_avatar_path: Option<std::path::PathBuf>,
    pub operator_avatar_error: Option<String>,
    /// Developer mode: shows debugging and tuning tools; off by default, kept like the theme.
    pub developer_mode: bool,
    pub saved_servers: SavedServers,
    pub active_server: Option<ActiveServerInfo>,
    /// Chat messages whose attachments are still going up to a server elsewhere.
    pub sending_files: usize,
    pub attachments_queued: bool,
    pub(super) attachments_revision: u64,
    pub(super) staging_drafts: HashSet<String>,
    pub(super) delivery_running: bool,
    pub(super) delivery_timer_pending: bool,
    pub(super) delivery_requested: bool,
    pub local_binary_available: bool,
    pub local_data_folder: Option<std::path::PathBuf>,
    #[cfg(target_os = "macos")]
    pub local_discovered: Option<String>,
    #[cfg(target_os = "macos")]
    pub(super) local_poll_active: bool,
    #[cfg(target_os = "macos")]
    pub(super) local_poll_revision: u64,
    #[cfg(target_os = "macos")]
    pub local_connecting: bool,
    pub show_server_connect: bool,
    /// What the connect dialog is connecting to right now (`state/connect.rs`).
    pub(crate) pending_connect: Option<PendingConnect>,
    /// The saved server whose last connect from the dialog failed, and why.
    pub(crate) connect_error: Option<(String, String)>,
    pub(super) connect_attempt: u64,
    /// The operator picked a saved server in this run (pairing, Switch server), so a
    /// `RUSHDINO_URL` the app was started with no longer decides where it connects.
    pub(super) env_server_released: bool,
    pub(super) secret_store: Arc<dyn SecretStore>,
    pub server_status: ServerStatus,
    pub health: Option<HealthResponse>,
    pub api: Option<Arc<ApiClient>>,
    /// Update status, latest releases and the footer popover (`state/updates.rs`).
    pub updates: crate::runtime::updates::UpdatesState,

    /// The menu bar shows what the bots do, so they and their tasks are read on every page and
    /// while the window is closed.
    pub(crate) menu_bar: Watch,

    pub conversations: Vec<ConversationSummary>,
    pub active_conversation_id: String,
    pub active_bot_id: Option<String>,
    pub agents: Vec<AgentSummary>,
    pub(crate) board: crate::views::tasks::TaskFeed,
    /// The bot list has had its first answer from this server; until then the roster and the
    /// chat's header and inspector show skeletons.
    pub agents_loaded: bool,
    /// Local Space metadata and folder tree (`views::spaces` loads it).
    pub spaces: crate::models::spaces::SpacesData,
    /// Space was asked for off its own page (@ in the chat box);
    /// loads once per connection (see [`AppState::ensure_spaces`]).
    pub(crate) spaces_requested: bool,
    pub capabilities: Option<SystemCapabilitiesResponse>,

    pub messages: Arc<Vec<ChatMessage>>,
    /// The open Home chat's history has had its first answer, so an empty list is an empty
    /// chat and not one still loading.
    pub messages_loaded: bool,
    pub(super) pending_optimistic_messages: Vec<OptimisticMessage>,
    pub has_older_messages: bool,
    pub loading_older_messages: bool,
    pub direct_bot_messages: Vec<TeamMessage>,
    pub(super) pending_optimistic_direct_messages: Vec<OptimisticDirectMessage>,
    /// The bot whose direct chat (`direct_bot_messages`) has had its first answer.
    pub direct_messages_loaded_for: Option<String>,
    pub peer_direct_previews: HashMap<String, TeamMessage>,
    pub conversation_state: Option<ConversationState>,
    pub live_draft: Option<LiveStreamDraft>,
    pub(super) main_status_reveal_at: Option<std::time::Instant>,
    pub messages_version: u64,
    pub agents_version: u64,
    pub activity_version: u64,
    pub direct_messages_version: u64,
    pub conv_state_version: u64,
    pub live_draft_version: u64,
    pub feed_connected: bool,
    pub feed_error: Option<String>,
    pub last_error: Option<String>,
    /// Whether the app sidebar shows (every page but an open file's), for this session only.
    pub sidebar: crate::shell::SidebarState,
    /// The Brain page's data (`views::brain` loads it).
    pub brain: crate::models::brain::BrainData,
    pub plugins: crate::models::plugins::PluginsData,
    /// The file Space shows as a page now, if one is open.
    pub file_page: Option<crate::views::file_page::FilePlace>,
    /// Live handle to the open `FilePage` view, used for local watcher reloads, renames, and deletes.
    pub(crate) open_file_page: Option<gpui::WeakEntity<crate::views::file_page::FilePage>>,
    /// What was asked of Space's page; the page takes it.
    pub file_request: Option<crate::views::file_page::FileRequest>,
    /// Built-in Browser global surface state (persists tabs across page switches).
    pub browser_open: bool,
    pub browser_expanded: bool,
    pub browser_width_ratio: f32,
    pub browser_pending_url: Option<String>,
    /// A development build was told to show this server's data although the server is behind
    /// the app ("Connect anyway"); it lasts while this app runs.
    pub(crate) server_gate_waived: Option<ServerIdentity>,
    /// Provider profiles and their model catalogs for the inspector's Setup selects.
    pub provider_profiles: Vec<ProviderProfileSummary>,
    pub provider_models: HashMap<String, Vec<AvailableModel>>,
    pub failed_provider_models: HashSet<String>,
    /// Incremented on every server connection change so views never rely on pointer addresses.
    pub connection_generation: u64,
    /// Bot whose Setup change is in flight (its selects are locked meanwhile).
    pub setup_saving: Option<String>,
    /// Bot whose avatar save is in flight; picker controls stay locked until it completes.
    pub avatar_saving: Option<String>,
    pub avatar_error: Option<(String, String)>,
    pub(super) roster_edit_generation: u64,
    pub(super) setup_catalog_loading: bool,
    pub(super) setup_catalog_loaded_at: Option<std::time::Instant>,
    pub(super) last_feed_metadata_refresh: Option<std::time::Instant>,
    pub(super) pending_metadata_debounce: bool,
    pub(super) feed_generation: u64,
    pub(super) inspector_refresh_started: bool,
    pub(super) periodic_refresh_started: bool,
    pub(crate) space_events_task: Option<gpui::Task<()>>,
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl AppState {
    /// Whether the server runs on another machine, where this computer's file paths mean
    /// nothing: files go up and come back instead.
    pub fn server_is_remote(&self) -> bool {
        self.active_server
            .as_ref()
            .is_some_and(|server| server.kind == ServerKind::Remote)
    }

    pub(crate) fn server_identity(&self) -> Option<ServerIdentity> {
        self.active_server.as_ref().map(ActiveServerInfo::identity)
    }

    pub(crate) fn chat_draft_scope(&self) -> Option<String> {
        self.composer_session.as_ref()?;
        Some(self.server_identity()?.chat_draft_scope(
            &self.active_conversation_id,
            self.active_peer_bot_id().as_deref(),
        ))
    }

    /// Drive the real chat attachment path from an isolated native fixture.
    #[cfg(feature = "visual-snapshot")]
    pub fn fixture_chat_draft_scope(&self) -> Option<String> {
        self.chat_draft_scope()
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut state = Self::new_idle();
        if let Some(saved) = dev::load() {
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
        state.operator_avatar_path = crate::theme::avatar::load_operator_avatar_path();
        cx.set_global(crate::theme::avatar::OperatorAvatarGlobal(
            state.operator_avatar_path.clone(),
        ));
        state.sync_roster_agents_global(cx);
        state.saved_servers = load_saved_servers();
        #[cfg(not(target_os = "macos"))]
        {
            state.local_binary_available = BackendProcess::resolve_server_binary().is_ok();
        }
        state.boot(cx);
        state.start_updates(cx);
        match crate::client::cache::composer::ComposerDraftStore::default().open_session() {
            Ok(session) => state.composer_session = Some(session),
            Err(err) => {
                log::error!("Could not open editable drafts: {err:#}");
                state.last_error = Some(format!("Can't save unsent drafts on this device: {err}"));
            }
        }
        state
    }

    pub(super) fn persist_dev_state(&self) {
        let active_section = self.active_section;
        let active_settings_section = self.active_settings_section;
        let appearance = self.appearance;
        let developer_mode = self.developer_mode;
        let active_bot_id = self.active_bot_id.clone();
        let active_conversation_id = Some(self.active_conversation_id.clone());

        dev::update(|saved| {
            saved.active_section = active_section;
            saved.active_settings_section = active_settings_section;
            saved.appearance = appearance;
            saved.developer_mode = developer_mode;
            saved.active_bot_id = active_bot_id;
            saved.active_conversation_id = active_conversation_id;
        });
    }

    pub fn new_idle() -> Self {
        #[cfg(test)]
        let runtime = {
            static TEST_RUNTIME: std::sync::LazyLock<Arc<tokio::runtime::Runtime>> =
                std::sync::LazyLock::new(|| {
                    Arc::new(
                        tokio::runtime::Builder::new_multi_thread()
                            .worker_threads(2)
                            .enable_all()
                            .thread_name("rushdino-test-tokio")
                            .build()
                            .expect("failed to construct shared test Tokio runtime"),
                    )
                });
            Arc::clone(&TEST_RUNTIME)
        };
        #[cfg(not(test))]
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .thread_name("rushdino-tokio")
                .build()
                .expect("failed to construct Tokio runtime"),
        );

        Self {
            runtime,
            backend: None,
            composer_session: None,
            feed: None,
            peer_feed: None,
            peer_conversation_state: None,
            peer_feed_generation: 0,
            active_section: NavSection::Chat,
            active_settings_section: SettingsSectionKind::Providers,
            settings_return: NavSection::Chat,
            appearance: AppearancePreference::System,
            operator_avatar_path: None,
            operator_avatar_error: None,
            developer_mode: false,
            saved_servers: SavedServers::default(),
            active_server: None,
            sending_files: 0,
            attachments_queued: false,
            attachments_revision: 0,
            staging_drafts: HashSet::new(),
            delivery_running: false,
            delivery_timer_pending: false,
            delivery_requested: false,
            local_binary_available: false,
            local_data_folder: None,
            #[cfg(target_os = "macos")]
            local_discovered: None,
            #[cfg(target_os = "macos")]
            local_poll_active: false,
            #[cfg(target_os = "macos")]
            local_poll_revision: 0,
            #[cfg(target_os = "macos")]
            local_connecting: false,
            show_server_connect: false,
            pending_connect: None,
            connect_error: None,
            connect_attempt: 0,
            env_server_released: false,
            secret_store: default_secret_store(),
            server_status: ServerStatus::Starting,
            health: None,
            updates: Default::default(),
            menu_bar: Default::default(),
            api: None,
            conversations: Vec::new(),
            active_conversation_id: ConversationSelection::DESKTOP_DEFAULT_ID.to_owned(),
            active_bot_id: Some("main".to_owned()),
            agents: Vec::new(),
            board: Default::default(),
            agents_loaded: false,
            spaces: Default::default(),
            spaces_requested: false,
            capabilities: None,
            messages: Arc::new(Vec::new()),
            messages_loaded: false,
            pending_optimistic_messages: Vec::new(),
            has_older_messages: false,
            loading_older_messages: false,
            direct_bot_messages: Vec::new(),
            pending_optimistic_direct_messages: Vec::new(),
            direct_messages_loaded_for: None,
            peer_direct_previews: HashMap::new(),
            conversation_state: None,
            live_draft: None,
            main_status_reveal_at: None,
            messages_version: 0,
            agents_version: 0,
            activity_version: 0,
            direct_messages_version: 0,
            conv_state_version: 0,
            live_draft_version: 0,
            feed_connected: false,
            feed_error: None,
            last_error: None,
            sidebar: Default::default(),
            brain: Default::default(),
            plugins: Default::default(),
            file_page: None,
            open_file_page: None,
            file_request: None,
            browser_open: false,
            browser_expanded: false,
            browser_width_ratio: 0.5,
            browser_pending_url: None,
            server_gate_waived: None,
            provider_profiles: Vec::new(),
            provider_models: HashMap::new(),
            failed_provider_models: HashSet::new(),
            connection_generation: 0,
            setup_saving: None,
            avatar_saving: None,
            avatar_error: None,
            roster_edit_generation: 0,
            setup_catalog_loading: false,
            setup_catalog_loaded_at: None,
            last_feed_metadata_refresh: None,
            pending_metadata_debounce: false,
            feed_generation: 0,
            inspector_refresh_started: false,
            periodic_refresh_started: false,
            space_events_task: None,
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

    pub fn clear_last_error(&mut self, cx: &mut Context<Self>) {
        if self.last_error.take().is_some() {
            cx.notify();
        }
    }

    /// The connected server can't chat yet: no subscription or signed-in coding CLI. A fresh
    /// install starts here, so the chat box gives way to a link to Settings › Providers.
    pub fn needs_model_provider(&self) -> bool {
        self.server_status.is_ready()
            && self
                .health
                .as_ref()
                .is_some_and(|health| health.connection_required == Some(true))
    }

    pub fn open_external_url(&mut self, url: &str) {
        if let Err(err) = open::that(url) {
            self.last_error = Some(format!("Failed to open URL: {err}"));
        }
    }

    pub fn shutdown(&mut self) {
        if let Some(session) = self.composer_session.take() {
            crate::client::cache::staging::finish_before_quit();
            if let Err(err) = session.end_session() {
                log::warn!("Could not clean up unused draft files: {err}");
            }
        }
        self.stop_feed();
        self.space_events_task = None;
        if let Some(old_api) = self.api.take() {
            old_api.stop_local_work(crate::models::spaces::FolderSpace::PERSONAL_ID);
        }
        dev::flush();
        if let Some(mut child) = self.backend.take() {
            child.stop();
        }
        if self.server_status.is_ready() {
            self.server_status = ServerStatus::Stopped;
        }
    }

    /// Reads `/healthz` again, so a sign-in made since connecting shows without a reconnect.
    pub fn refresh_health(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let conn_gen = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.health().await },
            move |state, result, cx| {
                let Ok(health) = result else {
                    return;
                };
                if state.connection_generation != conn_gen || !state.server_status.is_ready() {
                    return;
                }
                if state.health.as_ref() != Some(&health) {
                    state.health = Some(health.clone());
                    state.server_status = ServerStatus::Ready(health);
                    cx.notify();
                }
            },
        );
    }

    pub fn refresh_capabilities(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let conn_gen = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.get_capabilities().await },
            move |state, result, _| {
                if state.connection_generation != conn_gen {
                    return;
                }
                if let Ok(caps) = result {
                    if let Some(identity) = state.server_identity() {
                        let cached = caps.clone();
                        let rt = state.runtime().clone();
                        crate::client::cache::app::update_workspace(&identity, rt.handle(), |ws| {
                            ws.capabilities = Some(cached);
                        });
                    }
                    state.capabilities = Some(caps);
                }
            },
        );
    }

    pub fn refresh_all(&mut self, cx: &mut Context<Self>) {
        self.load_plugins(cx);
        self.refresh_tasks(cx);
        self.refresh_conversations(cx);
        self.refresh_agents(cx);
        if let Some(bot_id) = self.active_peer_bot_id() {
            self.refresh_direct_bot_messages(bot_id, cx);
        }
        self.refresh_spaces(cx);
        self.refresh_capabilities(cx);
        self.refresh_setup_catalog(cx);
    }

    /// Re-polls chat roster and active direct-message data every [`INSPECTOR_REFRESH`] while ready.
    pub(super) fn start_inspector_refresh(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.inspector_refresh_started, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(INSPECTOR_REFRESH).await;
                let alive = this.update(cx, |state, cx| {
                    if state.server_status.is_ready() && state.active_section == NavSection::Chat {
                        state.refresh_agents(cx);
                        if let Some(bot_id) = state.active_peer_bot_id() {
                            state.refresh_direct_bot_messages(bot_id, cx);
                        }
                    } else if state.server_status.is_ready() && state.menu_bar == Watch::Icon {
                        state.refresh_agents(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Refresh the menu bar, Spaces, tasks and provider health as needed.
    pub(super) fn start_periodic_refresh(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.periodic_refresh_started, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PERIODIC_REFRESH).await;
                let alive = this.update(cx, |state, cx| {
                    let panel_open = state.menu_bar == Watch::Panel;
                    if state.server_status.is_ready() && panel_open {
                        state.refresh_agents(cx);
                    }
                    if state.server_status.is_ready() && state.active_section == NavSection::Spaces
                    {
                        // Files bots made or renamed show without leaving the page.
                        if let Some(id) = state.spaces.current_folder().map(|s| s.id.clone()) {
                            state.load_space_tree(&id, cx);
                        }
                    }
                    if state.server_status.is_ready() {
                        state.refresh_tasks(cx);
                    }
                    if state.needs_model_provider() {
                        // The chat box comes back once a sign-in lets the server chat.
                        state.refresh_health(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }
}
