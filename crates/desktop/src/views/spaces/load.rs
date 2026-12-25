//! The Spaces section's reads and actions on [`AppState`]: the Space list, each Space's tree,
//! presence, and the tree edits the Space screen makes.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, LazyLock, Mutex};

use gpui::{Context, EntityId};

use crate::client::{ApiClient, ApiError};
use crate::models::spaces::{FolderSpace, Load, NewFileKind, SpaceTree, TreeError, join_path};
use crate::state::AppState;

type SeqMap<K> = LazyLock<Mutex<HashMap<K, u64>>>;

static LIST_SEQ: SeqMap<EntityId> = LazyLock::new(Mutex::default);
static RELINK_SEQ: SeqMap<EntityId> = LazyLock::new(Mutex::default);
static TREE_SEQ: SeqMap<(EntityId, String)> = LazyLock::new(Mutex::default);
static PRESENCE_SEQ: SeqMap<(EntityId, String)> = LazyLock::new(Mutex::default);
static EDIT_SEQ: SeqMap<(EntityId, String)> = LazyLock::new(Mutex::default);

fn next_seq<K: Eq + Hash>(map: &Mutex<HashMap<K, u64>>, key: K) -> u64 {
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    let entry = guard.entry(key).or_insert(0);
    *entry = entry.wrapping_add(1);
    *entry
}

fn is_latest<K: Eq + Hash>(map: &Mutex<HashMap<K, u64>>, key: &K, seq: u64) -> bool {
    let guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard.get(key).copied() == Some(seq)
}

fn same_client(current: &Option<Arc<ApiClient>>, captured: &Arc<ApiClient>) -> bool {
    current
        .as_ref()
        .is_some_and(|current| Arc::ptr_eq(current, captured))
}

fn path_matches(candidate: &str, target: &str) -> bool {
    candidate == target
        || candidate
            .strip_prefix(target)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn renamed_path(candidate: &str, from: &str, to: &str) -> Option<String> {
    if candidate == from {
        Some(to.to_owned())
    } else {
        candidate
            .strip_prefix(from)
            .and_then(|rest| rest.strip_prefix('/'))
            .map(|rest| format!("{to}/{rest}"))
    }
}

fn message(err: ApiError) -> String {
    err.message
}

/// Converts a space sync error message and relink flag into the `(message, needs_relink)` tuple
/// consumed by `SpacesView::sync_recovery_banner`.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn sync_banner_state(needs_relink: bool, message: Option<&str>) -> Option<(&str, bool)> {
    message
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(|m| (m, needs_relink))
}

fn finish_tree_read(load: &mut Load<SpaceTree, TreeError>, result: Result<SpaceTree, ApiError>) {
    match result {
        Ok(tree) => *load = Load::Ready(tree),
        Err(err) if err.code.as_deref() == Some("space_folder_missing") => {
            *load = Load::Failed(TreeError::FolderMissing);
        }
        // Keep the last known tree or missing-folder state through a temporary outage.
        Err(err)
            if err.retryable
                && matches!(
                    load,
                    Load::Ready(_) | Load::Failed(TreeError::FolderMissing)
                ) => {}
        Err(err) => *load = Load::Failed(TreeError::Other(message(err))),
    }
}

impl AppState {
    /// Subscribes once per active `ApiClient` to local Space filesystem and sync events.
    pub(crate) fn start_space_events(&mut self, cx: &mut Context<Self>) {
        self.space_events_task = None;
        let Some(api) = self.api.clone() else {
            return;
        };
        let mut rx = api.space_events();
        let client = api;
        self.space_events_task = Some(cx.spawn(async move |this, cx| {
            loop {
                match rx.recv().await {
                    Ok(event) => {
                        let Ok(keep) = this.update(cx, |state, cx| {
                            if !same_client(&state.api, &client) {
                                return false;
                            }
                            state.handle_space_event(event, cx);
                            true
                        }) else {
                            break;
                        };
                        if !keep {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        let Ok(keep) = this.update(cx, |state, cx| {
                            if !same_client(&state.api, &client) {
                                return false;
                            }
                            state.handle_space_event(
                                crate::client::local_coordinator::SpaceEvent::CatalogChanged {
                                    space_id: FolderSpace::PERSONAL_ID.to_owned(),
                                },
                                cx,
                            );
                            let canonical =
                                crate::models::spaces::canonical_space_id(FolderSpace::PERSONAL_ID);
                            if state
                                .file_page
                                .as_ref()
                                .is_some_and(|p| p.space_id == canonical)
                                && let Some(page) = state.open_file_page.clone()
                            {
                                cx.defer(move |cx| {
                                    crate::views::file_page::reload_open_page(page, cx);
                                });
                            }
                            true
                        }) else {
                            break;
                        };
                        if !keep {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        }));
    }

    pub(crate) fn handle_space_event(
        &mut self,
        event: crate::client::local_coordinator::SpaceEvent,
        cx: &mut Context<Self>,
    ) {
        use crate::client::local_coordinator::SpaceEvent;
        match event {
            SpaceEvent::SyncStatusChanged { space_id, status } => {
                if space_id == FolderSpace::PERSONAL_ID && self.spaces.sync_status != status {
                    self.spaces.sync_status = status;
                    cx.notify();
                }
            }
            SpaceEvent::Relinked { .. } => {
                self.refresh_spaces(cx);
            }
            SpaceEvent::CatalogChanged { space_id } => {
                if let Some(api) = self.api.as_ref() {
                    let status = api.local_sync_status(FolderSpace::PERSONAL_ID);
                    if self.spaces.sync_status != status {
                        self.spaces.sync_status = status;
                        cx.notify();
                    }
                }
                if !self.spaces.loaded || self.spaces.space(&space_id).is_none() {
                    self.refresh_spaces(cx);
                } else {
                    self.load_space_tree(&space_id, cx);
                }
            }
            SpaceEvent::EntryMoved { space_id, from, to } => {
                let space_id = crate::models::spaces::canonical_space_id(&space_id);
                match to {
                    Some(to) => self.open_file_moved(space_id, &from, &to, cx),
                    None => self.open_file_deleted(space_id, &from, cx),
                }
            }
            SpaceEvent::FileMutated { space_id, path } => {
                let canonical = crate::models::spaces::canonical_space_id(&space_id);
                let target_path = crate::models::spaces::board_root(&path).unwrap_or(path.as_str());
                let (Some(open), Some(page)) = (&self.file_page, self.open_file_page.clone())
                else {
                    return;
                };
                if open.space_id != canonical {
                    return;
                }
                let own = open.path == target_path;
                // A canvas also holds files its frames load.
                let other = open.path != path;
                cx.defer(move |cx| {
                    if own {
                        crate::views::file_page::reload_open_page(page.clone(), cx);
                    }
                    if other {
                        crate::views::file_page::other_file_changed(page, &path, cx);
                    }
                });
            }
        }
    }

    /// Re-bind My Space to `~/.rushdino/space` and refresh its list, tree, and presence.
    pub fn relink_personal_space(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let client = api.clone();
        let entity_id = cx.entity_id();
        let seq = next_seq(&RELINK_SEQ, entity_id);
        self.spaces.list_error = None;
        self.spawn_tokio(
            cx,
            async move { api.relink_personal_space().await },
            move |state, result, cx| {
                if !same_client(&state.api, &client) || !is_latest(&RELINK_SEQ, &entity_id, seq) {
                    return;
                }
                state.spaces.sync_status = client.local_sync_status(FolderSpace::PERSONAL_ID);
                match result {
                    Ok(_) => {
                        state.spaces.list_error = None;
                        state.spaces.action_error = None;
                        state.refresh_spaces(cx);
                    }
                    Err(err) => state.spaces.list_error = Some(message(err)),
                }
                cx.notify();
            },
        );
    }

    /// Resolve My Space before reading its tree and presence.
    pub fn refresh_spaces(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spaces_requested = true;

        let client = api.clone();
        let entity_id = cx.entity_id();
        let seq = next_seq(&LIST_SEQ, entity_id);
        self.spawn_tokio(
            cx,
            async move { api.list_spaces().await },
            move |state, result, cx| {
                if !same_client(&state.api, &client) || !is_latest(&LIST_SEQ, &entity_id, seq) {
                    return;
                }
                state.spaces.sync_status = client.local_sync_status(FolderSpace::PERSONAL_ID);
                match result {
                    Ok(list) => {
                        if let Some(identity) = state.server_identity() {
                            let cached = list.clone();
                            let rt = state.runtime().clone();
                            crate::client::app_cache::update_spaces(
                                &identity,
                                rt.handle(),
                                |cache| {
                                    cache.spaces = Some(cached);
                                },
                            );
                        }
                        state.spaces.list = list;
                        state.spaces.loaded = true;
                        state.spaces.list_error = None;
                        let ids: Vec<String> =
                            state.spaces.list.iter().map(|s| s.id.clone()).collect();
                        state.spaces.trees.retain(|id, _| ids.contains(id));
                        for id in ids {
                            state.load_space_tree(&id, cx);
                        }
                        state.refresh_space_activity(cx);
                    }
                    Err(err) => {
                        let msg = message(err.clone());
                        state.spaces.list_error = Some(msg.clone());
                        if !err.retryable {
                            for load in state.spaces.trees.values_mut() {
                                if !matches!(load, Load::Ready(_)) {
                                    *load = Load::Failed(TreeError::Other(msg.clone()));
                                }
                            }
                        }
                    }
                }
            },
        );
    }

    pub fn load_space_tree(&mut self, space_id: &str, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let client = api.clone();
        let key = (cx.entity_id(), space_id.to_owned());
        let seq = next_seq(&TREE_SEQ, key.clone());
        self.spaces
            .trees
            .entry(space_id.to_owned())
            .or_insert(Load::Loading);
        let id = space_id.to_owned();
        self.spawn_tokio(
            cx,
            {
                let id = id.clone();
                async move { api.space_tree(&id).await }
            },
            move |state, result, _| {
                if !same_client(&state.api, &client) || !is_latest(&TREE_SEQ, &key, seq) {
                    return;
                }
                if let Ok(ref tree) = result
                    && let Some(identity) = state.server_identity()
                {
                    let cached_id = id.clone();
                    let cached_tree = tree.clone();
                    let rt = state.runtime().clone();
                    crate::client::app_cache::update_spaces(&identity, rt.handle(), |cache| {
                        cache.trees.insert(cached_id, cached_tree);
                    });
                }
                if let Some(load) = state.spaces.trees.get_mut(&id) {
                    finish_tree_read(load, result);
                }
            },
        );
    }

    /// Refreshes the active bots in the open Space; failures keep what was shown.
    pub fn refresh_space_activity(&mut self, cx: &mut Context<Self>) {
        let (Some(api), Some(id)) = (
            self.api.clone(),
            self.spaces.current_folder().map(|s| s.id.clone()),
        ) else {
            return;
        };
        let client = api.clone();
        let key = (cx.entity_id(), id.clone());
        let seq = next_seq(&PRESENCE_SEQ, key.clone());
        self.spawn_tokio(
            cx,
            {
                let id = id.clone();
                async move { api.space_presence(&id).await }
            },
            move |state, presence, _| {
                if !same_client(&state.api, &client) || !is_latest(&PRESENCE_SEQ, &key, seq) {
                    return;
                }
                if let Ok(items) = presence {
                    if let Some(identity) = state.server_identity() {
                        let cached_id = id.clone();
                        let cached_items = items.clone();
                        let rt = state.runtime().clone();
                        crate::client::app_cache::update_spaces(&identity, rt.handle(), |cache| {
                            cache.presence.insert(cached_id, cached_items);
                        });
                    }
                    state.spaces.presence.insert(id, items);
                }
            },
        );
    }

    /// Rereads who is present in the open file's Space, unless the page on screen already does.
    pub fn refresh_file_presence(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        // Poll even before My Space opens so bot requests reach this computer.
        let checks = api.clone();
        self.runtime().spawn(async move {
            checks.schedule_checks(FolderSpace::PERSONAL_ID);
        });
        let sync_status = api.local_sync_status(FolderSpace::PERSONAL_ID);
        if self.spaces.sync_status != sync_status {
            self.spaces.sync_status = sync_status;
            cx.notify();
        }
        let shown = (self.active_section == crate::state::NavSection::Spaces)
            .then(|| self.spaces.current_folder().map(|s| s.id.clone()))
            .flatten();
        let id = self.file_page.as_ref().map(|file| file.space_id.clone());
        let entity_id = cx.entity_id();
        if let Some(id) = id.filter(|id| Some(id) != shown.as_ref()) {
            let api = api.clone();
            let client = api.clone();
            let key = (entity_id, id.clone());
            let seq = next_seq(&PRESENCE_SEQ, key.clone());
            let wanted = id.clone();
            self.spawn_tokio(
                cx,
                async move { api.space_presence(&wanted).await },
                move |state, result, _| {
                    if !same_client(&state.api, &client) || !is_latest(&PRESENCE_SEQ, &key, seq) {
                        return;
                    }
                    if let Ok(items) = result {
                        state.spaces.presence.insert(id, items);
                    }
                },
            );
        }
    }

    /// Runs one tree edit on a Space, then rereads its tree; `then` runs after a success.
    fn space_edit<F, T>(
        &mut self,
        space_id: &str,
        cx: &mut Context<Self>,
        edit: F,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) where
        F: std::future::Future<Output = Result<T, ApiError>> + Send + 'static,
        T: Send + 'static,
    {
        let Some(client) = self.api.clone() else {
            return;
        };
        let id = space_id.to_owned();
        let key = (cx.entity_id(), id.clone());
        let seq = next_seq(&EDIT_SEQ, key.clone());
        self.spawn_tokio(cx, edit, move |state, result, cx| {
            if !same_client(&state.api, &client) {
                return;
            }
            let latest = is_latest(&EDIT_SEQ, &key, seq);
            match result {
                Ok(entry) => {
                    if latest {
                        state.spaces.action_error = None;
                    }
                    then(state, entry, cx);
                }
                Err(err) if latest => state.spaces.action_error = Some(message(err)),
                Err(_) => {}
            }
            state.load_space_tree(&id, cx);
        });
    }

    pub fn space_new_folder(
        &mut self,
        space_id: &str,
        parent: String,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let id = space_id.to_owned();
        self.space_edit(
            space_id,
            cx,
            async move { api.space_new_folder(&id, &parent, &name).await },
            |_, _, _| {},
        );
    }

    /// Creates a file from its kind's empty template and opens its window.
    pub fn space_new_file(
        &mut self,
        space_id: &str,
        parent: String,
        kind: NewFileKind,
        cx: &mut Context<Self>,
    ) {
        let entries = self
            .spaces
            .trees
            .get(space_id)
            .and_then(Load::ready)
            .map(|t| t.entries.as_slice())
            .unwrap_or_default();
        let name = kind.free_name(entries, &parent);
        self.space_new_named_file(space_id, parent, name, kind, cx);
    }

    pub fn space_new_named_file(
        &mut self,
        space_id: &str,
        parent: String,
        name: String,
        kind: NewFileKind,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else { return };
        let id = space_id.to_owned();
        let edit = {
            let (id, parent, name) = (id.clone(), parent.clone(), name.clone());
            async move { api.space_new_file(&id, &parent, &name, kind).await }
        };
        self.space_edit(space_id, cx, edit, move |state, _, cx| {
            if kind != NewFileKind::File {
                state.open_file(&id, &join_path(&parent, &name), cx);
            }
        });
    }

    pub fn space_import(
        &mut self,
        space_id: &str,
        parent: String,
        sources: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if sources.is_empty() {
            return;
        }
        let id = space_id.to_owned();
        let files = sources
            .into_iter()
            .map(std::path::PathBuf::from)
            .collect::<Vec<_>>();
        self.space_edit(
            space_id,
            cx,
            async move { api.import_local_space(&id, &parent, &files).await },
            |_, _, _| {},
        );
    }
    pub fn space_rename_local(
        &mut self,
        id: &str,
        path: String,
        to: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else { return };
        let target = id.to_owned();
        let space_id = id.to_owned();
        let from = path.clone();
        let dest = to.clone();
        self.space_edit(
            id,
            cx,
            async move { api.rename_local_entry(&target, &path, &to).await },
            move |state, _, cx| state.open_file_moved(&space_id, &from, &dest, cx),
        );
    }

    /// The open file goes on at its new place, when it is what moved or lies in it.
    fn open_file_moved(&mut self, space_id: &str, from: &str, to: &str, cx: &mut Context<Self>) {
        let Some(place) = self.file_page.as_mut() else {
            return;
        };
        if place.space_id != space_id || !path_matches(&place.path, from) {
            return;
        }
        if let (Some(new_path), Some(page)) = (
            renamed_path(&place.path, from, to),
            self.open_file_page.clone(),
        ) {
            place.path = new_path.clone();
            cx.defer(move |cx| {
                crate::views::file_page::rename_open_page(page, new_path, cx);
            });
        }
    }

    /// The open file says that it is gone, when it is what was deleted or lay in it.
    fn open_file_deleted(&mut self, space_id: &str, deleted: &str, cx: &mut Context<Self>) {
        let matches = self
            .file_page
            .as_ref()
            .is_some_and(|p| p.space_id == space_id && path_matches(&p.path, deleted));
        if matches && let Some(page) = self.open_file_page.clone() {
            cx.defer(move |cx| {
                crate::views::file_page::detach_or_close_open_page(
                    page,
                    "This file was moved to trash. Save a copy or go back.",
                    cx,
                );
            });
        }
    }

    pub fn space_delete_entry(&mut self, space_id: &str, path: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let id = space_id.to_owned();
        let owner = space_id.to_owned();
        let deleted = path.clone();
        self.space_edit(
            space_id,
            cx,
            async move { api.space_delete_entry(&id, &path).await },
            move |state, _, cx| state.open_file_deleted(&owner, &deleted, cx),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_local_binding_disables_cached_folder_actions() {
        let mut load = Load::Ready(SpaceTree::default());
        finish_tree_read(&mut load, Err(ApiError::new("Folder changed", None, None)));
        assert_eq!(
            load,
            Load::Failed(TreeError::Other("Folder changed".into()))
        );
    }

    #[test]
    fn a_missing_folder_replaces_the_cached_tree_until_a_read_succeeds() {
        let mut load = Load::Ready(SpaceTree::default());
        let offline = ApiError::new("Connection failed", None, None).with_retryable(true);
        finish_tree_read(&mut load, Err(offline.clone()));
        assert!(load.ready().is_some());

        let missing = ApiError::new(
            "No folder at this path",
            Some(400),
            Some("space_folder_missing".into()),
        );
        finish_tree_read(&mut load, Err(missing));
        assert_eq!(load, Load::Failed(TreeError::FolderMissing));
        finish_tree_read(&mut load, Err(offline));
        assert_eq!(load, Load::Failed(TreeError::FolderMissing));

        finish_tree_read(&mut load, Ok(SpaceTree::default()));
        assert!(load.ready().is_some());
    }

    #[test]
    fn sequence_counters_reject_stale_responses_per_key() {
        let map: Mutex<HashMap<&'static str, u64>> = Mutex::default();
        let a1 = next_seq(&map, "space-a");
        let b1 = next_seq(&map, "space-b");
        let a2 = next_seq(&map, "space-a");
        assert!(!is_latest(&map, &"space-a", a1));
        assert!(is_latest(&map, &"space-a", a2));
        assert!(is_latest(&map, &"space-b", b1));
    }

    #[test]
    fn path_matching_and_rename_respect_segment_boundaries() {
        assert!(path_matches("docs", "docs"));
        assert!(path_matches("docs/plan.md", "docs"));
        assert!(!path_matches("docs-archive/plan.md", "docs"));

        assert_eq!(
            renamed_path("docs", "docs", "notes"),
            Some("notes".to_owned())
        );
        assert_eq!(
            renamed_path("docs/plan.md", "docs", "notes"),
            Some("notes/plan.md".to_owned())
        );
        assert_eq!(renamed_path("docs-archive/plan.md", "docs", "notes"), None);
    }

    #[test]
    fn sync_banner_state_drops_empty_messages_and_preserves_relink_flag() {
        assert_eq!(sync_banner_state(true, None), None);
        assert_eq!(sync_banner_state(true, Some("   ")), None);
        assert_eq!(
            sync_banner_state(true, Some("My Space is linked to another device.")),
            Some(("My Space is linked to another device.", true))
        );
        assert_eq!(
            sync_banner_state(false, Some("Sync failed.")),
            Some(("Sync failed.", false))
        );
    }
}
