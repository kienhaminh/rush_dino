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
            move |state, result, cx| {
                let signature = |state: &Self| {
                    state
                        .spaces
                        .trees
                        .get(&id)
                        .and_then(Load::ready)
                        .map(|tree| {
                            crate::models::spaces::markdown_signature(tree)
                                .into_iter()
                                .map(|(path, at, size)| {
                                    (path.to_owned(), at.map(str::to_owned), size)
                                })
                                .collect::<Vec<_>>()
                        })
                };
                let before = signature(state);
                if let Some(load) = state.spaces.trees.get_mut(&id) {
                    finish_tree_read(load, result);
                }
                // A Markdown file changed: the Library's Knowledge pages may have new revisions.
                if before.is_some()
                    && before != signature(state)
                    && state.spaces.knowledge.contains_key(&id)
                {
                    state.load_space_knowledge(&id, cx);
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
        // Keep pending device checks moving even when the operator leaves Spaces.
        let linked: Vec<_> = self
            .spaces
            .trees
            .iter()
            .filter_map(|(id, tree)| {
                tree.ready()
                    .filter(|tree| {
                        tree.entries
                            .iter()
                            .any(|e| e.path == "@local" && e.device_name.is_some())
                    })
                    .map(|_| id.clone())
            })
            .collect();
        if !linked.is_empty() {
            let api = api.clone();
            self.spawn_tokio(
                cx,
                async move {
                    for space in linked {
                        api.schedule_checks(&space);
                    }
                },
                |_, _, _| {},
            );
        }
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
            self.spaces.action_notice = None;
            self.load_space_tree(id, cx);
            self.load_space_handoffs(id, cx);
            // The Library marks Knowledge pages, their sharing and Dreaming's proposals.
            self.load_space_knowledge(id, cx);
            self.load_shared_knowledge(cx);
            self.load_knowledge_promotions(cx);
            self.refresh_space_activity(cx);
            cx.notify();
        }
    }

    pub fn load_space_handoffs(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let id = id.to_owned();
        self.spaces.handoffs.insert(id.clone(), Load::Loading);
        self.spawn_tokio(
            cx,
            {
                let id = id.clone();
                async move { api.space_handoffs(&id).await }
            },
            move |state, result, _| {
                state.spaces.handoffs.insert(
                    id,
                    match result {
                        Ok(items) => Load::Ready(items),
                        Err(err) => Load::Failed(message(err)),
                    },
                );
            },
        );
    }

    pub fn open_handoff_history(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        self.spawn_tokio(
            cx,
            async move { api.handoff_history(&id).await },
            |state, result, cx| {
                match result {
                    Ok(value) => {
                        let content = value
                            .get("history")
                            .and_then(|v| v.as_array())
                            .map(|rows| {
                                rows.iter()
                                    .map(|row| {
                                        format!(
                                            "{} · {}\n{}",
                                            row["author"].as_str().unwrap_or(""),
                                            row["created_at"].as_str().unwrap_or(""),
                                            row["content"].as_str().unwrap_or("")
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n\n---\n\n")
                            })
                            .unwrap_or_default();
                        crate::views::revision_view::open_text(
                            "Handoff history".into(),
                            content,
                            cx,
                        );
                    }
                    Err(err) => state.spaces.action_error = Some(message(err)),
                }
                cx.notify();
            },
        );
    }

    pub fn load_space_knowledge(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let id = id.to_owned();
        // A reload keeps the Library's Knowledge menus until the new list arrives.
        if !matches!(self.spaces.knowledge.get(&id), Some(Load::Ready(_))) {
            self.spaces.knowledge.insert(id.clone(), Load::Loading);
        }
        self.spawn_tokio(
            cx,
            {
                let id = id.clone();
                async move { api.space_knowledge(&id).await }
            },
            move |state, result, _| match result {
                Ok(items) => {
                    state.spaces.knowledge.insert(id, Load::Ready(items));
                }
                // A failed reread keeps the pages already known.
                Err(err) => {
                    if !matches!(state.spaces.knowledge.get(&id), Some(Load::Ready(_))) {
                        state
                            .spaces
                            .knowledge
                            .insert(id, Load::Failed(message(err)));
                    }
                }
            },
        );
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

    pub fn load_shared_knowledge(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        // A reload keeps the rows' Shared tags until the new list arrives.
        if self.spaces.shared_knowledge.ready().is_none() {
            self.spaces.shared_knowledge = Load::Loading;
        }
        self.spawn_tokio(
            cx,
            async move { api.shared_knowledge().await },
            |state, result, _| {
                state.spaces.shared_knowledge = match result {
                    Ok(pages) => Load::Ready(pages),
                    Err(err) => Load::Failed(message(err)),
                };
            },
        );
    }

    pub fn export_knowledge_bundle(
        &mut self,
        id: String,
        target: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else { return };
        self.spaces.action_error = None;
        self.spaces.action_notice = None;
        self.spawn_tokio(
            cx,
            async move { api.export_knowledge_bundle(&id, &target).await },
            |state, result, cx| {
                match result {
                    Ok(0) => state.spaces.action_notice = Some("Knowledge bundle saved.".into()),
                    Ok(count) => {
                        state.spaces.action_notice = Some(format!(
                            "Knowledge bundle saved; {count} source references were omitted."
                        ))
                    }
                    Err(err) => state.spaces.action_error = Some(message(err)),
                }
                cx.notify();
            },
        );
    }

    pub fn import_knowledge_bundle(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        self.spaces.action_error = None;
        self.spaces.action_notice = None;
        self.spawn_tokio(
            cx,
            async move { api.import_knowledge_bundle(&path).await },
            |state, result, cx| {
                match result {
                    Ok(_) => {
                        state.spaces.action_notice =
                            Some("Knowledge bundle imported into a new Space.".into());
                        state.refresh_spaces(cx);
                    }
                    Err(err) => state.spaces.action_error = Some(message(err)),
                }
                cx.notify();
            },
        );
    }

    pub fn create_knowledge(
        &mut self,
        id: String,
        path: String,
        title: String,
        cx: &mut Context<Self>,
    ) {
        if title.trim().is_empty() || !path.ends_with(".md") {
            self.spaces.action_error =
                Some("Enter a title and a Markdown file path ending in .md.".into());
            cx.notify();
            return;
        }
        let Some(api) = self.api.clone() else { return };
        let quoted = serde_json::to_string(title.trim()).unwrap_or_default();
        let content = format!(
            "---\ntype: note\ntitle: {quoted}\nstatus: draft\n---\n\n# {}\n",
            title.trim()
        );
        let space = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.create_knowledge(&id, &path, &content).await },
            move |state, result, cx| {
                match result {
                    Ok(page) => {
                        state.spaces.action_error = None;
                        state.load_space_knowledge(&space, cx);
                        state.load_space_tree(&space, cx);
                        state.open_file_window(&space, &page.path, cx);
                    }
                    Err(err) => state.spaces.action_error = Some(message(err)),
                }
                cx.notify();
            },
        );
    }

    pub fn load_knowledge_promotions(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        // A reload keeps the proposals on screen until the new list arrives.
        if self.spaces.knowledge_promotions.ready().is_none() {
            self.spaces.knowledge_promotions = Load::Loading;
        }
        self.spawn_tokio(
            cx,
            async move { api.knowledge_promotions().await },
            |state, result, _| {
                state.spaces.knowledge_promotions = match result {
                    Ok(items) => Load::Ready(items),
                    Err(err) => Load::Failed(message(err)),
                };
            },
        );
    }

    pub fn knowledge_promotion_action(
        &mut self,
        id: String,
        action: &'static str,
        reason: String,
        cx: &mut Context<Self>,
    ) {
        if action != "apply" && reason.trim().is_empty() {
            self.spaces.action_error = Some("Enter a reason before rejecting or undoing.".into());
            cx.notify();
            return;
        }
        let Some(api) = self.api.clone() else { return };
        self.spaces.action_error = None;
        // Promoting adds a page to the Space and undoing takes it away again.
        let space = self.spaces.knowledge_promotions.ready().and_then(|items| {
            items
                .iter()
                .find(|item| item.id == id)
                .map(|item| item.space_id.clone())
        });
        self.spawn_tokio(
            cx,
            async move { api.knowledge_promotion_action(&id, action, &reason).await },
            move |state, result, cx| {
                match result {
                    Ok(_) => {
                        state.load_knowledge_promotions(cx);
                        state.load_shared_knowledge(cx);
                        if let Some(space) = &space {
                            state.load_space_knowledge(space, cx);
                            state.load_space_tree(space, cx);
                        }
                    }
                    Err(err) => state.spaces.action_error = Some(message(err)),
                }
                cx.notify();
            },
        );
    }

    pub fn unshare_knowledge(&mut self, id: String, path: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        self.spawn_tokio(
            cx,
            async move { api.unshare_knowledge(&id, &path).await },
            |state, result, cx| {
                match result {
                    Ok(_) => state.load_shared_knowledge(cx),
                    Err(err) => state.spaces.action_error = Some(message(err)),
                }
                cx.notify();
            },
        );
    }

    pub fn verify_knowledge(
        &mut self,
        id: String,
        path: String,
        revision: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else { return };
        let space = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.verify_knowledge(&id, &path, &revision).await },
            move |state, result, cx| {
                match result {
                    Ok(_) => {
                        state.spaces.action_notice = Some("Revision verified.".into());
                        state.spaces.action_error = None;
                        state.load_space_knowledge(&space, cx);
                    }
                    Err(err) => state.spaces.action_error = Some(message(err)),
                }
                cx.notify();
            },
        );
    }

    pub fn share_knowledge(
        &mut self,
        id: String,
        path: String,
        revision: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else { return };
        self.spawn_tokio(
            cx,
            async move { api.share_knowledge(&id, &path, &revision).await },
            |state, result, cx| {
                if let Err(err) = result {
                    state.spaces.action_error = Some(message(err));
                } else {
                    state.load_shared_knowledge(cx);
                }
                cx.notify();
            },
        );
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

    pub fn space_markdown_copy(&mut self, space_id: &str, path: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let id = space_id.to_owned();
        let target = id.clone();
        self.space_edit(
            space_id,
            cx,
            async move { api.space_markdown_copy(&id, &path).await },
            move |state, entry, cx| state.open_file_window(&target, &entry.path, cx),
        );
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
        if parent == "@local" || parent.starts_with("@local/") {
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
            return;
        }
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
            |_, _, _| {},
        );
    }

    pub fn space_link_local(
        &mut self,
        id: String,
        root: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else { return };
        let server_paths: Vec<_> = if self.server_is_remote() {
            Vec::new()
        } else {
            self.spaces
                .list
                .iter()
                .map(|space| std::path::PathBuf::from(&space.path))
                .collect()
        };
        let target = id.clone();
        self.space_edit(
            &id,
            cx,
            async move {
                let selected = root
                    .canonicalize()
                    .map_err(|e| ApiError::new(e.to_string(), None, None))?;
                if server_paths
                    .iter()
                    .any(|p| p.starts_with(&selected) || selected.starts_with(p))
                {
                    return Err(ApiError::new(
                        "Choose a folder outside existing server Spaces.",
                        None,
                        None,
                    ));
                }
                api.link_local_space(&target, &root).await
            },
            |_, _, _| {},
        );
    }

    pub fn cancel_space_check(&mut self, id: &str, job: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let space = id.to_owned();
        self.space_edit(
            id,
            cx,
            async move { api.cancel_local_check(&space, &job).await },
            |_, _, _| {},
        );
    }

    pub fn space_unlink_local(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let target = id.clone();
        self.space_edit(
            &id,
            cx,
            async move { api.unlink_local_space(&target).await },
            |_, _, _| {},
        );
    }

    pub fn space_relocate_file(&mut self, id: String, path: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        let target = id.clone();
        self.space_edit(
            &id,
            cx,
            async move { api.relocate_space_file(&target, &path).await },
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
