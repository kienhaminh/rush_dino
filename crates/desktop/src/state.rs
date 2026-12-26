use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use gpui::{Context, Window};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::keychain::SECRET_STORE_LABEL;
use crate::client::profiles::{is_loopback_url, load_saved_servers, save_saved_servers};
use crate::client::{
    ApiClient, BackendProcess, ConversationFeed, Credential, FeedSnapshot, LiveStreamDraft,
    SavedServers, SecretStore, ServerKind, default_secret_store, pairing,
};
use crate::dev_state;
use crate::menu_bar::Watch;
use crate::models::{
    AgentSetupPatch, AgentSummary, AttentionItem, AvailableModel, BotTask, BotTaskNote,
    BotTelegramStatus, ChatMessage, ChatSteering, ConversationRun, ConversationSelection,
    ConversationState, ConversationSummary, HealthResponse, ProviderProfileSummary,
    SubscriptionMetrics, SystemCapabilitiesResponse, TeamMessage, UpdateBotTaskPatch,
    board_open_task,
};
use crate::theme::{AppearancePreference, apply_appearance};
use crate::views::chat::{is_human, is_visible_peer_chat_item, legacy_operator_board_wake_ids};
use crate::views::composer::ComposerMessage;

#[path = "state_connect.rs"]
mod connect;
pub(crate) use connect::PendingConnect;
#[path = "state_moves.rs"]
mod moves;
pub use moves::{OpenedServer, TransferEndpoint, TransferServer};
#[cfg(test)]
#[path = "state_guide_tests.rs"]
mod guide_tests;
#[path = "state_needs_you.rs"]
mod needs_you;
#[path = "state_updates.rs"]
mod update_actions;
pub(crate) use needs_you::{NeedsYouKind, needs_you_kind};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSectionKind {
    /// The models the bots think with and the services they call with a key.
    #[default]
    #[serde(alias = "models")]
    Providers,
    /// Ready-made connectors (Gmail, GitHub…) the bots can use, and signing in to them.
    Connectors,
    /// Connectors → MCP servers. Keep the saved section key so restoring opens the right tab.
    McpServers,
    /// What the bots used: cost, tokens, runs (once "Metrics").
    #[serde(alias = "metrics")]
    Usage,
    /// The server this desktop talks to, its updates, and the computers it lets in (once
    /// "General" and "Devices").
    #[serde(alias = "general", alias = "security", alias = "devices")]
    Server,
    /// This desktop app: appearance, its version, Developer mode.
    App,
    /// Runs and grants within the sandbox.
    Sandbox,
    /// Heartbeat scheduling, deterministic self-healing watchdog, goals, and Board follow-ups.
    Background,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavSection {
    #[default]
    #[serde(alias = "team")]
    Chat,
    Brain,
    Groups,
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
            Self::Groups => "Groups",
            Self::Board => "Board",
            Self::Channels => "Channels",
            Self::Spaces => "My Space",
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

/// Non-secret identity of the selected server, stable across client reconnects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ServerIdentity {
    profile_id: Option<String>,
    kind: ServerKind,
    endpoint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnectionChange {
    None,
    ReconnectedSameServer,
    SwitchedServer,
}

pub(crate) fn classify_connection_change(
    prev_gen: u64,
    next_gen: u64,
    prev_identity: Option<&ServerIdentity>,
    next_identity: Option<&ServerIdentity>,
) -> ConnectionChange {
    if prev_identity != next_identity {
        ConnectionChange::SwitchedServer
    } else if next_gen != prev_gen {
        ConnectionChange::ReconnectedSameServer
    } else {
        ConnectionChange::None
    }
}

impl ServerIdentity {
    fn chat_draft_scope(&self, conversation: &str, peer: Option<&str>) -> String {
        let (kind, id) = peer.map_or(("conversation", conversation), |id| ("peer", id));
        serde_json::to_string(&(self, kind, id)).expect("chat identity serializes")
    }

    pub(crate) fn file_draft_scope(&self, space: &str, path: &str) -> String {
        serde_json::to_string(&(self, "space-file", space, path)).expect("file identity serializes")
    }
    pub(crate) fn draft_scope_for_target(
        &self,
        target: &crate::client::source_drafts::DraftTarget,
    ) -> String {
        use crate::client::source_drafts::DraftTarget;
        match target {
            DraftTarget::Chat {
                conversation, peer, ..
            } => self.chat_draft_scope(conversation, peer.as_deref()),
            DraftTarget::Space { space_id, path, .. } => self.file_draft_scope(space_id, path),
        }
    }
}

impl ActiveServerInfo {
    fn identity(&self) -> ServerIdentity {
        ServerIdentity {
            profile_id: self.profile_id.clone(),
            kind: self.kind,
            endpoint: if self.kind == ServerKind::Local && !self.from_env {
                None
            } else {
                self.api_url.clone()
            },
        }
    }
}

/// Pairing and automatic retries already have the credential for this profile.
fn profile_credential(
    profile_id: &str,
    known: Option<(String, Credential)>,
    store: &dyn SecretStore,
) -> Result<Credential, String> {
    if let Some((id, credential)) = known
        && id == profile_id
    {
        return Ok(credential);
    }
    let stored = store.load_secret(profile_id)
        .map_err(|err| format!("Could not read credential from {SECRET_STORE_LABEL}: {err}"))?
        .ok_or_else(|| format!("No saved key for this server in {SECRET_STORE_LABEL}. Open Switch server and paste a new connect code to pair this device again."))?;
    Credential::from_stored(&stored)
}

#[cfg(test)]
mod source_identity_tests {
    use super::*;

    #[test]
    fn retry_reuses_only_the_selected_profiles_credential() {
        use crate::client::keychain::FileSecretStore;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys.json");
        let store = FileSecretStore::new(path.clone(), None);
        store.save_secret("b", "bb").unwrap();
        let a = Credential::operator_hex("aa").unwrap();
        let for_a = || Some(("a".to_owned(), a.clone()));
        assert_eq!(
            profile_credential("b", for_a(), &store)
                .unwrap()
                .to_stored(),
            "bb"
        );
        std::fs::write(path, "unreadable as JSON").unwrap();
        for _ in 0..3 {
            assert_eq!(profile_credential("a", for_a(), &store).unwrap(), a);
        }
        assert!(profile_credential("a", None, &store).is_err());
    }

    #[test]
    fn saved_server_identity_survives_reconnect_but_rejects_another_server() {
        let mut server = ActiveServerInfo {
            profile_id: Some("server-a".into()),
            name: "Server".into(),
            kind: ServerKind::Remote,
            api_url: Some("https://one.example".into()),
            from_env: false,
        };
        let original = server.identity();
        server.name = "Renamed".into();
        assert_eq!(original, server.identity());
        server.profile_id = Some("server-b".into());
        assert_ne!(original, server.identity());
        server.profile_id = Some("server-a".into());
        server.api_url = Some("https://two.example".into());
        assert_ne!(original, server.identity());
        server.kind = ServerKind::Local;
        server.api_url = None;
        let local = server.identity();
        server.api_url = Some("http://127.0.0.1:1234".into());
        assert_eq!(local, server.identity());
    }
}

#[derive(Debug, Clone)]
struct OptimisticMessage {
    conversation_id: String,
    base_len: usize,
    message: ChatMessage,
}

struct OptimisticDirectMessage {
    bot_id: String,
    base_len: usize,
    message: TeamMessage,
}

pub(crate) struct OpenGroupChat(pub String);
impl gpui::EventEmitter<OpenGroupChat> for AppState {}

/// Shared GPUI application state entity bridging a Tokio runtime to GPUI views.
pub struct AppState {
    runtime: Arc<tokio::runtime::Runtime>,
    backend: Option<BackendProcess>,
    composer_session: Option<crate::client::composer_drafts::ComposerDraftSession>,
    feed: Option<Arc<ConversationFeed>>,
    peer_feed: Option<Arc<ConversationFeed>>,
    peer_conversation_state: Option<ConversationState>,
    peer_feed_generation: u64,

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
    attachments_revision: u64,
    staging_drafts: HashSet<String>,
    delivery_running: bool,
    delivery_timer_pending: bool,
    delivery_requested: bool,
    pub local_binary_available: bool,
    pub local_data_folder: Option<std::path::PathBuf>,
    #[cfg(target_os = "macos")]
    pub local_discovered: Option<String>,
    #[cfg(target_os = "macos")]
    local_poll_active: bool,
    #[cfg(target_os = "macos")]
    local_poll_revision: u64,
    #[cfg(target_os = "macos")]
    pub local_connecting: bool,
    pub show_server_connect: bool,
    /// What the connect dialog is connecting to right now (`state_connect.rs`).
    pub(crate) pending_connect: Option<PendingConnect>,
    /// The saved server whose last connect from the dialog failed, and why.
    pub(crate) connect_error: Option<(String, String)>,
    connect_attempt: u64,
    /// The operator picked a saved server in this run (pairing, Switch server), so a
    /// `RUSHDINO_URL` the app was started with no longer decides where it connects.
    env_server_released: bool,
    secret_store: Arc<dyn SecretStore>,
    pub server_status: ServerStatus,
    pub health: Option<HealthResponse>,
    pub api: Option<Arc<ApiClient>>,
    /// Update status, latest releases and the footer popover (`state_updates.rs`).
    pub updates: crate::updates::UpdatesState,

    /// Questions, approvals and paused runs waiting for the user across every chat
    /// (`state_needs_you.rs`), and whether their sheet is open.
    pub needs_you: Vec<crate::models::InputRequest>,
    pub needs_you_open: bool,
    needs_you_request: u64,
    /// Count of active background/routine/inbox runs polled from `/api/background/status`.
    pub active_background_runs: usize,
    /// Active child subagent runs polled from `/api/background/status`.
    pub active_subagents: Vec<crate::views::settings::background::ActiveBackgroundRunEntry>,
    /// When the turn each bot is on began, by the run's source (`agent:<bot>`).
    pub runs_since: std::collections::BTreeMap<String, String>,
    /// The menu bar shows what the bots do, so they and their tasks are read on every page and
    /// while the window is closed.
    pub(crate) menu_bar: Watch,

    pub conversations: Vec<ConversationSummary>,
    pub active_conversation_id: String,
    pub active_bot_id: Option<String>,
    pub agents: Vec<AgentSummary>,
    /// The bot list has had its first answer from this server; until then the roster and the
    /// chat's header and inspector show skeletons.
    pub agents_loaded: bool,
    /// Folder Spaces: the list, the open one, and each read Space's tree and
    /// presence (`views::spaces` loads it).
    pub spaces: crate::models::spaces::SpacesData,
    /// Spaces were asked for off their own page (@ in the chat box, a group's Space picker);
    /// they load once per connection (see [`AppState::ensure_spaces`]).
    pub(crate) spaces_requested: bool,
    pub subscriptions: Vec<SubscriptionMetrics>,
    usage_request: u64,
    pub capabilities: Option<SystemCapabilitiesResponse>,

    pub messages: Arc<Vec<ChatMessage>>,
    /// The open Home chat's history has had its first answer, so an empty list is an empty
    /// chat and not one still loading.
    pub messages_loaded: bool,
    pending_optimistic_messages: Vec<OptimisticMessage>,
    pub has_older_messages: bool,
    pub loading_older_messages: bool,
    pub team_activity: Vec<TeamMessage>,
    pub direct_bot_messages: Vec<TeamMessage>,
    pending_optimistic_direct_messages: Vec<OptimisticDirectMessage>,
    /// The bot whose direct chat (`direct_bot_messages`) has had its first answer.
    pub direct_messages_loaded_for: Option<String>,
    pub peer_direct_previews: HashMap<String, TeamMessage>,
    pub conversation_state: Option<ConversationState>,
    pub live_draft: Option<LiveStreamDraft>,
    pub messages_version: u64,
    pub agents_version: u64,
    pub activity_version: u64,
    pub direct_messages_version: u64,
    pub conv_state_version: u64,
    pub live_draft_version: u64,
    pub feed_connected: bool,
    pub feed_error: Option<String>,
    pub last_error: Option<String>,
    /// Board tasks and attention items behind the inspector's Work list.
    pub bot_tasks: Vec<BotTask>,
    pub purged_tasks: crate::models::PurgedStats,
    pub attention_items: Vec<AttentionItem>,
    /// Whether the first Work load finished (success or error).
    pub work_loaded: bool,
    // A slower refresh must not put a reassigned card back in the previous queue.
    work_generation: u64,
    pub work_error: Option<String>,
    /// GitHub status of the pull requests linked to tasks. A failed load keeps the last one.
    pub board_pulls: crate::models::TrackedPulls,
    /// Task whose Board dialog is open; the dialog reads it from `bot_tasks` each render.
    pub board_task_id: Option<String>,
    pub board_task_notes: HashMap<String, Vec<BotTaskNote>>,
    pub board_task_notes_loading: Option<String>,
    pub board_task_notes_error: Option<(String, String)>,
    pub(crate) board_task_busy: Option<String>,
    pub(crate) board_task_action_error: Option<(String, String)>,
    pub(crate) deleting_task: Option<String>,
    pub(crate) task_delete_error: Option<(String, String)>,
    /// Whether the app sidebar shows (every page but an open file's), for this session only.
    pub sidebar: crate::shell::SidebarState,
    /// The Brain page's data (`views::brain` loads it).
    pub brain: crate::models::brain::BrainData,
    /// The file My Space shows as a page now, if one is open.
    pub file_page: Option<crate::views::file_page::FilePlace>,
    /// Live handle to the open `FilePage` view, used for local watcher reloads, renames, and deletes.
    pub(crate) open_file_page: Option<gpui::WeakEntity<crate::views::file_page::FilePage>>,
    /// What was asked of My Space's page; the page takes it.
    pub file_request: Option<crate::views::file_page::FileRequest>,
    /// The team chat beside an open file, as the operator last left it. It starts closed, so a
    /// file opens with the whole window. For this session only.
    pub file_panel: bool,
    /// Built-in Browser global surface state (persists tabs across page switches).
    pub browser_open: bool,
    pub browser_expanded: bool,
    pub browser_width_ratio: f32,
    pub browser_pending_url: Option<String>,
    /// Currently selected Group ID (used as default feedback target in split mode).
    pub active_group_id: Option<String>,
    pub active_group_title: Option<String>,
    /// Telegram status per bot id, for the inspector's Communication row.
    pub telegram_status: HashMap<String, BotTelegramStatus>,
    /// Outside work (Telegram, routines, Dreaming) this server stopped for a move to another one.
    pub hand_over: Option<crate::client::state_transfer::HandOver>,
    /// A development build was told to show this server's data although the server is behind
    /// the app ("Connect anyway"); it lasts while this app runs.
    pub(crate) server_gate_waived: Option<ServerIdentity>,
    pub resuming_hand_over: bool,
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
    roster_edit_generation: u64,
    setup_catalog_loading: bool,
    setup_catalog_loaded_at: Option<std::time::Instant>,
    last_feed_metadata_refresh: Option<std::time::Instant>,
    pending_metadata_debounce: bool,
    feed_generation: u64,
    inspector_refresh_started: bool,
    board_refresh_started: bool,
    client_gateway: Option<tokio::task::JoinHandle<()>>,
    pub(crate) space_events_task: Option<gpui::Task<()>>,
}

/// How often the inspector's Work and Telegram data refresh while the server is ready.
const INSPECTOR_REFRESH: std::time::Duration = std::time::Duration::from_secs(10);
/// How often board tasks refresh while the Board is open (web `refetchInterval`).
const BOARD_REFRESH: std::time::Duration = std::time::Duration::from_secs(5);
/// How long the provider model catalog stays fresh before re-fetching on navigation.
const SETUP_CATALOG_TTL: std::time::Duration = std::time::Duration::from_secs(300);
/// Minimum interval between mid-turn metadata refreshes triggered by SSE snapshots.
const FEED_METADATA_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotMetadataRefresh {
    None,
    Immediate,
    Debounced,
}

pub fn classify_snapshot_metadata_refresh(
    prev_run_active: bool,
    next_run_active: bool,
    messages_changed: bool,
    run_changed: bool,
) -> SnapshotMetadataRefresh {
    if prev_run_active && !next_run_active {
        SnapshotMetadataRefresh::Immediate
    } else if messages_changed || run_changed {
        SnapshotMetadataRefresh::Debounced
    } else {
        SnapshotMetadataRefresh::None
    }
}

pub fn sort_agents_list(agents: &mut [AgentSummary]) {
    agents.sort_by(|a, b| {
        (!a.is_main())
            .cmp(&(!b.is_main()))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.id.cmp(&b.id))
    });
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

    #[cfg(feature = "visual-snapshot")]
    pub fn fixture_send_with_files(
        &mut self,
        message: ComposerMessage,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.send_message_with_files(message, done, cx);
    }

    pub(crate) fn file_draft_scope(&self, space: &str, path: &str) -> Option<String> {
        self.composer_session.as_ref()?;
        Some(self.server_identity()?.file_draft_scope(space, path))
    }

    /// Stage a draft before any network request. The composer may clear only after staging.
    pub(crate) fn send_message_with_files(
        &mut self,
        message: ComposerMessage,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.send_files_to(self.active_peer_bot_id(), message, done, cx);
    }

    /// Sends what was written in the menu bar to Dino, whichever chat the app shows. `done` says
    /// whether the server has it.
    pub(crate) fn send_to_dino(
        &mut self,
        message: ComposerMessage,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if message.attachments.is_empty() {
            self.send_to_main(message.into_text(), done, cx);
        } else {
            self.send_files_to(None, message, done, cx);
        }
    }

    fn send_files_to(
        &mut self,
        peer: Option<String>,
        message: ComposerMessage,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let steering = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .filter(|r| r.is_active())
            .map(|r| ChatSteering::new(&r.id));
        let target = crate::client::source_drafts::DraftTarget::Chat {
            conversation: self.active_conversation_id.clone(),
            peer,
            run_id: steering.as_ref().map(|s| s.run_id.clone()),
            steering_request_id: steering.map(|s| s.request_id),
        };
        self.stage_attachment_draft(message, target, done, cx);
    }

    pub(crate) fn stage_attachment_draft(
        &mut self,
        message: ComposerMessage,
        target: crate::client::source_drafts::DraftTarget,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(server) = self.server_identity() else {
            self.last_error = Some("Choose a server before sending attachments.".into());
            done(self, false, cx);
            return;
        };
        if let Some((scope, _)) = &message.draft
            && scope != &server.draft_scope_for_target(&target)
        {
            self.last_error = Some("Open the original chat to send this draft.".into());
            done(self, false, cx);
            return;
        }
        let files = message.attachment_paths();
        let draft_id = message.request_id;
        if !self.staging_drafts.insert(draft_id.clone()) {
            done(self, false, cx);
            return;
        }
        let server = serde_json::to_string(&server).expect("server identity serializes");
        let staged_id = draft_id.clone();
        let staging = crate::client::staging::begin();
        self.spawn_tokio(
            cx,
            async move {
                tokio::task::spawn_blocking(move || {
                    let _staging = staging;
                    crate::client::source_drafts::DraftStore::default().create_or_load(
                        &staged_id,
                        &server,
                        target,
                        &message.text,
                        &files,
                    )?;
                    // Quit can tear down the composer before its foreground callback runs.
                    // Retire only the submitted edit, after the outbox owns its own files.
                    if let Some((scope, draft)) = &message.draft
                        && let Err(err) =
                            crate::client::composer_drafts::ComposerDraftStore::default()
                                .clear_if_matches(scope, draft)
                    {
                        log::warn!("Could not retire submitted composer draft: {err}");
                    }
                    Ok::<(), anyhow::Error>(())
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
            },
            move |state, result, cx| {
                state.staging_drafts.remove(&draft_id);
                match result {
                    Ok(_) => {
                        state.attachments_queued = true;
                        state.attachments_revision = state.attachments_revision.wrapping_add(1);
                        done(state, true, cx);
                        state.deliver_attachment_drafts(cx);
                    }
                    Err(err) => {
                        state.last_error = Some(format!("Could not save attachments: {err}"));
                        done(state, false, cx);
                    }
                }
            },
        );
    }

    fn deliver_attachment_drafts(&mut self, cx: &mut Context<Self>) {
        if self.delivery_running {
            self.delivery_requested = true;
            return;
        }
        let (Some(api), Some(server)) = (self.api.clone(), self.server_identity()) else {
            return;
        };
        let server_identity = server.clone();
        let server = serde_json::to_string(&server).expect("server identity serializes");
        let remote = self.server_is_remote();
        self.delivery_running = true;
        self.spawn_tokio(
            cx,
            async move {
                crate::client::context_sources::deliver_pending(
                    api,
                    server,
                    remote,
                    crate::client::source_drafts::DraftStore::default(),
                )
                .await
            },
            move |state, result, cx| {
                state.delivery_running = false;
                if state.server_identity().as_ref() != Some(&server_identity) {
                    state.delivery_requested = false;
                    state.deliver_attachment_drafts(cx);
                    return;
                }
                let retry = result.is_err();
                match result {
                    Ok(sent) => {
                        state.attachments_queued = state.delivery_requested;
                        state.attachments_revision = state.attachments_revision.wrapping_add(1);
                        if sent > 0 {
                            state.last_error = None;
                            state.refresh_all(cx);
                            if let Some(feed) = state.feed.clone() {
                                state.runtime.spawn(async move {
                                    feed.refresh().await;
                                });
                            }
                        }
                    }
                    Err(err) => {
                        state.last_error =
                            Some(format!("Attachments saved; retrying delivery: {err}"))
                    }
                }
                if state.delivery_requested {
                    state.delivery_requested = false;
                    state.deliver_attachment_drafts(cx);
                } else if retry && !state.delivery_timer_pending {
                    state.delivery_timer_pending = true;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(5))
                            .await;
                        let _ = this.update(cx, |state, cx| {
                            state.delivery_timer_pending = false;
                            state.deliver_attachment_drafts(cx);
                        });
                    })
                    .detach();
                }
            },
        );
    }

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
        state.operator_avatar_path = crate::operator_avatar::load_operator_avatar_path();
        cx.set_global(crate::operator_avatar::OperatorAvatarGlobal(
            state.operator_avatar_path.clone(),
        ));
        state.sync_roster_agents_global(cx);
        state.saved_servers = load_saved_servers();
        state.saved_servers.remember_pins();
        #[cfg(not(target_os = "macos"))]
        {
            state.local_binary_available = BackendProcess::resolve_server_binary().is_ok();
        }
        state.boot(cx);
        state.start_updates(cx);
        match crate::client::composer_drafts::ComposerDraftStore::default().open_session() {
            Ok(session) => state.composer_session = Some(session),
            Err(err) => {
                log::error!("Could not open editable drafts: {err:#}");
                state.last_error = Some(format!("Can't save unsent drafts on this device: {err}"));
            }
        }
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
            needs_you: Vec::new(),
            needs_you_open: false,
            needs_you_request: 0,
            active_background_runs: 0,
            active_subagents: Vec::new(),
            runs_since: Default::default(),
            menu_bar: Default::default(),
            api: None,
            conversations: Vec::new(),
            active_conversation_id: ConversationSelection::DESKTOP_DEFAULT_ID.to_owned(),
            active_bot_id: Some("main".to_owned()),
            agents: Vec::new(),
            agents_loaded: false,
            spaces: Default::default(),
            spaces_requested: false,
            subscriptions: Vec::new(),
            usage_request: 0,
            capabilities: None,
            messages: Arc::new(Vec::new()),
            messages_loaded: false,
            pending_optimistic_messages: Vec::new(),
            has_older_messages: false,
            loading_older_messages: false,
            team_activity: Vec::new(),
            direct_bot_messages: Vec::new(),
            pending_optimistic_direct_messages: Vec::new(),
            direct_messages_loaded_for: None,
            peer_direct_previews: HashMap::new(),
            conversation_state: None,
            live_draft: None,
            messages_version: 0,
            agents_version: 0,
            activity_version: 0,
            direct_messages_version: 0,
            conv_state_version: 0,
            live_draft_version: 0,
            feed_connected: false,
            feed_error: None,
            last_error: None,
            bot_tasks: Vec::new(),
            purged_tasks: Default::default(),
            attention_items: Vec::new(),
            work_loaded: false,
            work_generation: 0,
            work_error: None,
            board_pulls: Default::default(),
            board_task_id: None,
            board_task_notes: HashMap::new(),
            board_task_notes_loading: None,
            board_task_notes_error: None,
            board_task_busy: None,
            board_task_action_error: None,
            deleting_task: None,
            task_delete_error: None,
            sidebar: Default::default(),
            brain: Default::default(),
            file_page: None,
            open_file_page: None,
            file_request: None,
            file_panel: false,
            browser_open: false,
            browser_expanded: false,
            browser_width_ratio: 0.5,
            browser_pending_url: None,
            active_group_id: None,
            active_group_title: None,
            telegram_status: HashMap::new(),
            hand_over: None,
            server_gate_waived: None,
            resuming_hand_over: false,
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
            board_refresh_started: false,
            client_gateway: None,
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

    pub fn boot(&mut self, cx: &mut Context<Self>) {
        self.boot_with_credential(None, cx);
    }

    fn boot_with_credential(
        &mut self,
        known: Option<(String, Credential)>,
        cx: &mut Context<Self>,
    ) {
        self.local_data_folder = BackendProcess::local_data_folder();
        let previous_server = self.server_identity();
        enum BootTarget {
            Remote {
                base_url: String,
                credential: Credential,
                /// The saved profile, which may still hold the operator secret to move off.
                profile_id: Option<String>,
            },
            Local(Option<String>, Option<String>),
        }

        let env_server = BackendProcess::env_override().filter(|(url, _)| {
            !self.env_server_released && (!cfg!(target_os = "macos") || !is_loopback_url(url))
        });
        let target = if let Some((base_url, secret_hex)) = env_server {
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
            match Credential::operator_hex(&secret_hex) {
                Ok(credential) => BootTarget::Remote {
                    base_url,
                    credential,
                    profile_id: None,
                },
                Err(err) => {
                    let msg = format!("RUSH_DINO_API_SECRET is not usable: {err}");
                    self.server_status = ServerStatus::Error(msg.clone());
                    self.last_error = Some(msg);
                    return;
                }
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
                ServerKind::Local => {
                    #[cfg(target_os = "macos")]
                    if !self.saved_servers.local_is_confirmed(
                        &profile,
                        BackendProcess::local_identity().ok().as_deref(),
                    ) {
                        self.active_server = None;
                        self.server_status = ServerStatus::Unconfigured;
                        self.poll_local_server(cx);
                        return;
                    }
                    BootTarget::Local(
                        profile.api_url.clone(),
                        self.saved_servers.local_home_id.clone(),
                    )
                }
                ServerKind::Remote => {
                    let Some(api_url) = profile.api_url.clone() else {
                        let msg = "Saved server profile has no address. Pair this server again."
                            .to_owned();
                        self.server_status = ServerStatus::Error(msg.clone());
                        self.last_error = Some(msg);
                        return;
                    };
                    match profile_credential(&profile.id, known, self.secret_store.as_ref()) {
                        Ok(credential) => BootTarget::Remote {
                            base_url: api_url,
                            credential,
                            profile_id: Some(profile.id),
                        },
                        Err(msg) => {
                            self.server_status = ServerStatus::Error(msg.clone());
                            self.last_error = Some(msg);
                            return;
                        }
                    }
                }
            }
        } else {
            self.active_server = None;
            self.space_events_task = None;
            if let Some(old_api) = self.api.take() {
                old_api.stop_local_work(crate::models::spaces::FolderSpace::PERSONAL_ID);
            }
            self.health = None;
            self.server_status = ServerStatus::Unconfigured;
            self.last_error = None;
            #[cfg(target_os = "macos")]
            self.poll_local_server(cx);
            return;
        };

        self.prepare_server_drafts(previous_server, cx);
        self.hydrate_from_app_cache(cx);
        self.server_status = ServerStatus::Starting;
        self.last_error = None;
        let generation = self.connection_generation;
        let secret_store = Arc::clone(&self.secret_store);
        #[cfg(target_os = "macos")]
        let restoring_local = matches!(&target, BootTarget::Local(..));

        let retry_credential = match &target {
            BootTarget::Remote {
                profile_id: Some(id),
                credential,
                ..
            } => Some((id.clone(), credential.clone())),
            _ => None,
        };

        self.spawn_tokio(
            cx,
            async move {
                let (process, health) = match target {
                    BootTarget::Remote {
                        base_url,
                        credential,
                        profile_id,
                    } => {
                        connect_remote_profile(&base_url, credential, profile_id, secret_store)
                            .await?
                    }
                    BootTarget::Local(expected, home_id) => {
                        #[cfg(target_os = "macos")]
                        {
                            BackendProcess::connect_existing_local(
                                expected.as_deref().expect("confirmed local endpoint"),
                                home_id.as_deref().expect("confirmed local home"),
                            )
                            .await?
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            let _ = (expected, home_id);
                            BackendProcess::start().await?
                        }
                    }
                };
                let api = Arc::new(ApiClient::with_credential(
                    process.base_url.clone(),
                    process.credential.clone(),
                ));
                Ok::<_, anyhow::Error>((process, api, health))
            },
            move |state, result, cx| match result {
                // A late connection must never deliver the current profile's drafts.
                stale if state.connection_generation != generation => {
                    state.runtime.spawn_blocking(move || drop(stale));
                }
                Ok((process, api, health)) => state.activate_server(process, api, health, cx),
                Err(err) => {
                    let msg = err.to_string();
                    #[cfg(target_os = "macos")]
                    if restoring_local {
                        // The CLI may have stopped or moved ports since this profile was approved.
                        state.reset_server_session_state(cx);
                        state.active_server = None;
                        state.server_status = ServerStatus::Unconfigured;
                        state.last_error = Some(msg);
                        state.fail_pending_connect();
                        state.open_server_connect(cx);
                        return;
                    }
                    state.server_status = ServerStatus::Error(msg.clone());
                    state.last_error = Some(msg);
                    state.fail_pending_connect();
                    let server = state.server_identity();
                    cx.spawn(async move |this, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(5))
                            .await;
                        let _ = this.update(cx, |state, cx| {
                            if state.connection_generation == generation
                                && state.server_identity() == server
                                && matches!(state.server_status, ServerStatus::Error(_))
                            {
                                state.boot_with_credential(retry_credential, cx);
                            }
                        });
                    })
                    .detach();
                }
            },
        );
    }

    fn hydrate_from_app_cache(&mut self, cx: &mut Context<Self>) {
        let Some(identity) = self.server_identity() else {
            return;
        };

        let ws = crate::client::app_cache::load_workspace(&identity);
        if let Some(agents) = ws.agents
            && !agents.is_empty()
            && self.agents.is_empty()
        {
            self.agents = agents;
            self.agents_loaded = true;
            self.agents_version = self.agents_version.wrapping_add(1);
            self.sync_roster_agents_global(cx);
        }
        if let Some(convs) = ws.conversations
            && self.conversations.is_empty()
        {
            self.conversations = convs;
        }
        if let Some(tasks) = ws.bot_tasks
            && !self.work_loaded
        {
            self.bot_tasks = tasks;
            self.purged_tasks = ws.purged_tasks.unwrap_or_default();
            self.attention_items = ws.attention_items.unwrap_or_default();
            self.work_loaded = true;
        }
        for (bot_id, status) in ws.telegram_status {
            self.telegram_status.entry(bot_id).or_insert(status);
        }
        if let Some(items) = ws.team_activity
            && self.team_activity.is_empty()
        {
            self.team_activity = items;
            self.activity_version = self.activity_version.wrapping_add(1);
        }
        for (bot_id, preview) in ws.peer_direct_previews {
            self.peer_direct_previews.entry(bot_id).or_insert(preview);
        }
        if let Some(profiles) = ws.provider_profiles
            && self.provider_profiles.is_empty()
        {
            self.provider_profiles = profiles;
        }
        for (profile_id, models) in ws.provider_models {
            self.provider_models.entry(profile_id).or_insert(models);
        }
        if let Some(caps) = ws.capabilities
            && self.capabilities.is_none()
        {
            self.capabilities = Some(caps);
        }
        for (task_id, cached) in ws.board_task_notes {
            self.board_task_notes.entry(task_id).or_insert(cached.items);
        }

        if self.subscriptions.is_empty()
            && let Some(entry) = crate::client::settings_cache::load_entry(&identity)
            && let Some(subs) = entry.subscriptions
        {
            self.subscriptions = subs;
        }

        let chats = crate::client::app_cache::load_chats(&identity);
        if !self.messages_loaded
            && let Some(cached) = chats.conversations.get(&self.active_conversation_id)
        {
            self.messages = Arc::new(cached.messages.clone());
            self.has_older_messages = cached.has_older;
            self.messages_loaded = true;
            self.messages_version = self.messages_version.wrapping_add(1);
        }
        if let Some(bot_id) = self.active_peer_bot_id()
            && self.direct_messages_loaded_for.is_none()
            && let Some(cached) = chats.direct_bots.get(&bot_id)
        {
            self.direct_bot_messages = cached.messages.clone();
            self.direct_messages_loaded_for = Some(bot_id);
            self.direct_messages_version = self.direct_messages_version.wrapping_add(1);
        }

        let spaces = crate::client::app_cache::load_spaces(&identity);
        if !self.spaces.loaded
            && let Some(list) = spaces.spaces
        {
            self.spaces.list = list;
            self.spaces.loaded = true;
            for (id, mut tree) in spaces.trees {
                crate::client::app_cache::restore_hydrated_tree(&id, &mut tree);
                self.spaces
                    .trees
                    .entry(id)
                    .or_insert(crate::models::spaces::Load::Ready(tree));
            }
            for (id, presence) in spaces.presence {
                self.spaces.presence.entry(id).or_insert(presence);
            }
        }

        let brain = crate::client::app_cache::load_brain(&identity);
        if matches!(self.brain.records, crate::models::brain::BrainLoad::Idle)
            && let Some(val) = brain.records
        {
            self.brain.records = crate::models::brain::BrainLoad::Ready(val);
        }
        if matches!(self.brain.collisions, crate::models::brain::BrainLoad::Idle)
            && let Some(val) = brain.collisions
        {
            self.brain.collisions = crate::models::brain::BrainLoad::Ready(val);
        }
        if matches!(self.brain.pins, crate::models::brain::BrainLoad::Idle)
            && let Some(val) = brain.pins
        {
            self.brain.pins = crate::models::brain::BrainLoad::Ready(val);
        }
        if matches!(self.brain.changes, crate::models::brain::BrainLoad::Idle)
            && let Some(val) = brain.changes
        {
            self.brain.changes = crate::models::brain::BrainLoad::Ready(val);
        }
        if matches!(self.brain.skills, crate::models::brain::BrainLoad::Idle)
            && let Some(val) = brain.skills
        {
            self.brain.skills = crate::models::brain::BrainLoad::Ready(val);
        }
    }

    fn prepare_server_drafts(
        &mut self,
        previous_server: Option<ServerIdentity>,
        cx: &mut Context<Self>,
    ) {
        if self.server_identity() != previous_server {
            self.updates.server_busy = false;
            self.updates.server_scope_revision = self.updates.server_scope_revision.wrapping_add(1);
            self.updates.feedback = None;
            self.updates.server_status = None;
            self.updates.server_host = None;
            self.attachments_queued = false;
            self.attachments_revision = self.attachments_revision.wrapping_add(1);
        }
        if let Some(identity) = self.server_identity() {
            let revision = self.attachments_revision;
            let server = serde_json::to_string(&identity).expect("server identity serializes");
            self.spawn_tokio(
                cx,
                async move {
                    tokio::task::spawn_blocking(move || {
                        crate::client::source_drafts::DraftStore::default()
                            .scan()
                            .map(|(records, _)| {
                                records.iter().any(|record| record.server == server)
                            })
                            .unwrap_or(false)
                    })
                    .await
                    .unwrap_or(false)
                },
                move |state, queued, _| {
                    if queued
                        && state.attachments_revision == revision
                        && state.server_identity().as_ref() == Some(&identity)
                    {
                        state.attachments_queued = true;
                    }
                },
            );
        }
    }

    fn activate_server(
        &mut self,
        process: BackendProcess,
        api: Arc<ApiClient>,
        health: HealthResponse,
        cx: &mut Context<Self>,
    ) {
        if let Some(old) = self.backend.replace(process) {
            self.runtime.spawn_blocking(move || drop(old));
        }
        self.connection_generation = self.connection_generation.wrapping_add(1);
        if let Some(handle) = self.client_gateway.take() {
            handle.abort();
        }
        if self.server_is_remote() {
            self.client_gateway = Some(crate::client::local_gateway::spawn_gateway(
                self.runtime.handle(),
                api.clone(),
            ));
        }
        if let Some(old_api) = self.api.replace(api) {
            old_api.stop_local_work(crate::models::spaces::FolderSpace::PERSONAL_ID);
        }
        self.start_space_events(cx);
        self.health = Some(health.clone());
        self.server_status = ServerStatus::Ready(health);
        self.last_error = None;
        self.refresh_updates(cx);
        self.load_visible(cx);
        self.start_feed(cx);
        self.start_peer_feed(cx);
        self.deliver_attachment_drafts(cx);
        self.start_inspector_refresh(cx);
        self.start_board_refresh(cx);
        self.finish_pending_connect();
    }

    pub(crate) fn connection_chooser_visible(&self) -> bool {
        self.show_server_connect
            || (matches!(self.server_status, ServerStatus::Unconfigured)
                && self.active_section != NavSection::Settings)
    }

    #[cfg(target_os = "macos")]
    fn poll_local_server(&mut self, cx: &mut Context<Self>) {
        if self.local_poll_active {
            return;
        }
        self.local_poll_active = true;
        let generation = self.connection_generation;
        let revision = self.local_poll_revision;
        self.spawn_tokio(
            cx,
            async {
                (
                    BackendProcess::local_data_folder(),
                    BackendProcess::discover_local().await,
                )
            },
            move |state, (folder, found), cx| {
                if !state.connection_chooser_visible() {
                    state.local_poll_active = false;
                    return;
                }
                if state.connection_generation == generation
                    && state.local_poll_revision == revision
                {
                    state.local_data_folder = folder;
                    state.local_discovered = found;
                }
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(5))
                        .await;
                    let _ = this.update(cx, |state, cx| {
                        state.local_poll_active = false;
                        if state.connection_chooser_visible() {
                            state.poll_local_server(cx);
                        }
                    });
                })
                .detach();
            },
        );
    }

    pub fn retry_connect(&mut self, cx: &mut Context<Self>) {
        self.stop_feed();
        self.boot(cx);
        cx.notify();
    }

    pub fn open_server_connect(&mut self, cx: &mut Context<Self>) {
        #[cfg(not(target_os = "macos"))]
        {
            self.local_binary_available = BackendProcess::resolve_server_binary().is_ok();
        }
        self.show_server_connect = true;
        self.connect_error = None;
        #[cfg(target_os = "macos")]
        {
            self.local_discovered = None;
            self.local_poll_revision = self.local_poll_revision.wrapping_add(1);
            self.poll_local_server(cx);
        }
        cx.notify();
    }

    pub fn close_server_connect(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.server_status, ServerStatus::Unconfigured) && self.show_server_connect {
            self.show_server_connect = false;
            self.drop_pending_connect();
            #[cfg(target_os = "macos")]
            self.cancel_local_attempt();
            cx.notify();
        }
    }

    #[cfg(target_os = "macos")]
    pub fn cancel_local_attempt(&mut self) {
        self.local_poll_revision = self.local_poll_revision.wrapping_add(1);
    }

    pub fn use_local_server(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        {
            let Some(local_url) = self.local_discovered.clone() else {
                return;
            };
            if self.local_connecting {
                return;
            }
            let home_id = match BackendProcess::local_identity() {
                Ok(id) => id,
                Err(err) => {
                    self.last_error = Some(err.to_string());
                    cx.notify();
                    return;
                }
            };
            self.local_connecting = true;
            self.last_error = None;
            let generation = self.connection_generation;
            let revision = self.local_poll_revision;
            let expected = local_url.clone();
            let expected_home = home_id.clone();
            self.spawn_tokio(
                cx,
                async move {
                    let (process, health) =
                        BackendProcess::connect_existing_local(&expected, &expected_home).await?;
                    let api = Arc::new(ApiClient::with_credential(
                        process.base_url.clone(),
                        process.credential.clone(),
                    ));
                    Ok::<_, anyhow::Error>((process, api, health))
                },
                move |state, result, cx| {
                    state.local_connecting = false;
                    if !state.connection_chooser_visible()
                        || state.connection_generation != generation
                        || state.local_poll_revision != revision
                    {
                        return;
                    }
                    match result {
                        Ok((process, api, health)) => {
                            let previous = state.server_identity();
                            state.reset_server_session_state(cx);
                            state.env_server_released = true;
                            let profile =
                                state.saved_servers.ensure_local_at(Some(local_url.clone()));
                            state.saved_servers.local_home_id = Some(home_id);
                            state.active_server = Some(ActiveServerInfo {
                                profile_id: Some(profile.id),
                                name: profile.name,
                                kind: ServerKind::Local,
                                api_url: Some(local_url),
                                from_env: false,
                            });
                            state.show_server_connect = false;
                            state.prepare_server_drafts(previous, cx);
                            state.activate_server(process, api, health, cx);
                            if let Err(err) = save_saved_servers(&state.saved_servers) {
                                state.last_error =
                                    Some(format!("Failed to save server profile: {err}"));
                            }
                        }
                        Err(err) => state.last_error = Some(err.to_string()),
                    }
                },
            );
            cx.notify();
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.reset_server_session_state(cx);
            self.env_server_released = false;
            self.saved_servers.ensure_local_at(None);
            if let Err(err) = save_saved_servers(&self.saved_servers) {
                self.last_error = Some(format!("Failed to save server profile: {err}"));
            }
            // The dialog stays open, busy, until the server is ready (`finish_pending_connect`).
            if self.show_server_connect {
                self.pending_connect = Some(PendingConnect::Current);
            }
            self.boot(cx);
            if !matches!(self.server_status, ServerStatus::Starting) {
                self.pending_connect = None;
            }
            cx.notify();
        }
    }

    pub fn select_server_profile(&mut self, profile_id: String, cx: &mut Context<Self>) {
        let Some(kind) = self
            .saved_servers
            .profiles
            .iter()
            .find(|p| p.id == profile_id)
            .map(|p| p.kind)
        else {
            return;
        };
        #[cfg(target_os = "macos")]
        if kind == ServerKind::Local {
            let confirmed_url = self
                .saved_servers
                .profiles
                .iter()
                .find(|p| p.id == profile_id)
                .filter(|profile| {
                    self.saved_servers.local_is_confirmed(
                        profile,
                        BackendProcess::local_identity().ok().as_deref(),
                    )
                })
                .and_then(|profile| profile.api_url.clone());
            self.open_server_connect(cx);
            if let Some(url) = confirmed_url {
                self.local_discovered = Some(url);
                self.use_local_server(cx);
            }
            return;
        }
        self.reset_server_session_state(cx);
        // Picking a remote server leaves a dev `RUSHDINO_URL` behind; picking Local goes back to
        // it rather than starting a second server on the same home.
        self.env_server_released = cfg!(target_os = "macos") || kind == ServerKind::Remote;
        self.saved_servers.active_profile_id = Some(profile_id);
        if let Err(err) = save_saved_servers(&self.saved_servers) {
            self.last_error = Some(format!("Failed to save server profile: {err}"));
        }
        self.show_server_connect = false;
        self.boot(cx);
        cx.notify();
    }

    /// Reuse a saved device key only for the same server address and certificate pin.
    pub(crate) fn saved_device_key(
        &self,
        api_url: &str,
        cert_sha256: Option<&str>,
    ) -> Result<Option<ed25519_dalek::SigningKey>, String> {
        let Some(profile) = self.saved_servers.profiles.iter().find(|profile| {
            profile.kind == ServerKind::Remote
                && profile.api_url.as_deref() == Some(api_url)
                && profile.cert_sha256.as_deref() == cert_sha256
        }) else {
            return Ok(None);
        };
        let stored = self
            .secret_store
            .load_secret(&profile.id)
            .map_err(|err| format!("Could not read credential from {SECRET_STORE_LABEL}: {err}"))?;
        match stored.as_deref().map(Credential::from_stored).transpose()? {
            Some(Credential::Device { key, .. }) => Ok(Some(*key)),
            Some(Credential::Operator(_)) | None => Ok(None),
        }
    }

    /// Saves a server that just accepted this desktop (connect code or pairing) and connects to
    /// it; the app switches once it answers, so until then the saved selection stays.
    pub fn complete_remote_pairing(
        &mut self,
        server_name: String,
        api_url: String,
        credential: &Credential,
        cert_sha256: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut next = self.saved_servers.clone();
        let profile = next.upsert_remote(server_name, api_url, cert_sha256);
        next.active_profile_id = self.saved_servers.active_profile_id.clone();
        self.secret_store
            .save_secret(&profile.id, &credential.to_stored())
            .map_err(|err| format!("Failed to store credential in {SECRET_STORE_LABEL}: {err}"))?;
        save_saved_servers(&next).map_err(|err| format!("Failed to save server profile: {err}"))?;

        let paired = (profile.id.clone(), credential.clone());
        self.saved_servers = next;
        // The dialog stays open until the server answers; the server in use keeps running.
        self.connect_remote_first(profile.id, Some(paired), cx);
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
            self.reset_server_session_state(cx);
            self.boot(cx);
        }
        cx.notify();
    }

    fn sync_roster_agents_global(&self, cx: &mut gpui::App) {
        cx.set_global(crate::content_render::tree::RosterAgentsGlobal(Arc::new(
            self.agents.clone(),
        )));
    }

    fn reset_server_session_state(&mut self, cx: &mut Context<Self>) {
        self.stop_feed();
        self.space_events_task = None;
        if let Some(old_api) = self.api.take() {
            old_api.stop_local_work(crate::models::spaces::FolderSpace::PERSONAL_ID);
        }
        if let Some(handle) = self.client_gateway.take() {
            handle.abort();
        }
        if let Some(old) = self.backend.take() {
            self.runtime.spawn_blocking(move || drop(old));
        }
        self.connection_generation = self.connection_generation.wrapping_add(1);
        if let Some(old_api) = self.api.take() {
            old_api.stop_local_work(crate::models::spaces::FolderSpace::PERSONAL_ID);
        }
        if let Some(page) = self.open_file_page.take() {
            cx.defer(move |cx| {
                crate::views::file_page::detach_or_close_open_page(
                    page,
                    "The connected server changed. Save a copy or close this page.",
                    cx,
                );
            });
        }
        self.health = None;
        self.conversations.clear();
        self.active_conversation_id = ConversationSelection::DESKTOP_DEFAULT_ID.to_owned();
        self.active_bot_id = Some("main".to_owned());
        self.agents.clear();
        self.agents_loaded = false;
        self.sync_roster_agents_global(cx);
        self.spaces = Default::default();
        self.spaces_requested = false;
        self.subscriptions.clear();
        self.capabilities = None;
        self.messages = Arc::new(Vec::new());
        self.messages_loaded = false;
        self.pending_optimistic_messages.clear();
        self.has_older_messages = false;
        self.loading_older_messages = false;
        self.team_activity.clear();
        self.direct_bot_messages.clear();
        self.pending_optimistic_direct_messages.clear();
        self.direct_messages_loaded_for = None;
        self.peer_direct_previews.clear();
        self.conversation_state = None;
        self.live_draft = None;
        self.messages_version = self.messages_version.wrapping_add(1);
        self.agents_version = self.agents_version.wrapping_add(1);
        self.activity_version = self.activity_version.wrapping_add(1);
        self.direct_messages_version = self.direct_messages_version.wrapping_add(1);
        self.conv_state_version = self.conv_state_version.wrapping_add(1);
        self.live_draft_version = self.live_draft_version.wrapping_add(1);
        self.feed_connected = false;
        self.feed_error = None;
        self.last_error = None;
        self.work_generation = self.work_generation.wrapping_add(1);
        self.bot_tasks.clear();
        self.purged_tasks = Default::default();
        self.attention_items.clear();
        self.runs_since.clear();
        self.work_loaded = false;
        self.work_error = None;
        self.board_pulls = Default::default();
        self.board_task_id = None;
        self.board_task_notes.clear();
        self.board_task_notes_loading = None;
        self.board_task_notes_error = None;
        self.board_task_busy = None;
        self.board_task_action_error = None;
        self.deleting_task = None;
        self.task_delete_error = None;
        self.brain = Default::default();
        self.telegram_status.clear();
        self.hand_over = None;
        self.resuming_hand_over = false;
        self.provider_profiles.clear();
        self.provider_models.clear();
        self.failed_provider_models.clear();
        self.setup_saving = None;
        self.avatar_saving = None;
        self.avatar_error = None;
        self.roster_edit_generation = self.roster_edit_generation.wrapping_add(1);
        self.setup_catalog_loading = false;
        self.setup_catalog_loaded_at = None;
        self.last_feed_metadata_refresh = None;
        self.pending_metadata_debounce = false;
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

    /// Goes to a section. My Space from a file's page there goes back to the folder.
    pub fn navigate(&mut self, section: NavSection, cx: &mut Context<Self>) {
        if section == NavSection::Spaces
            && self.active_section == section
            && self.file_page.is_some()
        {
            self.file_request = Some(crate::views::file_page::FileRequest::ShowFolder);
            cx.notify();
            return;
        }
        self.show_section(section, cx);
    }

    /// Shows a section as it was left.
    pub(crate) fn show_section(&mut self, section: NavSection, cx: &mut Context<Self>) {
        if self.active_section != section {
            #[cfg(target_os = "macos")]
            self.cancel_local_attempt();
            // The dialog belongs to the visit: leaving the Board closes it.
            if self.active_section == NavSection::Board {
                self.board_task_id = None;
            }
            if section == NavSection::Spaces {
                self.spaces.action_error = None;
            }
            if section == NavSection::Settings {
                self.settings_return = self.active_section;
            }
            self.active_section = section;
            self.cover_sidebar(cx);
            #[cfg(target_os = "macos")]
            if section != NavSection::Settings
                && matches!(self.server_status, ServerStatus::Unconfigured)
            {
                self.poll_local_server(cx);
            }
            self.persist_dev_state();
            self.refresh_for_section(section, cx);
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
                // Providers refreshes usage on entry, after local CLI discovery.
                if self.active_settings_section != SettingsSectionKind::Providers {
                    self.refresh_usage(cx);
                }
                self.refresh_setup_catalog(cx);
            }
            NavSection::Groups => {
                self.refresh_agents(cx);
                self.refresh_spaces(cx);
            }
            NavSection::Brain | NavSection::Channels => {}
        }
    }

    /// Hides or shows the app sidebar (⌘\, the sidebar and notch buttons, View menu). It slides
    /// unless motion is off (Reduce Motion, screenshots).
    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let slide_from = crate::theme::motion_allowed(cx).then(std::time::Instant::now);
        self.sidebar.toggle(slide_from);
        cx.notify();
    }

    /// An open file's page has the whole window, without the app sidebar. Called wherever a
    /// file opens or closes, or the section changes.
    pub(crate) fn cover_sidebar(&mut self, cx: &mut Context<Self>) {
        let covered = self.active_section == NavSection::Spaces && self.file_page.is_some();
        let slide_from = crate::theme::motion_allowed(cx).then(std::time::Instant::now);
        if self.sidebar.cover(covered, slide_from) {
            cx.notify();
        }
    }

    /// The window's width changed: the sidebar hides itself in a narrow window.
    pub fn set_window_width(&mut self, width: gpui::Pixels, cx: &mut Context<Self>) {
        if self.sidebar.set_window_width(width) {
            cx.notify();
        }
    }

    /// Shows the Board with `task_id`'s dialog open (`None` closes it).
    pub fn open_board_task(&mut self, task_id: Option<String>, cx: &mut Context<Self>) {
        self.navigate(NavSection::Board, cx);
        self.board_task_id = task_id.clone();
        self.board_task_action_error = None;
        if let Some(id) = task_id {
            self.refresh_board_task_notes(id, cx);
        } else {
            self.board_task_notes_loading = None;
            self.board_task_notes_error = None;
        }
        cx.notify();
    }

    pub(crate) fn refresh_board_task_notes(&mut self, task_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let server = self.server_identity();
        self.board_task_notes_loading = Some(task_id.clone());
        self.board_task_notes_error = None;
        cx.notify();
        self.spawn_tokio(
            cx,
            async move {
                let result = api.list_task_notes(&task_id).await;
                (task_id, result)
            },
            move |state, (task_id, result), cx| {
                if state.server_identity() != server {
                    return;
                }
                if state.board_task_notes_loading.as_deref() == Some(task_id.as_str()) {
                    state.board_task_notes_loading = None;
                }
                match result {
                    Ok(resp) => {
                        if let Some(identity) = state.server_identity() {
                            let cached_id = task_id.clone();
                            let cached_items = resp.items.clone();
                            let rt = state.runtime().clone();
                            crate::client::app_cache::update_workspace(
                                &identity,
                                rt.handle(),
                                |ws| {
                                    ws.put_board_task_notes(cached_id, cached_items);
                                },
                            );
                        }
                        state.board_task_notes.insert(task_id, resp.items);
                    }
                    Err(err) => {
                        state.board_task_notes_error = Some((task_id, err.message));
                    }
                }
                cx.notify();
            },
        );
    }

    pub(crate) fn update_board_task(
        &mut self,
        id: String,
        patch: UpdateBotTaskPatch,
        cx: &mut Context<Self>,
    ) {
        if self.board_task_busy.is_some() {
            return;
        }
        let Some(api) = self.api.clone() else {
            self.board_task_action_error = Some((id, "Reconnect to update this task.".into()));
            cx.notify();
            return;
        };
        let closing_done = patch.status.as_deref() == Some("completed");
        let server = self.server_identity();
        self.board_task_busy = Some(id.clone());
        self.board_task_action_error = None;
        cx.notify();
        let task_id = id.clone();
        self.spawn_tokio(
            cx,
            async move {
                let result = api.update_task(&task_id, &patch).await;
                (task_id, result)
            },
            move |state, (id, result), cx| {
                if state.server_identity() != server {
                    return;
                }
                if state.board_task_busy.as_deref() == Some(id.as_str()) {
                    state.board_task_busy = None;
                }
                match result {
                    Ok(updated) => {
                        if let Some(slot) = state.bot_tasks.iter_mut().find(|t| t.id == id) {
                            *slot = updated;
                        }
                        if closing_done && state.board_task_id.as_ref() == Some(&id) {
                            state.board_task_id = None;
                        }
                        state.refresh_work(cx);
                    }
                    Err(err) => {
                        state.board_task_action_error = Some((id, err.message));
                        cx.notify();
                    }
                }
            },
        );
    }

    pub(crate) fn post_board_comment(
        &mut self,
        id: String,
        body: String,
        reply_to_note_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.board_task_busy.is_some() {
            return;
        }
        let trimmed = body.trim().to_owned();
        if trimmed.is_empty() {
            return;
        }
        let Some(api) = self.api.clone() else {
            self.board_task_action_error = Some((id, "Reconnect to comment on this task.".into()));
            cx.notify();
            return;
        };
        let server = self.server_identity();
        self.board_task_busy = Some(id.clone());
        self.board_task_action_error = None;
        cx.notify();
        let task_id = id.clone();
        self.spawn_tokio(
            cx,
            async move {
                api.add_task_note(&task_id, &trimmed, reply_to_note_id.as_deref())
                    .await
            },
            move |state, result, cx| {
                if state.server_identity() != server {
                    return;
                }
                state.board_task_busy = None;
                match result {
                    Ok(note) => {
                        state
                            .board_task_notes
                            .entry(id.clone())
                            .or_default()
                            .push(note);
                        state.refresh_work(cx);
                        state.refresh_board_task_notes(id, cx);
                    }
                    Err(err) => {
                        state.board_task_action_error = Some((id, err.message));
                        cx.notify();
                    }
                }
            },
        );
    }

    pub(crate) fn dispatch_board_task_action(
        &mut self,
        id: String,
        note: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.board_task_busy.is_some() {
            return;
        }
        let has_assignee = self
            .bot_tasks
            .iter()
            .find(|t| t.id == id)
            .and_then(|t| t.assigned_agent.as_deref())
            .is_some_and(|a| !a.trim().is_empty());
        let trimmed_note = note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
        if trimmed_note.is_none() && !has_assignee {
            self.board_task_action_error =
                Some((id, "Assign a bot or enter guidance first.".into()));
            cx.notify();
            return;
        }
        let Some(api) = self.api.clone() else {
            self.board_task_action_error = Some((id, "Reconnect to update this task.".into()));
            cx.notify();
            return;
        };
        let server = self.server_identity();
        self.board_task_busy = Some(id.clone());
        self.board_task_action_error = None;
        cx.notify();
        let task_id = id.clone();
        self.spawn_tokio(
            cx,
            async move {
                if let Some(ref body) = trimmed_note {
                    api.add_task_note(&task_id, body, None).await?;
                }
                if has_assignee {
                    api.dispatch_task(&task_id).await?;
                }
                Ok::<_, crate::client::ApiError>(())
            },
            move |state, result, cx| {
                if state.server_identity() != server {
                    return;
                }
                state.board_task_busy = None;
                match result {
                    Ok(()) => {
                        state.refresh_work(cx);
                        state.refresh_board_task_notes(id, cx);
                    }
                    Err(err) => {
                        state.board_task_action_error = Some((id, err.message));
                        cx.notify();
                    }
                }
            },
        );
    }

    pub(crate) fn open_group_chat(&mut self, id: String, cx: &mut Context<Self>) {
        self.navigate(NavSection::Groups, cx);
        cx.emit(OpenGroupChat(id));
    }

    pub(crate) fn open_bot_chat(&mut self, bot_id: String, cx: &mut Context<Self>) {
        self.board_task_id = None;
        self.select_bot(Some(bot_id), cx);
        self.navigate(NavSection::Chat, cx);
    }

    /// Opens the Built-in Browser globally. When `expanded` is `None`, keeps the current mode
    /// (defaults to Split side-by-side).
    pub fn open_browser(
        &mut self,
        url: Option<String>,
        expanded: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        self.browser_open = true;
        if let Some(expanded) = expanded {
            self.browser_expanded = expanded;
        }
        if let Some(url) = url.filter(|u| !u.trim().is_empty()) {
            self.browser_pending_url = Some(url);
        }
        cx.notify();
    }

    pub fn toggle_browser(&mut self, cx: &mut Context<Self>) {
        self.browser_open = !self.browser_open;
        cx.notify();
    }

    pub fn close_browser(&mut self, cx: &mut Context<Self>) {
        self.browser_open = false;
        self.browser_expanded = false;
        cx.notify();
    }

    pub fn set_browser_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        if self.browser_expanded != expanded {
            self.browser_expanded = expanded;
            cx.notify();
        }
    }

    pub fn set_browser_width_ratio(&mut self, ratio: f32, cx: &mut Context<Self>) {
        let clamped = ratio.clamp(0.3, 0.75);
        if (self.browser_width_ratio - clamped).abs() > 0.001 {
            self.browser_width_ratio = clamped;
            cx.notify();
        }
    }

    /// The API base URL of the currently connected server, if any.
    pub fn active_server_api_url(&self) -> Option<String> {
        self.active_server
            .as_ref()
            .and_then(|info| info.api_url.clone())
    }

    /// Default feedback destination inferred from the screen currently visible beside the browser.
    pub fn current_feedback_target(&self) -> crate::browser::pins::PinTarget {
        if self.active_section == NavSection::Groups
            && let Some(group_id) = &self.active_group_id
        {
            let title = self
                .active_group_title
                .clone()
                .unwrap_or_else(|| "Group".to_owned());
            return crate::browser::pins::PinTarget::Group {
                group_id: group_id.clone(),
                title,
            };
        }
        if let Some(bot_id) = self.active_peer_bot_id() {
            let name = self
                .agents
                .iter()
                .find(|a| a.matches_id(&bot_id))
                .map_or_else(|| bot_id.clone(), |a| a.name.clone());
            return crate::browser::pins::PinTarget::Peer { bot_id, name };
        }
        crate::browser::pins::PinTarget::Main
    }

    /// Switches to Split mode and opens the target bot or group chat beside the browser.
    pub fn jump_to_feedback_target(
        &mut self,
        target: &crate::browser::pins::PinTarget,
        cx: &mut Context<Self>,
    ) {
        self.browser_open = true;
        self.browser_expanded = false;
        match target {
            crate::browser::pins::PinTarget::Main => {
                self.select_bot(None, cx);
                self.navigate(NavSection::Chat, cx);
            }
            crate::browser::pins::PinTarget::Peer { bot_id, .. } => {
                self.open_bot_chat(bot_id.clone(), cx);
            }
            crate::browser::pins::PinTarget::Group { group_id, .. } => {
                self.open_group_chat(group_id.clone(), cx);
            }
        }
    }

    pub(crate) fn delete_completed_task(&mut self, id: String, cx: &mut Context<Self>) {
        if self.deleting_task.is_some()
            || self.board_task_id.as_ref() != Some(&id)
            || !self
                .bot_tasks
                .iter()
                .any(|t| t.id == id && t.status == "completed")
        {
            return;
        }
        let Some(api) = self.api.clone() else {
            self.task_delete_error = Some((id, "Reconnect to delete this task.".into()));
            cx.notify();
            return;
        };
        let server = self.server_identity();
        self.deleting_task = Some(id.clone());
        self.task_delete_error = None;
        cx.notify();
        self.spawn_tokio(
            cx,
            async move {
                let result = api.delete_completed_task(&id).await;
                (id, result)
            },
            move |state, (id, result), cx| {
                if state.server_identity() != server || state.deleting_task.as_ref() != Some(&id) {
                    return;
                }
                state.deleting_task = None;
                match result {
                    Ok(()) => {
                        state.bot_tasks.retain(|task| task.id != id);
                        if state.board_task_id.as_ref() == Some(&id) {
                            state.board_task_id = None;
                        }
                    }
                    Err(err) => state.task_delete_error = Some((id, err.message)),
                }
                // Invalidate reads started before the deletion and reconcile reopened tasks.
                state.refresh_work(cx);
            },
        );
    }

    /// Settings' "Back to app": the page shown before Settings opened.
    pub fn leave_settings(&mut self, cx: &mut Context<Self>) {
        let back = match self.settings_return {
            NavSection::Settings => NavSection::Chat,
            other => other,
        };
        self.navigate(back, cx);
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

    pub fn upload_operator_avatar(&mut self, source: std::path::PathBuf, cx: &mut Context<Self>) {
        match crate::operator_avatar::save_operator_avatar(&source) {
            Ok(dest) => {
                self.operator_avatar_path = Some(dest.clone());
                self.operator_avatar_error = None;
                crate::operator_avatar::sync_operator_avatar_global(Some(dest), cx);
                cx.notify();
            }
            Err(err) => {
                self.operator_avatar_error = Some(err);
                cx.notify();
            }
        }
    }

    pub fn remove_operator_avatar(&mut self, cx: &mut Context<Self>) {
        match crate::operator_avatar::remove_operator_avatar() {
            Ok(()) => {
                self.operator_avatar_path = None;
                self.operator_avatar_error = None;
                crate::operator_avatar::sync_operator_avatar_global(None, cx);
                cx.notify();
            }
            Err(err) => {
                self.operator_avatar_error = Some(err);
                cx.notify();
            }
        }
    }

    pub fn select_conversation(&mut self, id: impl Into<String>, cx: &mut Context<Self>) {
        let next = id.into();
        if self.active_conversation_id == next {
            return;
        }
        self.active_conversation_id = next;
        let cached = self.server_identity().and_then(|identity| {
            crate::client::app_cache::load_chats(&identity)
                .conversations
                .remove(&self.active_conversation_id)
        });
        if let Some(cached) = cached {
            self.messages = Arc::new(cached.messages);
            self.has_older_messages = cached.has_older;
            self.messages_loaded = true;
        } else {
            self.messages = Arc::new(Vec::new());
            self.has_older_messages = false;
            self.messages_loaded = false;
        }
        self.pending_optimistic_messages.clear();
        self.loading_older_messages = false;
        self.conversation_state = None;
        self.live_draft = None;
        self.messages_version = self.messages_version.wrapping_add(1);
        self.conv_state_version = self.conv_state_version.wrapping_add(1);
        self.live_draft_version = self.live_draft_version.wrapping_add(1);
        self.last_feed_metadata_refresh = None;
        self.pending_metadata_debounce = false;
        self.feed_error = None;
        self.persist_dev_state();
        self.start_feed(cx);
        cx.notify();
    }

    pub fn load_older_messages(&mut self, cx: &mut Context<Self>) {
        if self.loading_older_messages || !self.has_older_messages {
            return;
        }
        let Some(feed) = self.feed.clone() else {
            return;
        };
        self.loading_older_messages = true;
        cx.notify();
        self.spawn_tokio(
            cx,
            async move { feed.load_older().await },
            |state, result, _| {
                state.loading_older_messages = false;
                if let Err(err) = result {
                    state.last_error = Some(err.message);
                }
            },
        );
    }

    pub fn select_bot(&mut self, id: Option<String>, cx: &mut Context<Self>) {
        let id = id.map(|id| {
            if self.agents.iter().any(|a| a.id == id && a.is_main()) {
                "main".to_owned()
            } else {
                id
            }
        });
        if self.active_bot_id != id {
            self.active_bot_id = id.clone();
            self.start_peer_feed(cx);
            self.persist_dev_state();
            if let Some(bot_id) = id.filter(|id| id != "main") {
                let cached = self.server_identity().and_then(|identity| {
                    crate::client::app_cache::load_chats(&identity)
                        .direct_bots
                        .remove(&bot_id)
                });
                if let Some(cached) = cached {
                    self.direct_bot_messages = cached.messages;
                    self.direct_messages_loaded_for = Some(bot_id.clone());
                } else {
                    self.direct_bot_messages.clear();
                    self.direct_messages_loaded_for = None;
                }
                self.direct_messages_version = self.direct_messages_version.wrapping_add(1);
                self.pending_optimistic_direct_messages.clear();
                self.refresh_direct_bot_messages(bot_id, cx);
            } else {
                self.refresh_team_activity(cx);
            }
            self.refresh_work(cx);
            self.refresh_telegram(cx);
            cx.notify();
        }
    }

    fn active_peer_bot_id(&self) -> Option<String> {
        self.active_bot_id
            .as_deref()
            .filter(|id| *id != "main")
            .map(str::to_owned)
    }

    /// What a new connection loads: what the app sidebar shows on every page (bots and their
    /// last messages, chats for search, quota rings, Needs you, a stopped move) and the open
    /// page's own data. Other pages load when they open ([`Self::navigate`]); Spaces and their
    /// file trees when Spaces opens or something asks for them ([`Self::ensure_spaces`]).
    fn load_visible(&mut self, cx: &mut Context<Self>) {
        self.refresh_agents(cx);
        self.refresh_conversations(cx);
        self.refresh_team_activity(cx);
        self.refresh_capabilities(cx);
        self.refresh_usage(cx);
        self.refresh_work(cx);
        self.refresh_hand_over(cx);
        match self.active_section {
            NavSection::Chat => {
                if let Some(bot_id) = self.active_peer_bot_id() {
                    self.refresh_direct_bot_messages(bot_id, cx);
                }
                self.refresh_telegram(cx);
                self.refresh_setup_catalog(cx);
            }
            NavSection::Spaces | NavSection::Groups => self.refresh_spaces(cx),
            NavSection::Settings => self.refresh_setup_catalog(cx),
            NavSection::Brain => self.load_brain(cx),
            NavSection::Board | NavSection::Channels => {}
        }
    }

    /// Loads Spaces once for a part outside the Spaces page that needs them (@ in the chat box,
    /// a group's Space picker). The Spaces page reloads them each time it opens.
    pub fn ensure_spaces(&mut self, cx: &mut Context<Self>) {
        if self.spaces_requested || self.api.is_none() {
            return;
        }
        self.spaces_requested = true;
        self.refresh_spaces(cx);
    }

    /// Whether a part that hasn't had its first answer (`loaded` false) holds its skeleton: the
    /// server is starting or answering. A failed or stopped server sends nothing, so the part
    /// keeps its plain state rather than a skeleton that never resolves.
    pub fn awaiting_first_answer(&self, loaded: bool) -> bool {
        !loaded
            && matches!(
                self.server_status,
                ServerStatus::Starting | ServerStatus::Ready(_)
            )
    }

    /// Whether the open chat (Home's, or a bot's direct chat) has had its first answer, so an
    /// empty chat shows its empty state rather than a skeleton.
    pub fn chat_history_loaded(&self) -> bool {
        match self.active_peer_bot_id() {
            None => self.messages_loaded,
            Some(bot_id) => self.direct_messages_loaded_for.as_deref() == Some(bot_id.as_str()),
        }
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
        self.refresh_hand_over(cx);
    }

    /// Forces a fresh reload of provider profiles and model catalogs (e.g. after saving keys).
    pub fn force_refresh_setup_catalog(&mut self, cx: &mut Context<Self>) {
        self.setup_catalog_loaded_at = None;
        self.refresh_setup_catalog(cx);
    }

    /// Asks again for the catalogs that did not come.
    pub fn retry_provider_models(&mut self, cx: &mut Context<Self>) {
        if self.api.is_some() {
            self.failed_provider_models.clear();
            self.force_refresh_setup_catalog(cx);
            cx.notify();
        }
    }

    pub fn setup_catalog_loading(&self) -> bool {
        self.setup_catalog_loading
    }

    /// Loads provider profiles and each one's model catalog; failed catalog fetches are
    /// recorded so the picker shows an error state rather than spinning on "Loading models…".
    pub fn refresh_setup_catalog(&mut self, cx: &mut Context<Self>) {
        if self.setup_catalog_loading {
            return;
        }
        if let Some(loaded_at) = self.setup_catalog_loaded_at
            && loaded_at.elapsed() < SETUP_CATALOG_TTL
            && !self.provider_profiles.is_empty()
        {
            return;
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        let conn_gen = self.connection_generation;
        self.setup_catalog_loading = true;
        self.spawn_tokio(
            cx,
            async move {
                let profiles = api.list_profiles().await?;
                let results = futures::future::join_all(profiles.iter().map(|profile| {
                    let api = Arc::clone(&api);
                    let id = profile.id.clone();
                    async move {
                        let res = api.list_provider_models(&id).await;
                        (id, res)
                    }
                }))
                .await;
                let mut models = HashMap::new();
                let mut failed = HashSet::new();
                for (id, res) in results {
                    match res {
                        Ok(list) => {
                            models.insert(id, list);
                        }
                        Err(_) => {
                            failed.insert(id);
                        }
                    }
                }
                Ok::<_, crate::client::ApiError>((profiles, models, failed))
            },
            move |state, result, _| {
                if state.connection_generation != conn_gen {
                    return;
                }
                state.setup_catalog_loading = false;
                if let Ok((profiles, mut models, mut failed)) = result {
                    // Keep previously cached model catalogs if a single provider transiently fails.
                    failed.retain(|id| {
                        if let Some(prev) = state.provider_models.get(id) {
                            models.insert(id.clone(), prev.clone());
                            false
                        } else {
                            true
                        }
                    });
                    if let Some(identity) = state.server_identity() {
                        let cached_profiles = profiles.clone();
                        let cached_models = models.clone();
                        let rt = state.runtime().clone();
                        crate::client::app_cache::update_workspace(&identity, rt.handle(), |ws| {
                            ws.provider_profiles = Some(cached_profiles);
                            ws.provider_models = cached_models;
                        });
                    }
                    state.provider_profiles = profiles;
                    state.provider_models = models;
                    state.failed_provider_models = failed;
                    state.setup_catalog_loaded_at = Some(std::time::Instant::now());
                } else {
                    // Nothing new came: what is still missing has failed, and is not on its way.
                    let missing = state.provider_profiles.iter().map(|p| &p.id);
                    let missing = missing.filter(|id| !state.provider_models.contains_key(*id));
                    state.failed_provider_models.extend(missing.cloned());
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
            self.agents_version = self.agents_version.wrapping_add(1);
            self.sync_roster_agents_global(cx);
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

    /// Apply the confirmed bot name and discard older roster reads.
    pub(crate) fn apply_bot_name(&mut self, updated: AgentSummary, cx: &mut Context<Self>) {
        self.roster_edit_generation = self.roster_edit_generation.wrapping_add(1);
        if let Some(agent) = self.agents.iter_mut().find(|agent| agent.id == updated.id) {
            agent.name = updated.name;
        } else {
            self.agents.push(updated);
        }
        self.agents_version = self.agents_version.wrapping_add(1);
        self.sync_roster_agents_global(cx);
        self.refresh_agents(cx);
        cx.notify();
    }

    /// Apply a confirmed personality and discard roster reads issued before the save.
    pub(crate) fn apply_bot_personality(&mut self, updated: AgentSummary, cx: &mut Context<Self>) {
        self.roster_edit_generation = self.roster_edit_generation.wrapping_add(1);
        if let Some(agent) = self.agents.iter_mut().find(|a| a.id == updated.id) {
            agent.system_prompt = updated.system_prompt;
        } else {
            self.agents.push(updated);
        }
        self.agents_version = self.agents_version.wrapping_add(1);
        self.sync_roster_agents_global(cx);
        self.refresh_agents(cx);
        cx.notify();
    }

    /// Persists one full avatar specification, keeping the target stable across selection changes.
    pub fn update_bot_avatar(
        &mut self,
        bot_id: String,
        avatar: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        if self.avatar_saving.is_some() {
            return;
        }
        let Some(api) = self.api.clone() else {
            self.avatar_error = Some((bot_id, "Not connected to a server".to_owned()));
            cx.notify();
            return;
        };
        self.avatar_saving = Some(bot_id.clone());
        self.avatar_error = None;
        self.roster_edit_generation = self.roster_edit_generation.wrapping_add(1);
        let conn_gen = self.connection_generation;
        cx.notify();
        let target = bot_id.clone();
        self.spawn_tokio(
            cx,
            async move { api.update_agent_avatar(&bot_id, &avatar).await },
            move |state, result, cx| {
                if state.connection_generation != conn_gen {
                    return;
                }
                state.avatar_saving = None;
                state.roster_edit_generation = state.roster_edit_generation.wrapping_add(1);
                match result {
                    Ok(updated) if updated.id == target => {
                        if let Some(agent) =
                            state.agents.iter_mut().find(|agent| agent.id == target)
                        {
                            agent.avatar = updated.avatar;
                            state.agents_version = state.agents_version.wrapping_add(1);
                            state.sync_roster_agents_global(cx);
                        }
                    }
                    Ok(_) => {
                        state.avatar_error =
                            Some((target, "Server returned a different bot".to_owned()));
                    }
                    Err(err) => state.avatar_error = Some((target, err.message)),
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
        self.work_generation = self.work_generation.wrapping_add(1);
        let generation = self.work_generation;
        self.spawn_tokio(
            cx,
            async move {
                let (tasks_res, attention_res, pulls_res) = tokio::join!(
                    api.list_tasks(),
                    api.get_attention(),
                    api.task_pull_requests()
                );
                let tasks = tasks_res?;
                // Attention only feeds Dino's list; a missing route leaves it empty.
                let attention = attention_res.map(|a| a.items).unwrap_or_default();
                // Pull request status only adds to cards; a failure keeps the last one.
                Ok::<_, crate::client::ApiError>((tasks, attention, pulls_res.ok()))
            },
            move |state, result, _| {
                if generation != state.work_generation {
                    return;
                }
                state.work_loaded = true;
                match result {
                    Ok((tasks, attention, pulls)) => {
                        if let Some(identity) = state.server_identity() {
                            let cached_tasks = tasks.items.clone();
                            let cached_purged = tasks.purged;
                            let cached_attention = attention.clone();
                            let rt = state.runtime().clone();
                            crate::client::app_cache::update_workspace(
                                &identity,
                                rt.handle(),
                                |ws| {
                                    ws.bot_tasks = Some(cached_tasks);
                                    ws.purged_tasks = Some(cached_purged);
                                    ws.attention_items = Some(cached_attention);
                                },
                            );
                        }
                        state.purged_tasks = tasks.purged;
                        state.bot_tasks = tasks.items;
                        state.attention_items = attention;
                        if let Some(pulls) = pulls {
                            state.board_pulls = pulls;
                        }
                        state.work_error = None;
                        // The dialog closes once its task is gone from the board.
                        if board_open_task(&state.bot_tasks, state.board_task_id.as_deref())
                            .is_none()
                        {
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
        let bot_id = self
            .active_bot_id
            .clone()
            .unwrap_or_else(|| "main".to_owned());
        let conn_gen = self.connection_generation;
        self.spawn_tokio(
            cx,
            {
                let bot_id = bot_id.clone();
                async move { api.get_agent_telegram(&bot_id).await }
            },
            // One failed read keeps the last known status instead of falling back to "Connect".
            move |state, result, _| {
                if state.connection_generation != conn_gen {
                    return;
                }
                if let Ok(status) = result {
                    if let Some(identity) = state.server_identity() {
                        let cached_id = bot_id.clone();
                        let cached_status = status.clone();
                        let rt = state.runtime().clone();
                        crate::client::app_cache::update_workspace(&identity, rt.handle(), |ws| {
                            ws.telegram_status.insert(cached_id, cached_status);
                        });
                    }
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
                    } else if state.server_status.is_ready() && state.menu_bar == Watch::Icon {
                        state.refresh_agents(cx);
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

    /// Re-polls board tasks every [`BOARD_REFRESH`] while the Board is the open page or the panel
    /// under the menu bar's icon is open (with the bots, which it shows too), the open
    /// Space's tree and presence while Spaces is, presence for an open file page, and
    /// the server's health while it still needs a model provider.
    fn start_board_refresh(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.board_refresh_started, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(BOARD_REFRESH).await;
                let alive = this.update(cx, |state, cx| {
                    let panel_open = state.menu_bar == Watch::Panel;
                    if state.server_status.is_ready() && panel_open {
                        state.refresh_agents(cx);
                    }
                    if state.server_status.is_ready()
                        && (panel_open || state.active_section == NavSection::Board)
                    {
                        state.refresh_work(cx);
                    }
                    if state.server_status.is_ready() && state.active_section == NavSection::Spaces
                    {
                        state.refresh_space_activity(cx);
                        // Files bots made or renamed show without leaving the page.
                        if let Some(id) = state.spaces.current_folder().map(|s| s.id.clone()) {
                            state.load_space_tree(&id, cx);
                        }
                    }
                    if state.server_status.is_ready() {
                        // An open file page shows who is in its file.
                        state.refresh_file_presence(cx);
                        // Needs you counts what waits in every chat, from any page.
                        state.refresh_needs_you(cx);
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

    pub fn refresh_team_activity(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let conn_gen = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.list_team_activity(None, None, 100).await },
            move |state, result, _| {
                if state.connection_generation != conn_gen {
                    return;
                }
                if let Ok(page) = result
                    && state.team_activity != page.items
                {
                    if let Some(identity) = state.server_identity() {
                        let cached = crate::client::app_cache::truncate_tail(
                            page.items.clone(),
                            crate::client::app_cache::MAX_CACHED_TEAM_ACTIVITY,
                        );
                        let rt = state.runtime().clone();
                        crate::client::app_cache::update_workspace(&identity, rt.handle(), |ws| {
                            ws.team_activity = Some(cached);
                        });
                    }
                    state.team_activity = page.items;
                    state.activity_version = state.activity_version.wrapping_add(1);
                }
            },
        );
    }

    pub fn refresh_direct_bot_messages(&mut self, agent_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let target_id = agent_id.clone();
        let conn_gen = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.list_team_activity(Some(&agent_id), None, 50).await },
            move |state, result, _| {
                if state.connection_generation != conn_gen
                    || state.active_bot_id.as_deref() != Some(target_id.as_str())
                {
                    return;
                }
                if state.direct_messages_loaded_for.as_deref() != Some(target_id.as_str()) {
                    state.direct_messages_loaded_for = Some(target_id.clone());
                    state.direct_messages_version = state.direct_messages_version.wrapping_add(1);
                }
                if let Ok(mut page) = result {
                    page.items.sort_by(|a, b| a.created_at.cmp(&b.created_at));
                    let legacy_ids = legacy_operator_board_wake_ids(page.items.iter());
                    let preview_update = if let Some(latest_direct) =
                        page.items.iter().rfind(|item| {
                            is_visible_peer_chat_item(item, &legacy_ids)
                                && (is_human(&item.from_agent) || is_human(&item.to_agent))
                        }) {
                        state
                            .peer_direct_previews
                            .insert(target_id.clone(), latest_direct.clone());
                        Some(latest_direct.clone())
                    } else {
                        state.peer_direct_previews.remove(&target_id);
                        None
                    };
                    if let Some(identity) = state.server_identity() {
                        let rt = state.runtime().clone();
                        let cached_bot = target_id.clone();
                        let cached_messages = page.items.clone();
                        crate::client::app_cache::update_chats(&identity, rt.handle(), |chats| {
                            chats.put_direct_bot(cached_bot, cached_messages);
                        });
                        let preview_bot = target_id.clone();
                        crate::client::app_cache::update_workspace(&identity, rt.handle(), |ws| {
                            match preview_update {
                                Some(msg) => {
                                    ws.peer_direct_previews.insert(preview_bot, msg);
                                }
                                None => {
                                    ws.peer_direct_previews.remove(&preview_bot);
                                }
                            }
                        });
                    }
                    let merged = state.apply_optimistic_to_direct_messages(&target_id, page.items);
                    if state.direct_bot_messages != merged {
                        state.direct_bot_messages = merged;
                        state.direct_messages_version =
                            state.direct_messages_version.wrapping_add(1);
                    }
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
                        crate::client::app_cache::update_workspace(&identity, rt.handle(), |ws| {
                            ws.capabilities = Some(cached);
                        });
                    }
                    state.capabilities = Some(caps);
                }
            },
        );
    }

    pub fn refresh_conversations(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let conn_gen = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.list_conversations().await },
            move |state, result, cx| match result {
                _ if state.connection_generation != conn_gen => {}
                Ok(mut resp) => {
                    // Paired DMs are answered on Telegram. Home owns its own composer and feed.
                    resp.items
                        .retain(|c| !matches!(c.source.as_str(), "telegram_dm" | "desktop_peer"));
                    let resolved = ConversationSelection::resolve(
                        Some(&state.active_conversation_id),
                        &resp.items,
                    );
                    let changed = resolved != state.active_conversation_id;
                    if let Some(identity) = state.server_identity() {
                        let cached = resp.items.clone();
                        let rt = state.runtime().clone();
                        crate::client::app_cache::update_workspace(&identity, rt.handle(), |ws| {
                            ws.conversations = Some(cached);
                        });
                    }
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
        let conn_gen = self.connection_generation;
        let edit_generation = self.roster_edit_generation;
        self.spawn_tokio(
            cx,
            async move {
                let (agents_res, main_res) = tokio::join!(api.list_agents(), api.get_main_agent());
                let mut agents = agents_res?.items;
                // Older servers omit Main from the list; fetch it separately as a fallback.
                if !agents.iter().any(|a| a.is_main())
                    && let Ok(main) = main_res
                {
                    agents.insert(0, main);
                }
                sort_agents_list(&mut agents);
                Ok::<_, crate::client::ApiError>(agents)
            },
            move |state, result, cx| {
                if state.connection_generation != conn_gen
                    || state.roster_edit_generation != edit_generation
                {
                    return;
                }
                // A failure ends the skeleton too: the error shows in the status card.
                if !state.agents_loaded {
                    state.agents_loaded = true;
                    state.agents_version = state.agents_version.wrapping_add(1);
                }
                match result {
                    Ok(agents) => {
                        if let Some(identity) = state.server_identity() {
                            let cached = agents.clone();
                            let rt = state.runtime().clone();
                            crate::client::app_cache::update_workspace(
                                &identity,
                                rt.handle(),
                                |ws| {
                                    ws.agents = Some(cached);
                                },
                            );
                        }
                        if state.agents != agents {
                            state.agents = agents;
                            state.agents_version = state.agents_version.wrapping_add(1);
                            state.sync_roster_agents_global(cx);
                        }
                    }
                    Err(err) => {
                        if state.agents.is_empty() {
                            state.last_error = Some(err.message);
                        }
                    }
                }
            },
        );
    }

    pub fn refresh_usage(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.usage_request = self.usage_request.wrapping_add(1);
        let request = self.usage_request;
        let generation = self.connection_generation;
        self.spawn_tokio(
            cx,
            async move { api.get_provider_usage().await },
            move |state, result, _| {
                if generation != state.connection_generation || request != state.usage_request {
                    return;
                }
                match result {
                    Ok(usage) => {
                        if let Some(identity) = state.server_identity() {
                            let cached = usage.clone();
                            let rt = state.runtime().clone();
                            crate::client::settings_cache::update_entry(
                                &identity,
                                rt.handle(),
                                |entry| {
                                    entry.subscriptions = Some(cached);
                                },
                            );
                        }
                        state.subscriptions = usage;
                    }
                    Err(err) => {
                        eprintln!("warning: failed to refresh subscription usage: {err}");
                        if err.status_code != Some(404) && state.last_error.is_none() {
                            state.last_error = Some(err.message);
                        }
                    }
                }
            },
        );
    }

    pub fn send_message(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        let message = text.into();
        if let Some(bot_id) = self.active_peer_bot_id() {
            let Some(api) = self.api.clone() else {
                return;
            };
            if message.trim().is_empty() {
                return;
            }
            let target_bot = bot_id.clone();
            let peer_feed = self.peer_feed.clone();
            let optimistic_id = format!("optimistic-{}", uuid::Uuid::new_v4());
            let optimistic_msg = TeamMessage {
                id: optimistic_id.clone(),
                from_agent: "operator".to_owned(),
                to_agent: target_bot.clone(),
                content: message.clone(),
                read: true,
                created_at: chrono::Utc::now().to_rfc3339(),
                state: "pending".to_owned(),
                reply_to_message_id: None,
                failure_reason: None,
                kind: None,
                mission_id: None,
                loop_id: None,
                rich_content: None,
            };
            self.pending_optimistic_direct_messages
                .push(OptimisticDirectMessage {
                    bot_id: target_bot.clone(),
                    base_len: self.server_direct_message_count(),
                    message: optimistic_msg.clone(),
                });
            self.direct_bot_messages.push(optimistic_msg);
            self.direct_messages_version = self.direct_messages_version.wrapping_add(1);
            cx.notify();
            self.spawn_tokio(
                cx,
                async move {
                    let res = api.assign_agent_work(&bot_id, &message).await?;
                    if let Some(feed) = peer_feed {
                        feed.refresh().await;
                    }
                    Ok::<_, crate::client::ApiError>(res)
                },
                move |state, result, cx| match result {
                    Ok(_) => {
                        state.refresh_direct_bot_messages(target_bot, cx);
                        state.refresh_team_activity(cx);
                        state.refresh_agents(cx);
                    }
                    Err(err) => {
                        state.remove_optimistic_direct_message(&optimistic_id, cx);
                        state.last_error = Some(err.message);
                    }
                },
            );
            return;
        }
        self.send_to_main(message, |_, _, _| {}, cx);
    }

    /// Sends `message` to Dino in the conversation Home holds. `done` says whether the server
    /// has it.
    pub(crate) fn send_to_main(
        &mut self,
        message: String,
        done: impl FnOnce(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone().filter(|_| !message.trim().is_empty()) else {
            done(self, false, cx);
            return;
        };
        let conversation_id = self.active_conversation_id.clone();
        let steering = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .filter(|r| r.is_active())
            .map(|r| ChatSteering::new(&r.id));
        let feed = self.feed.clone();

        let optimistic_id = format!("optimistic-{}", uuid::Uuid::new_v4());
        let optimistic_msg = ChatMessage {
            id: optimistic_id.clone(),
            role: crate::models::ChatRole::User,
            content: message.clone(),
            tool_calls: None,
            rich_content: None,
            thinking: None,
            created_at: Some(chrono::Utc::now().to_rfc3339()),
            trace_id: None,
        };
        self.pending_optimistic_messages.push(OptimisticMessage {
            conversation_id: conversation_id.clone(),
            base_len: self.server_message_count(),
            message: optimistic_msg.clone(),
        });
        let mut next = (*self.messages).clone();
        next.push(optimistic_msg);
        self.messages = Arc::new(next);
        self.messages_version = self.messages_version.wrapping_add(1);
        cx.notify();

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
            move |state, result, cx| {
                let sent = result.is_ok();
                if let Err(err) = result {
                    state.remove_optimistic_message(&optimistic_id, cx);
                    // No model to run on: the connect panel in place of the chat box says so,
                    // not an error card.
                    let no_model = err.code.as_deref() == Some("provider_error");
                    if no_model {
                        state.refresh_health(cx);
                    }
                    if !(no_model && state.needs_model_provider()) {
                        state.last_error = Some(err.message);
                    }
                }
                done(state, sent, cx);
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
        let feed = if self.active_peer_bot_id().is_some() {
            self.peer_feed.clone()
        } else {
            self.feed.clone()
        };
        self.spawn_tokio(
            cx,
            async move {
                let res = api.answer_chat_input(&request_id, values).await?;
                if let Some(feed) = feed {
                    feed.refresh().await;
                }
                Ok::<_, crate::client::ApiError>(res)
            },
            |state, result, cx| {
                if let Err(err) = result {
                    state.last_error = Some(err.message);
                }
                state.refresh_needs_you(cx);
            },
        );
    }

    pub fn open_external_url(&mut self, url: &str) {
        if let Err(err) = open::that(url) {
            self.last_error = Some(format!("Failed to open URL: {err}"));
        }
    }

    pub fn shutdown(&mut self) {
        if let Some(session) = self.composer_session.take() {
            crate::client::staging::finish_before_quit();
            if let Err(err) = session.end_session() {
                log::warn!("Could not clean up unused draft files: {err}");
            }
        }
        self.stop_feed();
        self.space_events_task = None;
        if let Some(old_api) = self.api.take() {
            old_api.stop_local_work(crate::models::spaces::FolderSpace::PERSONAL_ID);
        }
        if let Some(handle) = self.client_gateway.take() {
            handle.abort();
        }
        dev_state::flush();
        if let Some(mut child) = self.backend.take() {
            child.stop();
        }
        if self.server_status.is_ready() {
            self.server_status = ServerStatus::Stopped;
        }
    }

    fn stop_feed(&mut self) {
        self.stop_peer_feed();
        if let Some(feed) = self.feed.take() {
            let rt = Arc::clone(&self.runtime);
            rt.spawn(async move {
                feed.stop().await;
            });
        }
    }

    fn stop_peer_feed(&mut self) {
        self.peer_feed_generation = self.peer_feed_generation.wrapping_add(1);
        if let Some(feed) = self.peer_feed.take() {
            self.runtime.spawn(async move { feed.stop().await });
        }
        if self.peer_conversation_state.take().is_some() {
            self.conv_state_version = self.conv_state_version.wrapping_add(1);
        }
    }

    fn start_peer_feed(&mut self, cx: &mut Context<Self>) {
        self.stop_peer_feed();
        let (Some(bot_id), Some(api)) = (self.active_peer_bot_id(), self.api.clone()) else {
            return;
        };
        let conversation = format!("desktop-peer:{bot_id}");
        let generation = self.peer_feed_generation;
        let (feed, mut rx) = ConversationFeed::start(&self.runtime, api, conversation.clone());
        let refresh = Arc::clone(&feed);
        self.runtime.spawn(async move { refresh.refresh().await });
        self.peer_feed = Some(feed);
        cx.spawn(async move |this, cx| {
            while let Some(snapshot) = rx.recv().await {
                if this
                    .update(cx, |state, cx| {
                        if state.apply_peer_feed_snapshot(snapshot, &bot_id, generation) {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_peer_feed_snapshot(
        &mut self,
        snapshot: FeedSnapshot,
        bot_id: &str,
        generation: u64,
    ) -> bool {
        let conversation = format!("desktop-peer:{bot_id}");
        if self.peer_feed_generation != generation
            || self.active_peer_bot_id().as_deref() != Some(bot_id)
            || snapshot.conversation_id != conversation
        {
            return false;
        }
        let Some(mut next) = snapshot.state else {
            return false;
        };
        // Refuse a misplaced request even if a server returns it on this feed.
        next.pending_input_requests.retain(|request| {
            request.conversation_id.as_deref() == Some(conversation.as_str())
                && request.agent_id.as_deref() == Some(bot_id)
        });
        if self.peer_conversation_state.as_ref() == Some(&next) {
            return false;
        }
        self.peer_conversation_state = Some(next);
        self.conv_state_version = self.conv_state_version.wrapping_add(1);
        true
    }

    pub(crate) fn refresh_selected_input_requests(&self) {
        let feed = if self.active_peer_bot_id().is_some() {
            self.peer_feed.clone()
        } else {
            self.feed.clone()
        };
        if let Some(feed) = feed {
            self.runtime.spawn(async move { feed.refresh().await });
        }
    }

    pub(crate) fn selected_input_scope(&self) -> Option<String> {
        if let Some(bot) = self.active_peer_bot_id() {
            self.peer_conversation_state.as_ref()?;
            Some(format!("desktop-peer:{bot}"))
        } else {
            self.conversation_state.as_ref()?;
            Some(self.active_conversation_id.clone())
        }
    }

    pub(crate) fn selected_input_requests(&self) -> &[crate::models::InputRequest] {
        let state = if self.active_peer_bot_id().is_some() {
            self.peer_conversation_state.as_ref()
        } else {
            self.conversation_state.as_ref()
        };
        state.map_or(&[], |state| state.pending_input_requests.as_slice())
    }

    fn refresh_feed_metadata(&mut self, cx: &mut Context<Self>) {
        self.refresh_agents(cx);
        self.refresh_work(cx);
        self.refresh_conversations(cx);
        self.refresh_team_activity(cx);
        if let Some(bot_id) = self.active_peer_bot_id() {
            self.refresh_direct_bot_messages(bot_id, cx);
        }
    }

    fn start_feed(&mut self, cx: &mut Context<Self>) {
        if let Some(feed) = self.feed.take() {
            self.runtime.spawn(async move { feed.stop().await });
        }
        let Some(api) = self.api.clone() else {
            return;
        };
        self.feed_generation = self.feed_generation.wrapping_add(1);
        let feed_gen = self.feed_generation;
        self.pending_metadata_debounce = false;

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
                    let outcome = state.apply_feed_snapshot_outcome(snapshot);
                    match outcome.refresh {
                        SnapshotMetadataRefresh::Immediate => {
                            state.pending_metadata_debounce = false;
                            state.last_feed_metadata_refresh = Some(std::time::Instant::now());
                            state.refresh_feed_metadata(cx);
                        }
                        SnapshotMetadataRefresh::Debounced => {
                            let elapsed_ready = state
                                .last_feed_metadata_refresh
                                .is_none_or(|t| t.elapsed() >= FEED_METADATA_COOLDOWN);
                            if elapsed_ready {
                                state.pending_metadata_debounce = false;
                                state.last_feed_metadata_refresh = Some(std::time::Instant::now());
                                state.refresh_feed_metadata(cx);
                            } else if !state.pending_metadata_debounce {
                                state.pending_metadata_debounce = true;
                                let wait_for = state
                                    .last_feed_metadata_refresh
                                    .map(|t| FEED_METADATA_COOLDOWN.saturating_sub(t.elapsed()))
                                    .unwrap_or(FEED_METADATA_COOLDOWN);
                                cx.spawn(async move |this, cx| {
                                    cx.background_executor().timer(wait_for).await;
                                    let _ = this.update(cx, |state, cx| {
                                        if state.feed_generation == feed_gen
                                            && state.pending_metadata_debounce
                                        {
                                            state.pending_metadata_debounce = false;
                                            state.last_feed_metadata_refresh =
                                                Some(std::time::Instant::now());
                                            state.refresh_feed_metadata(cx);
                                        }
                                    });
                                })
                                .detach();
                            }
                        }
                        SnapshotMetadataRefresh::None => {}
                    }
                    if outcome.notify {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn server_message_count(&self) -> usize {
        self.messages
            .iter()
            .filter(|m| !m.id.starts_with("optimistic-"))
            .count()
    }

    fn server_direct_message_count(&self) -> usize {
        self.direct_bot_messages
            .iter()
            .filter(|m| !m.id.starts_with("optimistic-"))
            .count()
    }

    fn apply_optimistic_to_snapshot(
        &mut self,
        conversation_id: &str,
        snapshot_messages: Arc<Vec<ChatMessage>>,
    ) -> Arc<Vec<ChatMessage>> {
        let mut matched = vec![false; snapshot_messages.len()];
        let mut kept = Vec::with_capacity(self.pending_optimistic_messages.len());
        let mut min_next_base_len: usize = 0;
        for mut opt in std::mem::take(&mut self.pending_optimistic_messages) {
            if opt.conversation_id != conversation_id {
                kept.push(opt);
                continue;
            }
            let effective_base = opt.base_len.max(min_next_base_len);
            let target = opt.message.content.trim();
            if let Some((idx, _)) = snapshot_messages
                .iter()
                .enumerate()
                .skip(effective_base)
                .find(|(idx, m)| {
                    !matched[*idx]
                        && m.role == crate::models::ChatRole::User
                        && m.content.trim() == target
                })
            {
                matched[idx] = true;
                min_next_base_len = min_next_base_len.max(idx + 1);
            } else {
                opt.base_len = effective_base;
                kept.push(opt);
            }
        }
        self.pending_optimistic_messages = kept;
        let pending: Vec<ChatMessage> = self
            .pending_optimistic_messages
            .iter()
            .filter(|opt| opt.conversation_id == conversation_id)
            .map(|opt| opt.message.clone())
            .collect();
        if pending.is_empty() {
            return snapshot_messages;
        }
        let mut merged = (*snapshot_messages).clone();
        merged.extend(pending);
        Arc::new(merged)
    }

    fn apply_optimistic_to_direct_messages(
        &mut self,
        bot_id: &str,
        mut items: Vec<TeamMessage>,
    ) -> Vec<TeamMessage> {
        let mut matched = vec![false; items.len()];
        let mut kept = Vec::with_capacity(self.pending_optimistic_direct_messages.len());
        let mut min_next_base_len: usize = 0;
        for mut opt in std::mem::take(&mut self.pending_optimistic_direct_messages) {
            if opt.bot_id != bot_id {
                kept.push(opt);
                continue;
            }
            let effective_base = opt.base_len.max(min_next_base_len);
            let target = opt.message.content.trim();
            if let Some((idx, _)) =
                items
                    .iter()
                    .enumerate()
                    .skip(effective_base)
                    .find(|(idx, m)| {
                        !matched[*idx]
                            && is_human(&m.from_agent)
                            && m.to_agent == bot_id
                            && m.content.trim() == target
                    })
            {
                matched[idx] = true;
                min_next_base_len = min_next_base_len.max(idx + 1);
            } else {
                opt.base_len = effective_base;
                kept.push(opt);
            }
        }
        self.pending_optimistic_direct_messages = kept;
        items.extend(
            self.pending_optimistic_direct_messages
                .iter()
                .filter(|opt| opt.bot_id == bot_id)
                .map(|opt| opt.message.clone()),
        );
        items
    }

    fn remove_optimistic_message(&mut self, optimistic_id: &str, cx: &mut Context<Self>) {
        self.pending_optimistic_messages
            .retain(|opt| opt.message.id != optimistic_id);
        if self.messages.iter().any(|m| m.id == optimistic_id) {
            let filtered: Vec<ChatMessage> = self
                .messages
                .iter()
                .filter(|m| m.id != optimistic_id)
                .cloned()
                .collect();
            self.messages = Arc::new(filtered);
            self.messages_version = self.messages_version.wrapping_add(1);
            cx.notify();
        }
    }

    fn remove_optimistic_direct_message(&mut self, optimistic_id: &str, cx: &mut Context<Self>) {
        self.pending_optimistic_direct_messages
            .retain(|opt| opt.message.id != optimistic_id);
        let before = self.direct_bot_messages.len();
        self.direct_bot_messages.retain(|m| m.id != optimistic_id);
        if self.direct_bot_messages.len() != before {
            self.direct_messages_version = self.direct_messages_version.wrapping_add(1);
            cx.notify();
        }
    }

    fn apply_feed_snapshot_outcome(&mut self, snapshot: FeedSnapshot) -> FeedApplyOutcome {
        if snapshot.conversation_id != self.active_conversation_id {
            return FeedApplyOutcome {
                refresh: SnapshotMetadataRefresh::None,
                notify: false,
            };
        }
        let prev_len = self.messages.len();
        let loaded_changed = snapshot.loaded && !self.messages_loaded;
        self.messages_loaded |= snapshot.loaded;
        if loaded_changed {
            // The transcript's cache keys on the version: the skeleton gives way.
            self.messages_version = self.messages_version.wrapping_add(1);
        }
        // Keep hydrated cached messages visible while ConversationFeed finishes its initial sync.
        let keep_cached_until_synced = self.messages_loaded && !snapshot.loaded;
        let next_messages = if keep_cached_until_synced {
            Arc::clone(&self.messages)
        } else {
            self.apply_optimistic_to_snapshot(&snapshot.conversation_id, snapshot.messages.clone())
        };
        let messages_changed =
            !Arc::ptr_eq(&self.messages, &next_messages) && *self.messages != *next_messages;
        let prev_run_active = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .is_some_and(ConversationRun::is_active);
        let prev_run = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .map(|r| (r.id.clone(), r.state.clone()));

        if messages_changed {
            self.messages = next_messages;
            self.messages_version = self.messages_version.wrapping_add(1);
        }
        if snapshot.loaded
            && let Some(identity) = self.server_identity()
        {
            let server_msgs: Vec<ChatMessage> = snapshot
                .messages
                .iter()
                .filter(|m| !m.id.starts_with("optimistic-"))
                .cloned()
                .collect();
            let conv_id = snapshot.conversation_id.clone();
            let has_older = snapshot.has_older;
            let rt = self.runtime().clone();
            crate::client::app_cache::update_chats(&identity, rt.handle(), |chats| {
                chats.put_conversation(conv_id, server_msgs, has_older);
            });
        }

        let older_changed = if keep_cached_until_synced {
            false
        } else {
            let changed = self.has_older_messages != snapshot.has_older
                || self.loading_older_messages != snapshot.loading_older;
            self.has_older_messages = snapshot.has_older;
            self.loading_older_messages = snapshot.loading_older;
            changed
        };

        let state_changed = if snapshot.state.is_some() && self.conversation_state != snapshot.state
        {
            self.conversation_state = snapshot.state;
            self.conv_state_version = self.conv_state_version.wrapping_add(1);
            true
        } else {
            false
        };

        let live_draft_changed = self.live_draft != snapshot.live_draft;
        if live_draft_changed {
            self.live_draft = snapshot.live_draft;
            self.live_draft_version = self.live_draft_version.wrapping_add(1);
        }

        let connected_changed = self.feed_connected != snapshot.connected;
        self.feed_connected = snapshot.connected;
        let error_changed = self.feed_error != snapshot.error;
        self.feed_error = snapshot.error;
        let failed_changed = if let Some(failed) = snapshot.failed_runs.into_iter().last() {
            self.last_error = failed
                .error
                .or_else(|| Some(format!("Run {} failed", failed.id)));
            true
        } else {
            false
        };

        let next_run_active = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .is_some_and(ConversationRun::is_active);
        let next_run = self
            .conversation_state
            .as_ref()
            .and_then(|s| s.active_run.as_ref())
            .map(|r| (r.id.clone(), r.state.clone()));
        let len_or_ptr_changed = messages_changed || self.messages.len() != prev_len;
        let run_changed = prev_run != next_run;

        FeedApplyOutcome {
            refresh: classify_snapshot_metadata_refresh(
                prev_run_active,
                next_run_active,
                len_or_ptr_changed,
                run_changed,
            ),
            notify: len_or_ptr_changed
                || loaded_changed
                || state_changed
                || live_draft_changed
                || connected_changed
                || error_changed
                || failed_changed
                || older_changed,
        }
    }

    #[cfg(test)]
    fn apply_feed_snapshot(&mut self, snapshot: FeedSnapshot) -> bool {
        self.apply_feed_snapshot_outcome(snapshot).refresh != SnapshotMetadataRefresh::None
    }
}

struct FeedApplyOutcome {
    refresh: SnapshotMetadataRefresh,
    notify: bool,
}

/// Connects to a remote server and, for a saved profile that still signs with the operator
/// secret, moves it to a device key of this desktop's own (a failure there keeps the secret).
async fn connect_remote_profile(
    base_url: &str,
    credential: Credential,
    profile_id: Option<String>,
    secret_store: Arc<dyn SecretStore>,
) -> anyhow::Result<(BackendProcess, HealthResponse)> {
    let (mut process, health) = BackendProcess::connect_remote(base_url, credential).await?;
    if let Some(profile_id) = profile_id
        && !process.credential.is_device()
        && health.api_version.unwrap_or(1) >= 2
    {
        match move_to_device_key(
            &process.base_url,
            &process.credential,
            profile_id,
            secret_store,
        )
        .await
        {
            Ok(device) => process.credential = device,
            Err(err) => log::warn!(
                "this desktop keeps signing with the operator secret for {base_url}: {err}"
            ),
        }
    }
    Ok((process, health))
}

/// A remote profile saved before device keys still holds the operator secret. One request signed
/// with it registers a key of this desktop's own, and the secret store then keeps only that key.
/// If the store refuses it, the new key is revoked again so no unused device stays listed.
async fn move_to_device_key(
    base_url: &str,
    operator: &Credential,
    profile_id: String,
    store: Arc<dyn SecretStore>,
) -> Result<Credential, String> {
    let device_name = tokio::task::spawn_blocking(pairing::default_device_name)
        .await
        .map_err(|err| err.to_string())?;
    let device = pairing::register_device_key(base_url, operator, &device_name).await?;
    let stored = device.to_stored();
    let saved = tokio::task::spawn_blocking(move || store.save_secret(&profile_id, &stored))
        .await
        .map_err(|err| err.to_string())?;
    if let Err(err) = saved {
        if let Credential::Device { device_id, .. } = &device {
            let api = ApiClient::with_credential(base_url, operator.clone());
            let path = format!("/api/devices/{}/revoke", ApiClient::path_segment(device_id));
            let _ = api
                .post_json::<serde_json::Value>(&path, Some(&serde_json::json!({})))
                .await;
        }
        return Err(format!(
            "{SECRET_STORE_LABEL} did not take the new key: {err:#}"
        ));
    }
    Ok(device)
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
            plan: Vec::new(),
        }
    }

    #[test]
    fn peer_requests_are_scoped_and_stale_snapshots_are_ignored() {
        let mut state = AppState::new_idle();
        state.active_bot_id = Some("builder".into());
        let make_request = |id: &str, agent: &str, conversation: &str| {
            serde_json::from_value(serde_json::json!({
                "requestId": id, "agentId": agent, "conversationId": conversation,
                "payload": {"spec": {"title": "Continue?", "fields": []}}
            }))
            .unwrap()
        };
        let snapshot = FeedSnapshot {
            conversation_id: "desktop-peer:builder".into(),
            state: Some(ConversationState {
                active_run: None,
                pending_input_requests: vec![
                    make_request("peer", "builder", "desktop-peer:builder"),
                    make_request("other", "reviewer", "desktop-peer:builder"),
                    make_request("main", "builder", "desktop"),
                ],
                epoch_id: None,
            }),
            ..Default::default()
        };
        let generation = state.peer_feed_generation;
        assert!(state.apply_peer_feed_snapshot(snapshot.clone(), "builder", generation));
        assert_eq!(state.selected_input_requests().len(), 1);
        assert_eq!(state.selected_input_requests()[0].request_id, "peer");
        state.active_bot_id = Some("reviewer".into());
        assert!(!state.apply_peer_feed_snapshot(snapshot.clone(), "builder", generation));
        state.stop_peer_feed();
        state.active_bot_id = Some("builder".into());
        assert!(!state.apply_peer_feed_snapshot(snapshot, "builder", generation));
        assert!(state.selected_input_requests().is_empty());
        state.active_bot_id = Some("main".into());
        assert!(state.selected_input_requests().is_empty());
    }

    #[test]
    fn feed_snapshot_marks_refresh_on_new_message_or_run_transition_only() {
        let mut state = AppState::new_idle();
        let conv_id = state.active_conversation_id.clone();

        let initial = FeedSnapshot {
            conversation_id: conv_id.clone(),
            messages: Arc::new(vec![test_message("m1", ChatRole::User, "rename bots")]),
            state: Some(ConversationState {
                active_run: Some(test_run("r1", "running")),
                pending_input_requests: Vec::new(),
                epoch_id: None,
            }),
            live_draft: None,
            loaded: true,
            has_older: false,
            loading_older: false,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        assert!(state.apply_feed_snapshot(initial.clone()));
        assert!(!state.apply_feed_snapshot(initial));

        let completed = FeedSnapshot {
            conversation_id: conv_id,
            messages: Arc::new(vec![
                test_message("m1", ChatRole::User, "rename bots"),
                test_message("m2", ChatRole::Assistant, "done"),
            ]),
            state: Some(ConversationState {
                active_run: Some(test_run("r1", "completed")),
                pending_input_requests: Vec::new(),
                epoch_id: None,
            }),
            live_draft: None,
            loaded: true,
            has_older: false,
            loading_older: false,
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
                epoch_id: None,
            }),
            live_draft: None,
            loaded: true,
            has_older: false,
            loading_older: false,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        assert!(state.apply_feed_snapshot(next_run));

        // Snapshot for a different conversation is ignored without overwriting messages.
        let other_conv = FeedSnapshot {
            conversation_id: "other-conv".to_owned(),
            messages: Arc::new(Vec::new()),
            state: None,
            live_draft: None,
            loaded: true,
            has_older: false,
            loading_older: false,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        assert!(!state.apply_feed_snapshot(other_conv));
        assert_eq!(state.messages.len(), 2);
    }

    #[test]
    fn classify_snapshot_metadata_refresh_distinguishes_terminal_and_mid_turn() {
        // Mid-turn message delta -> debounced.
        assert_eq!(
            classify_snapshot_metadata_refresh(true, true, true, false),
            SnapshotMetadataRefresh::Debounced
        );
        // Active run transitioned to terminal/None -> immediate!
        assert_eq!(
            classify_snapshot_metadata_refresh(true, false, false, true),
            SnapshotMetadataRefresh::Immediate
        );
        assert_eq!(
            classify_snapshot_metadata_refresh(true, false, true, true),
            SnapshotMetadataRefresh::Immediate
        );
        // No change -> none.
        assert_eq!(
            classify_snapshot_metadata_refresh(false, false, false, false),
            SnapshotMetadataRefresh::None
        );
    }

    #[test]
    fn sort_agents_list_places_main_first_and_sorts_peers_case_insensitively() {
        let agent = |id: &str, name: &str| AgentSummary {
            id: id.to_owned(),
            slug: String::new(),
            is_main: false,
            name: name.to_owned(),
            emoji: String::new(),
            workspace: String::new(),
            description: String::new(),
            system_prompt: String::new(),
            rules: None,
            inbox_enabled: false,
            data_capable: false,
            claim_tags: None,
            temperament: None,
            color: None,
            avatar: None,
            team_role: None,
            reports_to: None,
            autopull_paused: false,
            model_tier: None,
            profile_id: None,
            model: None,
            effort: None,
            resolved_model: None,
            model_source: None,
            mood: Default::default(),
            active_task: None,
            activity: None,
            current_step: None,
            pending_inbox_count: 0,
            pending_approval_count: 0,
            last_completed_at: None,
            last_outcome_at: None,
            last_direct_message: None,
        };
        let mut list = vec![
            agent("z", "zeta"),
            agent("b", "Alpha"),
            agent("main", "Dino"),
            agent("a", "alpha"),
        ];
        sort_agents_list(&mut list);
        let ids: Vec<&str> = list.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec!["main", "a", "b", "z"]);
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

    #[test]
    fn live_draft_updates_version_without_triggering_metadata_refresh() {
        let mut state = AppState::new_idle();
        let conv_id = state.active_conversation_id.clone();

        let stream_snap = FeedSnapshot {
            conversation_id: conv_id.clone(),
            messages: state.messages.clone(),
            state: None,
            live_draft: Some(LiveStreamDraft {
                run_id: "r1".to_owned(),
                text: "streaming...".to_owned(),
                thinking: String::new(),
            }),
            loaded: true,
            has_older: false,
            loading_older: false,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        let outcome = state.apply_feed_snapshot_outcome(stream_snap);
        assert!(outcome.notify);
        assert_eq!(outcome.refresh, SnapshotMetadataRefresh::None);
        assert_eq!(state.live_draft_version, 1);
        assert_eq!(
            state.live_draft.as_ref().map(|d| d.text.as_str()),
            Some("streaming...")
        );

        let cleared_snap = FeedSnapshot {
            conversation_id: conv_id,
            messages: Arc::new(vec![test_message(
                "m1",
                ChatRole::Assistant,
                "streaming... done",
            )]),
            state: None,
            live_draft: None,
            loaded: true,
            has_older: false,
            loading_older: false,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        let outcome2 = state.apply_feed_snapshot_outcome(cleared_snap);
        assert!(outcome2.notify);
        assert_eq!(state.live_draft_version, 2);
        assert!(state.live_draft.is_none());
    }

    #[test]
    fn optimistic_message_survives_stale_snapshot_and_reconciles_when_persisted() {
        let mut state = AppState::new_idle();
        let conv_id = state.active_conversation_id.clone();

        state.messages = Arc::new(vec![test_message("m1", ChatRole::User, "hi")]);
        state.pending_optimistic_messages.push(OptimisticMessage {
            conversation_id: conv_id.clone(),
            base_len: state.server_message_count(),
            message: test_message("optimistic-1", ChatRole::User, "hello world"),
        });

        // Stale snapshot (before server persisted "hello world"): optimistic message stays.
        let stale = FeedSnapshot {
            conversation_id: conv_id.clone(),
            messages: Arc::new(vec![test_message("m1", ChatRole::User, "hi")]),
            state: None,
            live_draft: None,
            loaded: true,
            has_older: false,
            loading_older: false,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        state.apply_feed_snapshot_outcome(stale);
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[1].id, "optimistic-1");
        assert_eq!(state.pending_optimistic_messages.len(), 1);

        // Snapshot now contains the persisted user message: optimistic entry is pruned cleanly.
        let persisted = FeedSnapshot {
            conversation_id: conv_id,
            messages: Arc::new(vec![
                test_message("m1", ChatRole::User, "hi"),
                test_message("m2", ChatRole::User, "hello world"),
            ]),
            state: None,
            live_draft: None,
            loaded: true,
            has_older: false,
            loading_older: false,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        state.apply_feed_snapshot_outcome(persisted);
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[1].id, "m2");
        assert!(state.pending_optimistic_messages.is_empty());
    }

    fn test_direct_message(id: &str, from: &str, to: &str, content: &str) -> TeamMessage {
        TeamMessage {
            id: id.to_owned(),
            from_agent: from.to_owned(),
            to_agent: to.to_owned(),
            content: content.to_owned(),
            read: true,
            created_at: "2026-12-26T00:00:00Z".to_owned(),
            state: "pending".to_owned(),
            reply_to_message_id: None,
            failure_reason: None,
            kind: None,
            mission_id: None,
            loop_id: None,
            rich_content: None,
        }
    }

    #[test]
    fn optimistic_message_matches_trimmed_server_content() {
        let mut state = AppState::new_idle();
        let conv_id = state.active_conversation_id.clone();

        state.messages = Arc::new(vec![test_message("m1", ChatRole::User, "hi")]);
        state.pending_optimistic_messages.push(OptimisticMessage {
            conversation_id: conv_id.clone(),
            base_len: state.server_message_count(),
            message: test_message("optimistic-1", ChatRole::User, "  hello  "),
        });

        let persisted = FeedSnapshot {
            conversation_id: conv_id,
            messages: Arc::new(vec![
                test_message("m1", ChatRole::User, "hi"),
                test_message("m2", ChatRole::User, "hello"),
            ]),
            state: None,
            live_draft: None,
            loaded: true,
            has_older: false,
            loading_older: false,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        state.apply_feed_snapshot_outcome(persisted);
        assert_eq!(state.messages.len(), 2);
        assert_eq!(state.messages[1].id, "m2");
        assert!(state.pending_optimistic_messages.is_empty());
    }

    #[test]
    fn duplicate_optimistic_messages_reconcile_one_to_one() {
        let mut state = AppState::new_idle();
        let conv_id = state.active_conversation_id.clone();

        state.messages = Arc::new(vec![test_message("m1", ChatRole::User, "start")]);
        state.pending_optimistic_messages.push(OptimisticMessage {
            conversation_id: conv_id.clone(),
            base_len: state.server_message_count(),
            message: test_message("optimistic-1", ChatRole::User, "ok"),
        });
        state.pending_optimistic_messages.push(OptimisticMessage {
            conversation_id: conv_id.clone(),
            base_len: state.server_message_count(),
            message: test_message("optimistic-2", ChatRole::User, "ok"),
        });

        // First server snapshot persists only the first "ok": second optimistic entry stays.
        let one_persisted = FeedSnapshot {
            conversation_id: conv_id.clone(),
            messages: Arc::new(vec![
                test_message("m1", ChatRole::User, "start"),
                test_message("m2", ChatRole::User, "ok"),
            ]),
            state: None,
            live_draft: None,
            loaded: true,
            has_older: false,
            loading_older: false,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        state.apply_feed_snapshot_outcome(one_persisted.clone());
        assert_eq!(state.messages.len(), 3);
        assert_eq!(state.messages[1].id, "m2");
        assert_eq!(state.messages[2].id, "optimistic-2");
        assert_eq!(state.pending_optimistic_messages.len(), 1);

        // A repeated stale snapshot with only the first "ok" must not prune optimistic-2.
        state.apply_feed_snapshot_outcome(one_persisted);
        assert_eq!(state.messages.len(), 3);
        assert_eq!(state.messages[2].id, "optimistic-2");
        assert_eq!(state.pending_optimistic_messages.len(), 1);

        // Once both are persisted, the second optimistic entry is pruned cleanly.
        let both_persisted = FeedSnapshot {
            conversation_id: conv_id,
            messages: Arc::new(vec![
                test_message("m1", ChatRole::User, "start"),
                test_message("m2", ChatRole::User, "ok"),
                test_message("m3", ChatRole::User, "ok"),
            ]),
            state: None,
            live_draft: None,
            loaded: true,
            has_older: false,
            loading_older: false,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        state.apply_feed_snapshot_outcome(both_persisted);
        assert_eq!(state.messages.len(), 3);
        assert_eq!(state.messages[1].id, "m2");
        assert_eq!(state.messages[2].id, "m3");
        assert!(state.pending_optimistic_messages.is_empty());
    }

    #[test]
    fn optimistic_direct_messages_survive_stale_refresh_and_reconcile_one_to_one() {
        let mut state = AppState::new_idle();
        let bot_id = "reviewer";

        state.direct_bot_messages = vec![test_direct_message("d1", "operator", bot_id, "hi")];
        state
            .pending_optimistic_direct_messages
            .push(OptimisticDirectMessage {
                bot_id: bot_id.to_owned(),
                base_len: state.server_direct_message_count(),
                message: test_direct_message("optimistic-1", "operator", bot_id, "ping"),
            });
        state
            .pending_optimistic_direct_messages
            .push(OptimisticDirectMessage {
                bot_id: bot_id.to_owned(),
                base_len: state.server_direct_message_count(),
                message: test_direct_message("optimistic-2", "operator", bot_id, "ping"),
            });

        // Stale refresh before server writes either message: both optimistic rows stay.
        let stale = state.apply_optimistic_to_direct_messages(
            bot_id,
            vec![test_direct_message("d1", "operator", bot_id, "hi")],
        );
        assert_eq!(stale.len(), 3);
        assert_eq!(stale[1].id, "optimistic-1");
        assert_eq!(stale[2].id, "optimistic-2");

        // Server persists the first "ping": only optimistic-1 is pruned.
        let first_only = state.apply_optimistic_to_direct_messages(
            bot_id,
            vec![
                test_direct_message("d1", "operator", bot_id, "hi"),
                test_direct_message("d2", "operator", bot_id, "ping"),
            ],
        );
        assert_eq!(first_only.len(), 3);
        assert_eq!(first_only[1].id, "d2");
        assert_eq!(first_only[2].id, "optimistic-2");

        // Repeated stale refresh with only d2 still preserves optimistic-2.
        let first_again = state.apply_optimistic_to_direct_messages(
            bot_id,
            vec![
                test_direct_message("d1", "operator", bot_id, "hi"),
                test_direct_message("d2", "operator", bot_id, "ping"),
            ],
        );
        assert_eq!(first_again.len(), 3);
        assert_eq!(first_again[2].id, "optimistic-2");

        // Both persisted: queue clears completely.
        let both = state.apply_optimistic_to_direct_messages(
            bot_id,
            vec![
                test_direct_message("d1", "operator", bot_id, "hi"),
                test_direct_message("d2", "operator", bot_id, "ping"),
                test_direct_message("d3", "operator", bot_id, "ping"),
            ],
        );
        assert_eq!(both.len(), 3);
        assert_eq!(both[2].id, "d3");
        assert!(state.pending_optimistic_direct_messages.is_empty());
    }

    #[test]
    fn unloaded_feed_snapshot_preserves_hydrated_cached_messages() {
        let mut state = AppState::new_idle();
        let conv_id = state.active_conversation_id.clone();
        state.messages = Arc::new(vec![test_message("cached-1", ChatRole::Assistant, "hi")]);
        state.has_older_messages = true;
        state.messages_loaded = true;

        let empty_unloaded = FeedSnapshot {
            conversation_id: conv_id.clone(),
            messages: Arc::new(Vec::new()),
            state: None,
            live_draft: None,
            loaded: false,
            has_older: false,
            loading_older: false,
            connected: false,
            error: None,
            failed_runs: Vec::new(),
        };
        let outcome = state.apply_feed_snapshot_outcome(empty_unloaded);
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].id, "cached-1");
        assert!(state.has_older_messages);
        assert_eq!(outcome.refresh, SnapshotMetadataRefresh::None);

        let synced = FeedSnapshot {
            conversation_id: conv_id,
            messages: Arc::new(vec![test_message("live-1", ChatRole::Assistant, "fresh")]),
            state: None,
            live_draft: None,
            loaded: true,
            has_older: false,
            loading_older: false,
            connected: true,
            error: None,
            failed_runs: Vec::new(),
        };
        state.apply_feed_snapshot_outcome(synced);
        assert_eq!(state.messages.len(), 1);
        assert_eq!(state.messages[0].id, "live-1");
        assert!(!state.has_older_messages);
    }
}
