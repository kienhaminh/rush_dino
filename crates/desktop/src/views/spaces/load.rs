//! The Spaces section's reads and actions on [`AppState`]: the Space list, each Space's tree,
//! results and presence, and the tree edits the Space screen makes.

use gpui::Context;

use crate::client::ApiError;
use crate::models::spaces::{FolderSpace, Load, NewFileKind, SpaceTree, TreeError, join_path};
use crate::state::AppState;

fn message(err: ApiError) -> String {
    err.message
}

fn finish_tree_read(load: &mut Load<SpaceTree, TreeError>, result: Result<SpaceTree, ApiError>) {
    match result {
        Ok(tree) => *load = Load::Ready(tree),
        Err(err) if err.code.as_deref() == Some("space_folder_missing") => {
            *load = Load::Failed(TreeError::FolderMissing);
        }
        // Keep the last known tree or missing-folder state through a temporary outage.
        Err(err)
            if matches!(load, Load::Ready(_))
                || (err.retryable && matches!(load, Load::Failed(TreeError::FolderMissing))) => {}
        Err(err) => *load = Load::Failed(TreeError::Other(message(err))),
    }
}

impl AppState {
    /// Reads the Space list, then every Space's tree (the @ picker offers files from all of
    /// them) and the open Space's results and presence.
    pub fn refresh_spaces(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.list_spaces().await },
            |state, result, cx| match result {
                Ok(list) => {
                    state.spaces.list = list;
                    state.spaces.loaded = true;
                    state.spaces.list_error = None;
                    let ids: Vec<String> = state.spaces.list.iter().map(|s| s.id.clone()).collect();
                    state.spaces.trees.retain(|id, _| ids.contains(id));
                    for id in ids {
                        state.load_space_tree(&id, cx);
                    }
                    state.refresh_space_activity(cx);
                }
                Err(err) => state.spaces.list_error = Some(message(err)),
            },
        );
    }

    pub fn load_space_tree(&mut self, space_id: &str, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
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
                if let Some(load) = state.spaces.trees.get_mut(&id) {
                    finish_tree_read(load, result);
                }
            },
        );
    }

    /// Rereads the open Space's results and who is present; failures keep what was shown.
    pub fn refresh_space_activity(&mut self, cx: &mut Context<Self>) {
        let (Some(api), Some(id)) = (
            self.api.clone(),
            self.spaces.selected_space().map(|s| s.id.clone()),
        ) else {
            return;
        };
        if !self.spaces.results.contains_key(&id) {
            self.spaces.results.insert(id.clone(), Load::Loading);
        }
        self.spawn_tokio(
            cx,
            {
                let id = id.clone();
                async move { tokio::join!(api.space_results(&id), api.space_presence(&id)) }
            },
            move |state, (results, presence), _| {
                match results {
                    Ok(items) => {
                        state.spaces.results.insert(id.clone(), Load::Ready(items));
                    }
                    Err(err) => {
                        if !matches!(state.spaces.results.get(&id), Some(Load::Ready(_))) {
                            state
                                .spaces
                                .results
                                .insert(id.clone(), Load::Failed(message(err)));
                        }
                    }
                }
                if let Ok(items) = presence {
                    state.spaces.presence.insert(id, items);
                }
            },
        );
    }

    /// Rereads who is present in each Space with an open file window, other than the one the
    /// Spaces page already rereads.
    pub fn refresh_window_presence(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let shown = (self.active_section == crate::state::NavSection::Spaces)
            .then(|| self.spaces.selected_space().map(|s| s.id.clone()))
            .flatten();
        let mut ids: Vec<String> = self
            .file_windows
            .keys()
            .map(|(space_id, _)| space_id.clone())
            .collect();
        ids.sort();
        ids.dedup();
        for id in ids.into_iter().filter(|id| Some(id) != shown.as_ref()) {
            let api = api.clone();
            let wanted = id.clone();
            self.spawn_tokio(
                cx,
                async move { api.space_presence(&wanted).await },
                move |state, result, _| {
                    if let Ok(items) = result {
                        state.spaces.presence.insert(id, items);
                    }
                },
            );
        }
    }

    pub fn select_space(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.spaces.selected.as_deref() != Some(id) {
            self.spaces.selected = Some(id.to_owned());
            self.spaces.action_error = None;
            self.load_space_tree(id, cx);
            self.refresh_space_activity(cx);
            cx.notify();
        }
    }

    pub fn create_space(&mut self, name: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        self.spawn_tokio(
            cx,
            async move { api.create_space(&name).await },
            |state, result, cx| match result {
                Ok(space) => {
                    let id = space.id.clone();
                    state.spaces.list.push(space);
                    state.spaces.selected = None;
                    state.select_space(&id, cx);
                    state.refresh_spaces(cx);
                }
                Err(err) => {
                    state.spaces.action_error = Some(message(err));
                    cx.notify();
                }
            },
        );
    }

    /// Adds a local folder as a Space and opens it.
    pub fn add_space(&mut self, path: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.add_space(&path, None).await },
            |state, result, cx| match result {
                Ok(space) => state.space_added(space, cx),
                Err(err) => state.spaces.action_error = Some(message(err)),
            },
        );
    }

    /// Lists a Space the server just added and opens it.
    pub fn space_added(&mut self, space: FolderSpace, cx: &mut Context<Self>) {
        let id = space.id.clone();
        if !self.spaces.list.iter().any(|s| s.id == space.id) {
            self.spaces.list.push(space);
        }
        self.spaces.selected = None;
        self.select_space(&id, cx);
        self.refresh_spaces(cx);
    }

    /// Removes a Space from RushDino; its folder stays on disk.
    pub fn remove_space(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            {
                let id = id.clone();
                async move { api.remove_space(&id).await }
            },
            move |state, result, cx| match result {
                Ok(_) => {
                    state.spaces.list.retain(|s| s.id != id);
                    state.spaces.trees.remove(&id);
                    if state.spaces.selected.as_deref() == Some(id.as_str()) {
                        state.spaces.selected = None;
                    }
                    state.refresh_space_activity(cx);
                }
                Err(err) => state.spaces.action_error = Some(message(err)),
            },
        );
    }

    /// Runs one tree edit on a Space, then rereads its tree; `then` runs after a success.
    fn space_edit<F>(
        &mut self,
        space_id: &str,
        cx: &mut Context<Self>,
        edit: F,
        then: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) where
        F: std::future::Future<Output = Result<serde_json::Value, ApiError>> + Send + 'static,
    {
        let id = space_id.to_owned();
        self.spawn_tokio(cx, edit, move |state, result, cx| {
            match result {
                Ok(_) => {
                    state.spaces.action_error = None;
                    then(state, cx);
                }
                Err(err) => state.spaces.action_error = Some(message(err)),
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
            |_, _| {},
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
        self.space_edit(space_id, cx, edit, move |state, cx| {
            if kind != NewFileKind::File {
                state.open_file_window(&id, &join_path(&parent, &name), cx);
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
        if self.server_is_remote() {
            // The server cannot read this computer's paths: the files go up instead.
            self.spaces.sending += 1;
            let target = crate::client::uploads::UploadTarget::Space {
                id: id.clone(),
                parent,
            };
            let files = sources.into_iter().map(std::path::PathBuf::from).collect();
            cx.notify();
            self.spawn_tokio(
                cx,
                async move { api.upload(target, files).await },
                move |state, result, cx| {
                    state.spaces.sending = state.spaces.sending.saturating_sub(1);
                    state.spaces.action_error = result.err().map(message);
                    state.load_space_tree(&id, cx);
                },
            );
            return;
        }
        self.space_edit(
            space_id,
            cx,
            async move { api.space_import(&id, &parent, sources).await },
            |_, _| {},
        );
    }

    pub fn space_delete_entry(&mut self, space_id: &str, path: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let id = space_id.to_owned();
        self.space_edit(
            space_id,
            cx,
            async move { api.space_delete_entry(&id, &path).await },
            |_, _| {},
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
