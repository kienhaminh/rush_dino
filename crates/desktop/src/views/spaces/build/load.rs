//! Loads the Build page into `AppState::space_pages.build` and runs the operator's actions.
//! Every answer for a session checks that the session is still the open one before it lands.

use gpui::Context;
use serde_json::{Value, json};

use crate::client::ApiError;
use crate::models::space_build::{
    ThreadMessages, needs_force_delete, needs_review, session_title_from_prompt,
};
use crate::models::space_pages::{BuildSelection, Load, PendingCreate};
use crate::state::AppState;

fn message(err: ApiError) -> String {
    err.message
}

impl AppState {
    /// Rereads the sessions sidebar and, for an open session, its detail and conversation.
    pub fn load_build(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let client = api.clone();
        self.spawn_tokio(
            cx,
            async move { tokio::try_join!(client.build_repos(), client.build_sessions()) },
            |s, result, _| {
                let page = &mut s.space_pages.build;
                page.loaded = true;
                match result {
                    Ok((repos, sessions)) => {
                        page.error = None;
                        page.repos = repos;
                        page.set_sessions(sessions);
                    }
                    Err(err) => page.error = Some(message(err)),
                }
            },
        );
        self.load_build_session(cx);
    }

    /// The open session's detail and its conversation's updates since the last cursor.
    pub fn load_build_session(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(id) = self.space_pages.build.open_session_id().map(str::to_owned) else {
            return;
        };
        let client = api.clone();
        let session_id = id.clone();
        self.spawn_tokio(
            cx,
            async move { client.build_session(&session_id).await },
            move |s, result, cx| {
                let page = &mut s.space_pages.build;
                if page.open_session_id() != Some(id.as_str()) {
                    return;
                }
                match result {
                    Ok(detail) => {
                        let conversation_id = detail.session.conversation_id.clone();
                        page.detail = Some(detail);
                        if page.thread.conversation_id != conversation_id {
                            page.thread = ThreadMessages::new(&conversation_id);
                        }
                        s.load_build_thread(cx);
                    }
                    Err(err) => page.error = Some(message(err)),
                }
            },
        );
    }

    fn load_build_thread(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let thread = &self.space_pages.build.thread;
        if thread.conversation_id.is_empty() {
            return;
        }
        let conversation_id = thread.conversation_id.clone();
        let cursor = thread.cursor.clone();
        let wanted = conversation_id.clone();
        self.spawn_tokio(
            cx,
            async move { api.conversation_updates(&conversation_id, cursor.as_deref()).await },
            move |s, result, _| {
                let thread = &mut s.space_pages.build.thread;
                if thread.conversation_id != wanted {
                    return;
                }
                match result {
                    Ok(updates) => thread.apply(updates),
                    // The cursor fell behind: start again from a snapshot next time.
                    Err(err) if err.is_resync_required() => thread.cursor = None,
                    Err(err) => s.space_pages.build.error = Some(message(err)),
                }
            },
        );
    }

    pub fn build_select_session(&mut self, id: &str, cx: &mut Context<Self>) {
        self.space_pages.build.select_session(id);
        self.load_build_session(cx);
        cx.notify();
    }

    pub fn build_start_new(&mut self, project_id: Option<String>, cx: &mut Context<Self>) {
        self.space_pages.build.start_new(project_id);
        cx.notify();
    }

    /// Sends the composer's text: the first prompt of a new session creates the session.
    pub fn build_send(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        let text = text.trim().to_owned();
        let page = &self.space_pages.build;
        if text.is_empty() || page.busy {
            return false;
        }
        match page.selection.clone() {
            BuildSelection::New { .. } => {
                let Some(repo) = page.new_session_project() else {
                    self.space_pages.build.action_error =
                        Some("Choose a folder to work in first.".to_owned());
                    cx.notify();
                    return false;
                };
                let pending = PendingCreate {
                    repo_id: repo.id.clone(),
                    title: session_title_from_prompt(&text),
                    message: text,
                };
                self.build_create_session(pending, cx);
                true
            }
            BuildSelection::Session(id) => {
                let Some(api) = self.api.clone() else {
                    return false;
                };
                let running = crate::models::space_build::run_active(
                    page.thread.state.as_ref(),
                    page.open_session(),
                );
                let run_id = running
                    .then(|| {
                        page.thread
                            .state
                            .as_ref()
                            .and_then(|st| st.active_run.as_ref().map(|r| r.id.clone()))
                            .or_else(|| page.open_session().and_then(|s| s.active_run_id.clone()))
                    })
                    .flatten();
                self.space_pages.build.busy = true;
                self.space_pages.build.action_error = None;
                cx.notify();
                self.spawn_tokio(
                    cx,
                    async move { api.build_send(&id, &text, run_id.as_deref()).await },
                    |s, result, cx| {
                        let ok = result.is_ok();
                        s.space_pages.build.send_finished(result.err().map(message));
                        if ok {
                            s.load_build(cx);
                        }
                    },
                );
                true
            }
        }
    }

    fn build_create_session(&mut self, pending: PendingCreate, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.space_pages.build.busy = true;
        self.space_pages.build.action_error = None;
        self.space_pages.build.review_pending = None;
        cx.notify();
        let request = pending.clone();
        self.spawn_tokio(
            cx,
            async move {
                api.build_create_session(&request.repo_id, &request.title, &request.message)
                    .await
            },
            move |s, result, cx| {
                let page = &mut s.space_pages.build;
                page.busy = false;
                match result {
                    Ok(session) => {
                        page.sent.accepted();
                        page.sessions.insert(0, session.clone());
                        page.select_session(&session.id);
                        s.load_build(cx);
                    }
                    Err(err) if needs_review(err.code.as_deref()) => {
                        page.review_pending = Some(pending);
                    }
                    Err(err) => page.action_error = Some(message(err)),
                }
            },
        );
    }

    /// Confirms the operator checked the project's `.git`, then starts the waiting session.
    pub fn build_confirm_review(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(pending) = self.space_pages.build.review_pending.clone() else {
            return;
        };
        self.space_pages.build.busy = true;
        cx.notify();
        let repo_id = pending.repo_id.clone();
        self.spawn_tokio(
            cx,
            async move { api.build_review_repo(&repo_id).await },
            move |s, result, cx| {
                s.space_pages.build.busy = false;
                match result {
                    Ok(_) => s.build_create_session(pending, cx),
                    Err(err) => s.space_pages.build.action_error = Some(message(err)),
                }
            },
        );
    }

    pub fn build_cancel_review(&mut self, cx: &mut Context<Self>) {
        self.space_pages.build.review_pending = None;
        cx.notify();
    }

    /// Adds a project; `on_done` gets the error for the dialog, `None` on success.
    pub fn build_create_repo(
        &mut self,
        body: Value,
        cx: &mut Context<Self>,
        on_done: impl FnOnce(&mut Self, Option<String>, &mut Context<Self>) + 'static,
    ) {
        let Some(api) = self.api.clone() else {
            on_done(self, Some("The server is not connected yet.".to_owned()), cx);
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.build_create_repo(body).await },
            move |s, result, cx| match result {
                Ok(repo) => {
                    s.space_pages.build.repos.insert(0, repo.clone());
                    s.build_start_new(Some(repo.id), cx);
                    s.load_build(cx);
                    on_done(s, None, cx);
                }
                Err(err) => on_done(s, Some(message(err)), cx),
            },
        );
    }

    pub fn build_rename_repo(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.build_rename_repo(&id, &name).await },
            |s, result, cx| match result {
                Ok(_) => s.load_build(cx),
                Err(err) => s.space_pages.build.action_error = Some(message(err)),
            },
        );
    }

    pub fn build_pin(&mut self, project: bool, id: String, pinned: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.build_pin(project, &id, pinned).await },
            |s, result, cx| match result {
                Ok(_) => s.load_build(cx),
                Err(err) => s.space_pages.build.action_error = Some(message(err)),
            },
        );
    }

    /// Deletes the open session; a worktree with unsaved work asks again with `force`.
    pub fn build_delete_session(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(id) = self.space_pages.build.open_session_id().map(str::to_owned) else {
            return;
        };
        self.space_pages.build.busy = true;
        cx.notify();
        let target = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.build_delete_session(&target, force).await },
            move |s, result, cx| {
                let page = &mut s.space_pages.build;
                page.busy = false;
                match result {
                    Ok(_) => {
                        page.sessions.retain(|x| x.id != id);
                        page.start_new(None);
                        page.chose_new = false;
                        s.load_build(cx);
                    }
                    Err(err) if needs_force_delete(err.status_code, err.code.as_deref()) => {
                        page.force_delete = Some(err.message);
                    }
                    Err(err) => page.action_error = Some(message(err)),
                }
            },
        );
    }

    pub fn build_cancel_force_delete(&mut self, cx: &mut Context<Self>) {
        self.space_pages.build.force_delete = None;
        cx.notify();
    }

    pub fn build_bootstrap_team(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.build_bootstrap_team().await },
            |s, result, cx| match result {
                Ok(_) => s.refresh_agents(cx),
                Err(err) => s.space_pages.build.action_error = Some(message(err)),
            },
        );
    }

    /// Answers one of Dino's open questions in the thread; `None` skips it.
    pub fn build_answer(
        &mut self,
        request_id: String,
        values: Option<Value>,
        command: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.answer_chat_input(&request_id, values, command.as_deref()).await },
            |s, result, cx| match result {
                Ok(_) => s.load_build(cx),
                Err(err) => s.space_pages.build.action_error = Some(message(err)),
            },
        );
    }

    // --- Session panel reads ---

    /// Runs `read` for the open session and lands its answer with `apply` while it stays open.
    fn build_read<T: Send + 'static>(
        &mut self,
        cx: &mut Context<Self>,
        read: impl FnOnce(std::sync::Arc<crate::client::ApiClient>, String) -> std::pin::Pin<Box<dyn Future<Output = Result<T, ApiError>> + Send>>,
        apply: impl FnOnce(&mut crate::models::space_pages::BuildPageData, Result<T, String>) + 'static,
    ) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(id) = self.space_pages.build.open_session_id().map(str::to_owned) else {
            return;
        };
        let fut = read(api, id.clone());
        self.spawn_tokio(cx, fut, move |s, result, _| {
            let page = &mut s.space_pages.build;
            if page.open_session_id() == Some(id.as_str()) {
                apply(page, result.map_err(message));
            }
        });
    }

    pub fn build_load_git(&mut self, cx: &mut Context<Self>) {
        if matches!(self.space_pages.build.git, Load::Idle) {
            self.space_pages.build.git = Load::Loading;
        }
        self.build_read(
            cx,
            |api, id| Box::pin(async move { api.build_session_git(&id).await }),
            |page, result| page.git = into_load(result),
        );
        self.build_read(
            cx,
            |api, id| Box::pin(async move { api.build_session_disk(&id).await }),
            |page, result| page.disk = result.ok().map(|d| d.bytes),
        );
    }

    /// Rereads the Overview's Running, progress and threads. A failed read keeps what was shown
    /// and adds nothing: the blocks are a summary of the board, which the panel shows anyway.
    pub fn build_load_overview(&mut self, cx: &mut Context<Self>) {
        self.build_read(
            cx,
            |api, id| Box::pin(async move { api.build_session_overview(&id).await }),
            |page, result| {
                if let Ok(overview) = result {
                    page.overview = Some(overview);
                }
            },
        );
    }

    pub fn build_load_tree(&mut self, cx: &mut Context<Self>) {
        self.space_pages.build.tree = Load::Loading;
        self.build_read(
            cx,
            |api, id| Box::pin(async move { api.build_tree(&id).await }),
            |page, result| page.tree = into_load(result),
        );
    }

    pub fn build_open_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.space_pages.build.file = Load::Loading;
        cx.notify();
        self.build_read(
            cx,
            move |api, id| Box::pin(async move { api.build_file(&id, &path).await }),
            |page, result| page.file = into_load(result),
        );
    }

    pub fn build_open_diff(&mut self, path: String, cx: &mut Context<Self>) {
        self.space_pages.build.diff = Load::Loading;
        cx.notify();
        self.build_read(
            cx,
            move |api, id| Box::pin(async move { api.build_diff(&id, &path).await }),
            |page, result| page.diff = into_load(result),
        );
    }

    pub fn build_load_processes(&mut self, cx: &mut Context<Self>) {
        if matches!(self.space_pages.build.processes, Load::Idle) {
            self.space_pages.build.processes = Load::Loading;
        }
        self.build_read(
            cx,
            |api, id| Box::pin(async move { api.build_processes(&id).await }),
            |page, result| page.processes = into_load(result),
        );
    }

    /// Reads a process's output: its last 500 lines first, then on from where it stopped.
    pub fn build_load_logs(&mut self, process_id: String, fresh: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        if fresh {
            self.space_pages.build.log_lines.clear();
            self.space_pages.build.log_next = None;
        }
        let since = self.space_pages.build.log_next;
        self.spawn_tokio(
            cx,
            async move { api.process_logs(&process_id, since).await },
            move |s, result, _| {
                let page = &mut s.space_pages.build;
                if let Ok(log) = result {
                    page.log_lines.extend(log.lines);
                    let keep = 20_000;
                    if page.log_lines.len() > keep {
                        let drop = page.log_lines.len() - keep;
                        page.log_lines.drain(..drop);
                    }
                    page.log_next = Some(log.next);
                    if let Load::Ready(list) = &mut page.processes
                        && let Some(p) = list.iter_mut().find(|p| p.id == log.process.id)
                    {
                        *p = log.process;
                    }
                }
            },
        );
    }

    pub fn build_stop_process(&mut self, process_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.stop_process(&process_id).await },
            |s, result, cx| match result {
                Ok(_) => s.build_load_processes(cx),
                Err(err) => s.space_pages.build.action_error = Some(message(err)),
            },
        );
    }
}

fn into_load<T>(result: Result<T, String>) -> Load<T> {
    match result {
        Ok(value) => Load::Ready(value),
        Err(err) => Load::Failed(err),
    }
}

/// Body for a new project from the dialog: a GitHub URL clones into a folder, anything else is
/// a local folder.
pub fn create_repo_body(source: &str, name: &str, clone_into: &str) -> Value {
    let source = source.trim();
    let mut body = if crate::models::space_build::is_github_url(source) {
        let mut b = json!({ "url": source });
        if !clone_into.trim().is_empty() {
            b["cloneInto"] = json!(clone_into.trim());
        }
        b
    } else {
        json!({ "path": source })
    };
    if !name.trim().is_empty() {
        body["name"] = json!(name.trim());
    }
    body
}
