use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement as _, IntoElement as _,
    ParentElement as _, PathPromptOptions, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{Disableable as _, h_flex, v_flex};

use crate::client::computer::{self, ClientTask};
use crate::models::InputRequest;
use crate::state::AppState;
use crate::theme::{RADIUS_LG, RushTheme, TYPE_BODY, TYPE_SECONDARY, ghost_button};
use crate::views::chat::input_requests::{CALLOUT_MAX_WIDTH, request_action_button};

pub(crate) fn render_client_request<V: ClientRequestHost>(
    view: &V,
    req: &InputRequest,
    task: &ClientTask,
    primary: bool,
    rush: RushTheme,
    cx: &mut Context<V>,
) -> AnyElement {
    let (title, detail, action) = match task {
        ClientTask::Capabilities => (
            "Check for Codex on this computer",
            "Share whether the Codex CLI is installed. Running it requires separate approval."
                .to_owned(),
            "Check once",
        ),
        ClientTask::Read {
            path,
            offset,
            limit,
        } => (
            "Share a file",
            format!(
                "Requested file: {path}\nSend up to {limit} lines from line {} of the file you choose to the connected server.",
                offset.saturating_add(1)
            ),
            "Choose file",
        ),
        ClientTask::Codex {
            task,
            timeout_seconds,
            space,
        } => {
            let scope = match space {
                Some(id) => {
                    let state = view.client_request_app_state().read(cx);
                    let name = state
                        .spaces
                        .space(id)
                        .map_or("this Space", |s| s.name.as_str());
                    format!(
                        "Codex can only read the verified folder linked to {name} on this computer. Without that link, the task stops."
                    )
                }
                None => "No folder is shared with Codex.".to_owned(),
            };
            (
                "Run Codex on this computer",
                format!(
                    "{scope} The server will receive the result. Time limit of {timeout_seconds}s.\n\n{task}"
                ),
                "Run once",
            )
        }
    };
    let busy = view.client_request_state().busy.contains(&req.request_id);
    let has_output = view
        .client_request_state()
        .outputs
        .contains_key(&req.request_id);
    let disabled = busy
        || !view.client_request_live(
            req,
            view.client_request_app_state()
                .read(cx)
                .connection_generation,
            cx,
        );
    let request = req.clone();
    let decline = req.clone();
    v_flex()
        .id(SharedString::from(format!(
            "client-request-{}",
            req.request_id
        )))
        .w_full()
        .max_w(CALLOUT_MAX_WIDTH)
        .p_4()
        .gap_2()
        .rounded(RADIUS_LG)
        .bg(rush.item)
        .child(
            div()
                .text_size(TYPE_BODY)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(title),
        )
        .child(
            div()
                .id(SharedString::from(format!(
                    "client-request-detail-{}",
                    req.request_id
                )))
                .max_h(px(220.0))
                .overflow_y_scroll()
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .text_color(rush.text_muted)
                .child(detail),
        )
        .when(has_output && !busy, |card| {
            card.child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text)
                    .child("Sending failed. Retry sending the saved result."),
            )
        })
        .when(busy, |card| {
            card.child(
                div()
                    .text_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child("Working…"),
            )
        })
        .child(
            h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .child(
                    ghost_button(SharedString::from(format!(
                        "client-decline-{}",
                        req.request_id
                    )))
                    .label("Decline")
                    .disabled(disabled)
                    .on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.decline_client_request(&decline, cx)
                        }),
                    ),
                )
                .child(
                    request_action_button(
                        SharedString::from(format!("client-run-{}", req.request_id)),
                        primary,
                    )
                    .label(if has_output { "Retry sending" } else { action })
                    .disabled(disabled)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.start_client_request(request.clone(), window, cx)
                    })),
                ),
        )
        .into_any_element()
}

#[derive(Default)]
pub(crate) struct ClientRequestState {
    pub busy: HashSet<String>,
    pub outputs: HashMap<String, String>,
    pub generation: u64,
}

impl ClientRequestState {
    pub fn retain(&mut self, generation: u64, requests: &[InputRequest]) {
        if self.generation != generation {
            self.busy.clear();
            self.outputs.clear();
            self.generation = generation;
        }
        self.busy
            .retain(|id| requests.iter().any(|r| &r.request_id == id));
        self.outputs
            .retain(|id, _| requests.iter().any(|r| &r.request_id == id));
    }
}

pub(crate) trait ClientRequestHost: Sized + 'static {
    fn client_request_app_state(&self) -> &Entity<AppState>;
    fn client_request_state(&self) -> &ClientRequestState;
    fn client_request_state_mut(&mut self) -> &mut ClientRequestState;
    fn client_request_present(&self, request: &InputRequest, cx: &App) -> bool;
    fn client_request_sent(&mut self, _cx: &mut Context<Self>) {}

    fn client_request_live(&self, request: &InputRequest, generation: u64, cx: &gpui::App) -> bool {
        let state = self.client_request_app_state().read(cx);
        state.connection_generation == generation
            && state.server_status.is_ready()
            && state.api.is_some()
            && self.client_request_present(request, cx)
    }

    fn decline_client_request(&mut self, request: &InputRequest, cx: &mut Context<Self>) {
        let generation = self
            .client_request_app_state()
            .read(cx)
            .connection_generation;
        if self
            .client_request_state()
            .busy
            .contains(&request.request_id)
            || !self.client_request_live(request, generation, cx)
        {
            return;
        }
        self.client_request_state_mut()
            .busy
            .insert(request.request_id.clone());
        self.send_client_response(request.clone(), generation, None, cx);
    }

    fn start_client_request(
        &mut self,
        request: InputRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let generation = self
            .client_request_app_state()
            .read(cx)
            .connection_generation;
        if self
            .client_request_state()
            .busy
            .contains(&request.request_id)
            || !self.client_request_live(&request, generation, cx)
        {
            return;
        }
        let Some(task) = request.computer.clone() else {
            return;
        };
        self.client_request_state_mut()
            .busy
            .insert(request.request_id.clone());
        cx.notify();
        if let Some(output) = self
            .client_request_state()
            .outputs
            .get(&request.request_id)
            .cloned()
        {
            self.send_client_response(request, generation, Some(output), cx);
            return;
        }
        if matches!(task, ClientTask::Read { .. }) {
            let paths = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Choose a file to share".into()),
            });
            cx.spawn_in(window, async move |this, cx| {
                let selected = paths
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
                    .and_then(|paths| paths.into_iter().next());
                let _ = this.update(cx, |this, cx| {
                    if !this.client_request_live(&request, generation, cx) {
                        return;
                    }
                    if let Some(path) = selected {
                        this.perform_client_request(request, task, generation, Some(path), cx);
                    } else {
                        this.client_request_state_mut()
                            .busy
                            .remove(&request.request_id);
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            self.perform_client_request(request, task, generation, None, cx);
        }
    }

    fn perform_client_request(
        &mut self,
        request: InputRequest,
        task: ClientTask,
        generation: u64,
        file: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        if !self.client_request_live(&request, generation, cx) {
            return;
        }
        let state = self.client_request_app_state().read(cx);
        let Some(api) = state.api.as_ref().map(|api| (**api).clone()) else {
            return;
        };
        let runtime = state.runtime().clone();
        let request_id = request.request_id.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let result = computer::perform(api, request_id, task, file).await;
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let result = rx.await.unwrap_or_else(|_| {
                Err(computer::ClientError::ClaimLost(
                    "The operation stopped unexpectedly.".to_owned(),
                ))
            });
            let _ = this.update(cx, |this, cx| {
                if !this.client_request_live(&request, generation, cx) {
                    return;
                }
                let output = match result {
                    Ok(output) => output,
                    Err(computer::ClientError::Operation(error)) => format!("Error: {error}"),
                    Err(computer::ClientError::ClaimLost(error)) => {
                        this.client_request_state_mut()
                            .busy
                            .remove(&request.request_id);
                        this.client_request_app_state().update(cx, |state, cx| {
                            state.last_error = Some(error);
                            cx.notify();
                        });
                        cx.notify();
                        return;
                    }
                };
                this.client_request_state_mut()
                    .outputs
                    .insert(request.request_id.clone(), output.clone());
                this.send_client_response(request, generation, Some(output), cx);
            });
        })
        .detach();
    }

    fn send_client_response(
        &mut self,
        request: InputRequest,
        generation: u64,
        output: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !self.client_request_live(&request, generation, cx) {
            return;
        }
        let state = self.client_request_app_state().read(cx);
        let Some(api) = state.api.clone() else { return };
        let runtime = state.runtime().clone();
        let request_id = request.request_id.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let result = api
                .answer_chat_input(
                    &request_id,
                    output.map(|output| serde_json::json!({"output": output})),
                )
                .await;
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let result = rx.await;
            let _ = this.update(cx, |this, cx| {
                if !this.client_request_live(&request, generation, cx) {
                    return;
                }
                if matches!(result, Ok(Ok(_))) {
                    this.client_request_sent(cx);
                } else {
                    this.client_request_state_mut()
                        .busy
                        .remove(&request.request_id);
                    this.client_request_app_state().update(cx, |state, cx| {
                        state.last_error = Some(match result {
                            Ok(Err(error)) => error.message,
                            _ => "Could not send the response.".to_owned(),
                        });
                        cx.notify();
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }
}
