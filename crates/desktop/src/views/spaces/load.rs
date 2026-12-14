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
            if err.retryable
                && matches!(
                    load,
                    Load::Ready(_) | Load::Failed(TreeError::FolderMissing)
                ) => {}
        Err(err) => *load = Load::Failed(TreeError::Other(message(err))),
    }
}

impl AppState {
    /// Resolve My Space before reading its tree, Results, and presence.
    pub fn refresh_spaces(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };

        let client = api.clone();
        self.spawn_tokio(
            cx,
            async move { api.list_spaces().await },
            move |state, result, cx| {
                if !state
                    .api
                    .as_ref()
                    .is_some_and(|current| std::sync::Arc::ptr_eq(current, &client))
                {
                    return;
                }
                match result {
                    Ok(list) => {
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
                    Err(err) => state.spaces.list_error = Some(message(err)),
                }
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
            self.spaces.current_folder().map(|s| s.id.clone()),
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
        // Poll even before My Space opens so bot requests reach this computer.
        let checks = api.clone();
        self.runtime().spawn(async move {
            checks.schedule_checks(FolderSpace::PERSONAL_ID);
        });
        let shown = (self.active_section == crate::state::NavSection::Spaces)
            .then(|| self.spaces.current_folder().map(|s| s.id.clone()))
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

    pub fn open_knowledge_revision(
        &mut self,
        id: String,
        path: String,
        revision: String,
        cx: &mut Context<Self>,
    ) {
        self.open_knowledge_in_release(id, path, revision, None, cx);
    }

    pub(crate) fn open_knowledge_in_release(
        &mut self,
        id: String,
        path: String,
        revision: String,
        release: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else { return };
        self.spawn_tokio(
            cx,
            async move { api.open_knowledge(&id, &path, &revision).await },
            move |state, result, cx| {
                match result {
                    Ok(mut page) => {
                        page.release = release;
                        crate::views::revision_view::open_knowledge(page, cx)
                    }
                    Err(err) => state.spaces.action_error = Some(message(err)),
                }
                cx.notify();
            },
        );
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
        let id = space_id.to_owned();
        self.spawn_tokio(cx, edit, move |state, result, cx| {
            match result {
                Ok(entry) => {
                    state.spaces.action_error = None;
                    then(state, entry, cx);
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
        self.space_edit(
            id,
            cx,
            async move { api.rename_local_entry(&target, &path, &to).await },
            |_, _, _| {},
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
            |_, _, _| {},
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
}
