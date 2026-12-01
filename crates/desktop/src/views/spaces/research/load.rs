//! Loads the Research page into `AppState::space_pages.research` and runs the operator's
//! actions. Every answer checks that its project or experiment is still the open one.

use gpui::Context;

use super::api::NewExperiment;
use crate::client::ApiError;
use crate::models::space_build::ThreadMessages;
use crate::models::space_pages::Load;
use crate::models::space_research::{run_message, title_from_prompt};
use crate::state::AppState;

fn message(err: ApiError) -> String {
    err.message
}

impl AppState {
    /// Rereads the project list, then the open project, its open experiment and its thread.
    pub fn load_research(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.research_projects().await },
            |s, result, cx| {
                let page = &mut s.space_pages.research;
                page.loaded = true;
                match result {
                    Ok(projects) => {
                        page.error = None;
                        page.projects = projects;
                        s.load_research_project(cx);
                    }
                    Err(err) => page.error = Some(message(err)),
                }
            },
        );
    }

    fn load_research_project(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(id) = self.space_pages.research.project_id() else {
            return;
        };
        let page = &mut self.space_pages.research;
        if matches!(page.project, Load::Idle) {
            page.project = Load::Loading;
        }
        let wanted = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.research_project(&id).await },
            move |s, result, cx| {
                let page = &mut s.space_pages.research;
                if page.project_id().as_deref() != Some(wanted.as_str()) {
                    return;
                }
                match result {
                    Ok(detail) => {
                        page.project = Load::Ready(detail);
                        s.load_research_experiment(cx);
                    }
                    Err(err) => page.project = Load::Failed(message(err)),
                }
            },
        );
    }

    fn load_research_experiment(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let Some(id) = self.space_pages.research.experiment_id() else {
            return;
        };
        let wanted = id.clone();
        self.spawn_tokio(
            cx,
            async move { api.research_experiment(&id).await },
            move |s, result, cx| {
                let page = &mut s.space_pages.research;
                if page.experiment_id().as_deref() != Some(wanted.as_str()) {
                    return;
                }
                match result {
                    Ok(detail) => {
                        let conversation_id = detail.experiment.conversation_id.clone();
                        page.experiment = Some(detail);
                        if page.thread.conversation_id != conversation_id {
                            page.thread = ThreadMessages::new(&conversation_id);
                        }
                        s.load_research_thread(cx);
                    }
                    Err(err) => page.action_error = Some(message(err)),
                }
            },
        );
    }

    fn load_research_thread(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let thread = &self.space_pages.research.thread;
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
                let thread = &mut s.space_pages.research.thread;
                if thread.conversation_id != wanted {
                    return;
                }
                match result {
                    Ok(updates) => thread.apply(updates),
                    Err(err) if err.is_resync_required() => thread.cursor = None,
                    Err(err) => s.space_pages.research.action_error = Some(message(err)),
                }
            },
        );
    }

    pub fn research_select_project(&mut self, id: &str, cx: &mut Context<Self>) {
        self.space_pages.research.select_project(id);
        self.load_research_project(cx);
        cx.notify();
    }

    pub fn research_select_experiment(&mut self, id: &str, cx: &mut Context<Self>) {
        self.space_pages.research.select_experiment(id);
        self.load_research_experiment(cx);
        cx.notify();
    }

    /// Adds a project folder; `on_done` gets the error, if any, for the form.
    pub fn research_add_project(
        &mut self,
        path: String,
        name: Option<String>,
        cx: &mut Context<Self>,
        on_done: impl FnOnce(Option<String>, &mut gpui::App) + 'static,
    ) {
        let Some(api) = self.api.clone() else {
            on_done(Some("The server is not connected yet.".to_owned()), cx);
            return;
        };
        self.spawn_tokio(
            cx,
            async move { api.research_create_project(&path, name.as_deref()).await },
            move |s, result, cx| match result {
                Ok(project) => {
                    s.space_pages.research.select_project(&project.id);
                    s.load_research(cx);
                    on_done(None, cx);
                }
                Err(err) => on_done(Some(message(err)), cx),
            },
        );
    }

    /// Creates an experiment from the form (or a first message) and opens it.
    pub fn research_create_experiment(&mut self, input: NewExperiment, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else {
            return;
        };
        let page = &mut self.space_pages.research;
        if page.busy {
            return;
        }
        page.busy = true;
        page.action_error = None;
        cx.notify();
        let first_message = input.initial_message.is_some();
        self.spawn_tokio(
            cx,
            async move { api.research_create_experiment(&input).await },
            move |s, result, cx| {
                let page = &mut s.space_pages.research;
                page.busy = false;
                match result {
                    Ok(created) => {
                        if first_message {
                            page.sent.accepted();
                        }
                        page.new_experiment = None;
                        page.chosen_project = Some(created.project_id.clone());
                        page.select_experiment(&created.id);
                        s.load_research(cx);
                    }
                    Err(err) => page.action_error = Some(message(err)),
                }
            },
        );
    }

    /// Sends the composer's text: without an experiment it creates one with this first message;
    /// while a turn runs it steers that turn.
    pub fn research_send(&mut self, text: String, cx: &mut Context<Self>) -> bool {
        let text = text.trim().to_owned();
        let page = &self.space_pages.research;
        if text.is_empty() || page.busy {
            return false;
        }
        let Some(experiment) = page.experiment().cloned() else {
            let Some(project_id) = page.project_id() else {
                return false;
            };
            self.research_create_experiment(
                NewExperiment {
                    project_id,
                    title: title_from_prompt(&text),
                    initial_message: Some(text),
                    ..Default::default()
                },
                cx,
            );
            return true;
        };
        let run_id = page.working().then(|| {
            page.thread
                .state
                .as_ref()
                .and_then(|s| s.active_run.as_ref().map(|r| r.id.clone()))
                .or_else(|| experiment.active_run_id.clone())
        });
        let Some(api) = self.api.clone() else {
            return false;
        };
        let page = &mut self.space_pages.research;
        page.busy = true;
        page.action_error = None;
        cx.notify();
        let id = experiment.id.clone();
        self.spawn_tokio(
            cx,
            async move { api.research_send(&id, &text, run_id.flatten().as_deref()).await },
            |s, result, cx| {
                let ok = result.is_ok();
                s.space_pages.research.send_finished(result.err().map(message));
                if ok {
                    s.load_research(cx);
                }
            },
        );
        true
    }

    /// The inspector's Run: asks Main to run the experiment's command.
    pub fn research_run(&mut self, cx: &mut Context<Self>) {
        let Some(command) = self.space_pages.research.experiment().map(|e| e.command.trim().to_owned()) else {
            return;
        };
        if command.is_empty() {
            return;
        }
        self.research_send(run_message(&command), cx);
    }

    pub fn research_answer(
        &mut self,
        request_id: String,
        values: Option<serde_json::Value>,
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
                Ok(_) => s.load_research(cx),
                Err(err) => s.space_pages.research.action_error = Some(message(err)),
            },
        );
    }
}
