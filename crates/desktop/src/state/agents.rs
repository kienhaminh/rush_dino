use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::Context;

use super::app::AppState;
use super::types::{SETUP_CATALOG_TTL, sort_agents_list};
use crate::models::{AgentSetupPatch, AgentSummary};

impl AppState {
    pub(super) fn sync_roster_agents_global(&self, cx: &mut gpui::App) {
        cx.set_global(crate::render::tree::RosterAgentsGlobal(Arc::new(
            self.agents.clone(),
        )));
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
                    crate::client::cache::app::load_chats(&identity)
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
            }
            cx.notify();
        }
    }

    pub(crate) fn active_peer_bot_id(&self) -> Option<String> {
        self.active_bot_id
            .as_deref()
            .filter(|id| *id != "main")
            .map(str::to_owned)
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
                        crate::client::cache::app::update_workspace(&identity, rt.handle(), |ws| {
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

    /// Apply confirmed instructions and discard roster reads issued before the save.
    pub(crate) fn apply_bot_instructions(&mut self, updated: AgentSummary, cx: &mut Context<Self>) {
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
                            crate::client::cache::app::update_workspace(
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
}
