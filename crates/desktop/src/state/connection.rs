use std::sync::Arc;

use gpui::Context;

use super::app::AppState;
#[cfg(not(target_os = "macos"))]
use super::connect::PendingConnect;
use super::types::{
    ActiveServerInfo, NavSection, REMOTE_SERVERS_ENABLED, ServerIdentity, ServerStatus,
    profile_credential,
};
use crate::client::profiles::{is_loopback_url, save_saved_servers};
use crate::client::{ApiClient, BackendProcess, Credential, SecretStore, ServerKind};
use crate::models::{ConversationSelection, HealthResponse};

/// Connects to a remote server.
pub(super) async fn connect_remote_profile(
    base_url: &str,
    credential: Credential,
    _profile_id: Option<String>,
    _secret_store: Arc<dyn SecretStore>,
) -> anyhow::Result<(BackendProcess, HealthResponse)> {
    BackendProcess::connect_remote(base_url, credential).await
}

impl AppState {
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
        let active_profile = self.saved_servers.active_profile().cloned().and_then(|p| {
            if !REMOTE_SERVERS_ENABLED && p.kind == ServerKind::Remote {
                self.saved_servers
                    .profiles
                    .iter()
                    .find(|candidate| candidate.kind == ServerKind::Local)
                    .cloned()
            } else {
                Some(p)
            }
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
        } else if let Some(profile) = active_profile {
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

    pub(super) fn hydrate_from_app_cache(&mut self, cx: &mut Context<Self>) {
        let Some(identity) = self.server_identity() else {
            return;
        };

        let ws = crate::client::cache::app::load_workspace(&identity);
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

        let chats = crate::client::cache::app::load_chats(&identity);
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

        let spaces = crate::client::cache::app::load_spaces(&identity);
        if !self.spaces.loaded
            && let Some(list) = spaces.spaces
        {
            self.spaces.list = list;
            self.spaces.loaded = true;
            for (id, mut tree) in spaces.trees {
                crate::client::cache::app::restore_hydrated_tree(&mut tree);
                self.spaces
                    .trees
                    .entry(id)
                    .or_insert(crate::models::spaces::Load::Ready(tree));
            }
        }

        let brain = crate::client::cache::app::load_brain(&identity);
        if matches!(self.brain.skills, crate::models::Load::Idle)
            && let Some(val) = brain.skills
        {
            self.brain.skills = crate::models::Load::Ready(val);
        }
    }

    pub(super) fn prepare_server_drafts(
        &mut self,
        previous_server: Option<ServerIdentity>,
        cx: &mut Context<Self>,
    ) {
        if self.server_identity() != previous_server {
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
                        crate::client::cache::sources::DraftStore::default()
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

    pub(super) fn activate_server(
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
        self.board = Default::default();
        self.plugins = Default::default();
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
        self.start_periodic_refresh(cx);
        self.finish_pending_connect();
    }

    pub(crate) fn connection_chooser_visible(&self) -> bool {
        self.show_server_connect
            || (matches!(self.server_status, ServerStatus::Unconfigured)
                && self.active_section != NavSection::Settings)
    }

    #[cfg(target_os = "macos")]
    pub(super) fn poll_local_server(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn reset_server_session_state(&mut self, cx: &mut Context<Self>) {
        self.stop_feed();
        self.space_events_task = None;
        if let Some(old_api) = self.api.take() {
            old_api.stop_local_work(crate::models::spaces::FolderSpace::PERSONAL_ID);
        }
        if let Some(old) = self.backend.take() {
            self.runtime.spawn_blocking(move || drop(old));
        }
        self.connection_generation = self.connection_generation.wrapping_add(1);
        self.board = Default::default();
        self.plugins = Default::default();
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
        self.capabilities = None;
        self.messages = Arc::new(Vec::new());
        self.messages_loaded = false;
        self.pending_optimistic_messages.clear();
        self.has_older_messages = false;
        self.loading_older_messages = false;
        self.direct_bot_messages.clear();
        self.pending_optimistic_direct_messages.clear();
        self.direct_messages_loaded_for = None;
        self.peer_direct_previews.clear();
        self.conversation_state = None;
        self.live_draft = None;
        self.main_status_reveal_at = None;
        self.messages_version = self.messages_version.wrapping_add(1);
        self.agents_version = self.agents_version.wrapping_add(1);
        self.activity_version = self.activity_version.wrapping_add(1);
        self.direct_messages_version = self.direct_messages_version.wrapping_add(1);
        self.conv_state_version = self.conv_state_version.wrapping_add(1);
        self.live_draft_version = self.live_draft_version.wrapping_add(1);
        self.feed_connected = false;
        self.feed_error = None;
        self.last_error = None;
        self.brain = Default::default();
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
}
