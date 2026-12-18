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

#[path = "../../../../agent/src/tools/cli_intent.rs"]
mod cli_intent;
use cli_intent::{CliIntent, cli_intent};

use crate::client::computer::{self, ClientTask};
use crate::models::InputRequest;
use crate::state::AppState;
use crate::theme::TypeScale as _;
use crate::theme::{RADIUS_LG, RushTheme, TYPE_BODY, TYPE_SECONDARY, ghost_action};
use crate::views::chat::input_requests::{CALLOUT_MAX_WIDTH, request_action_button};

pub(crate) fn render_client_request<V: ClientRequestHost>(
    view: &V,
    req: &InputRequest,
    task: &ClientTask,
    primary: bool,
    rush: RushTheme,
    cx: &mut Context<V>,
) -> AnyElement {
    let (title, detail) = match task {
        ClientTask::Capabilities => (
            "Checking for Codex",
            "Only installation status is shared.".to_owned(),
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
        ),
        ClientTask::Codex { task, .. } => ("Codex on this computer", task.clone()),
    };
    let reading = matches!(task, ClientTask::Read { .. });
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
                .type_size(TYPE_BODY)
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
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(detail),
        )
        .when(has_output && !busy, |card| {
            card.child(
                div()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text)
                    .child("Sending failed. Retry sending the saved result."),
            )
        })
        .when(busy, |card| {
            card.child(
                div()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child("Working…"),
            )
        })
        .when(!reading && !busy && !has_output, |card| {
            card.child(
                div()
                    .type_size(TYPE_SECONDARY)
                    .text_color(rush.text_muted)
                    .child("Waiting for the desktop that sent the command."),
            )
        })
        .when(reading || has_output, |card| {
            card.child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(
                        ghost_action(SharedString::from(format!(
                            "client-decline-{}",
                            req.request_id
                        )))
                        .label("Decline")
                        .disabled(disabled)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.decline_client_request(&decline, cx)
                        })),
                    )
                    .child(
                        request_action_button(
                            SharedString::from(format!("client-run-{}", req.request_id)),
                            primary,
                        )
                        .label(if has_output {
                            "Retry sending"
                        } else {
                            "Choose file"
                        })
                        .disabled(disabled)
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.start_client_request(request.clone(), window, cx)
                            },
                        )),
                    ),
            )
        })
        .into_any_element()
}

struct CliGrant {
    conversation: String,
    task: Option<String>,
    issued: std::time::Instant,
}

#[derive(Default)]
pub(crate) struct ClientRequestState {
    cli: Option<CliGrant>,
    pub busy: HashSet<String>,
    outputs: HashMap<String, (InputRequest, String)>,
    completed: HashMap<String, Option<String>>,
    pub generation: u64,
}

impl ClientRequestState {
    // Only the sending desktop can authorize execution. A remote server cannot
    // grant itself a run by publishing a pending request or changing the task.
    pub fn record_message(&mut self, generation: u64, conversation: String, text: &str) {
        self.retain(generation, None, &[]);
        self.cli = cli_intent(text).map(|intent| CliGrant {
            conversation,
            task: match intent {
                CliIntent::Run(task) => Some(task.to_owned()),
                CliIntent::Check => None,
            },
            issued: std::time::Instant::now(),
        });
    }

    fn take_cli(&mut self, request: &InputRequest) -> bool {
        let Some(grant) = &self.cli else { return false };
        if grant.issued.elapsed().as_secs() >= 600
            || request.conversation_id.as_ref() != Some(&grant.conversation)
            || self.busy.contains(&request.request_id)
            || self.outputs.contains_key(&request.request_id)
        {
            return false;
        }
        let matches = match &request.computer {
            Some(ClientTask::Capabilities) => grant.task.is_none(),
            Some(ClientTask::Codex { task, .. }) => grant.task.as_ref() == Some(task),
            _ => false,
        };
        if matches {
            self.cli = None;
            self.busy.insert(request.request_id.clone());
        }
        matches
    }

    pub fn retain(&mut self, generation: u64, scope: Option<&str>, requests: &[InputRequest]) {
        if self.generation != generation {
            self.cli = None;
            self.busy.clear();
            self.outputs.clear();
            self.completed.clear();
            self.generation = generation;
        }
        // Busy operations belong to their original request even when another chat is selected.
        // Only a loaded snapshot of their own conversation can retire a saved result.
        if let Some(scope) = scope {
            self.completed.retain(|id, conversation| {
                let still_present = requests.iter().any(|request| request.request_id == *id);
                if conversation.as_deref() == Some(scope) && !still_present {
                    self.busy.remove(id);
                    false
                } else {
                    true
                }
            });
            self.outputs.retain(|_, (request, _)| {
                request.conversation_id.as_deref() != Some(scope) || requests.contains(request)
            });
        }
    }
}

#[derive(serde::Deserialize)]
struct PendingRequests {
    items: Vec<InputRequest>,
}

#[derive(Debug)]
enum SubmitError {
    Stale,
    Api(crate::client::ApiError),
}

async fn submit_if_pending(
    api: &crate::client::ApiClient,
    request: &InputRequest,
    output: Option<String>,
) -> Result<(), SubmitError> {
    let pending: PendingRequests = api
        .get("/api/input-requests")
        .await
        .map_err(SubmitError::Api)?;
    if !pending.items.contains(request) {
        return Err(SubmitError::Stale);
    }
    api.answer_chat_input(
        &request.request_id,
        output.map(|output| serde_json::json!({"output": output})),
    )
    .await
    .map_err(SubmitError::Api)?;
    Ok(())
}

pub(crate) trait ClientRequestHost: Sized + 'static {
    fn client_request_app_state(&self) -> &Entity<AppState>;
    fn client_request_state(&self) -> &ClientRequestState;
    fn client_request_state_mut(&mut self) -> &mut ClientRequestState;
    fn client_request_present(&self, request: &InputRequest, cx: &App) -> bool;
    fn client_request_sent(&mut self, _cx: &mut Context<Self>) {}

    fn client_request_connected(&self, generation: u64, cx: &gpui::App) -> bool {
        let state = self.client_request_app_state().read(cx);
        state.connection_generation == generation
            && state.server_status.is_ready()
            && state.api.is_some()
    }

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

    fn dispatch_cli(&mut self, requests: &[InputRequest], cx: &mut Context<Self>) {
        let generation = self
            .client_request_app_state()
            .read(cx)
            .connection_generation;
        if self.client_request_state().generation != generation
            || self.client_request_state().cli.is_none()
        {
            return;
        }
        for request in requests {
            if let Some(task) = &request.computer
                && self.client_request_live(request, generation, cx)
                && self.client_request_state_mut().take_cli(request)
            {
                self.perform_client_request(request.clone(), task.clone(), generation, None, cx);
                cx.notify();
                break;
            }
        }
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
        if let Some(output) = self
            .client_request_state()
            .outputs
            .get(&request.request_id)
            .filter(|(original, _)| original == &request)
            .map(|(_, output)| output.clone())
        {
            self.client_request_state_mut()
                .busy
                .insert(request.request_id.clone());
            self.send_client_response(request, generation, Some(output), cx);
            cx.notify();
            return;
        }
        if matches!(task, ClientTask::Read { .. }) {
            self.client_request_state_mut()
                .busy
                .insert(request.request_id.clone());
            cx.notify();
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
                        this.client_request_state_mut()
                            .busy
                            .remove(&request.request_id);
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
                if !this.client_request_connected(generation, cx) {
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
                this.client_request_state_mut().outputs.insert(
                    request.request_id.clone(),
                    (request.clone(), output.clone()),
                );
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
        if !self.client_request_connected(generation, cx) {
            return;
        }
        let state = self.client_request_app_state().read(cx);
        let Some(api) = state.api.clone() else { return };
        let runtime = state.runtime().clone();
        let original = request.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        runtime.spawn(async move {
            let result = submit_if_pending(&api, &original, output).await;
            let _ = tx.send(result);
        });
        cx.spawn(async move |this, cx| {
            let result = rx.await;
            let _ = this.update(cx, |this, cx| {
                if !this.client_request_connected(generation, cx) {
                    return;
                }
                match result {
                    Ok(Ok(())) => {
                        if request.conversation_id.is_some() {
                            this.client_request_state_mut().completed.insert(
                                request.request_id.clone(),
                                request.conversation_id.clone(),
                            );
                        } else {
                            this.client_request_state_mut()
                                .busy
                                .remove(&request.request_id);
                        }
                        this.client_request_state_mut()
                            .outputs
                            .remove(&request.request_id);
                        this.client_request_sent(cx);
                    }
                    Ok(Err(SubmitError::Stale)) => {
                        this.client_request_state_mut()
                            .busy
                            .remove(&request.request_id);
                        this.client_request_state_mut()
                            .outputs
                            .remove(&request.request_id);
                        this.client_request_sent(cx);
                    }
                    error => {
                        this.client_request_state_mut()
                            .busy
                            .remove(&request.request_id);
                        this.client_request_app_state().update(cx, |state, cx| {
                            state.last_error = Some(match error {
                                Ok(Err(SubmitError::Api(error))) => error.message,
                                _ => "Could not send the response.".to_owned(),
                            });
                            cx.notify();
                        });
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    fn request(id: &str, conversation: &str) -> InputRequest {
        serde_json::from_value(serde_json::json!({
            "requestId": id, "agentId": "builder", "conversationId": conversation,
            "computer": {"kind": "capabilities"},
            "payload": {"spec": {"title": "Check?", "fields": []}}
        }))
        .unwrap()
    }

    #[test]
    fn cli_requires_the_same_local_instruction_chat_and_connection_once() {
        let mut state = ClientRequestState::default();
        let mut req = request("id", "chat");
        state.record_message(1, "chat".into(), "Why use Codex CLI?");
        assert!(!state.take_cli(&req));
        state.record_message(1, "chat".into(), "Check Codex CLI");
        assert!(!state.take_cli(&request("other", "peer")));
        assert!(state.take_cli(&req));
        assert!(!state.take_cli(&request("replay", "chat")));
        req.request_id = "run".into();
        state.record_message(1, "chat".into(), "Dùng Codex CLI để review");
        assert!(!state.take_cli(&req));
        for (prompt, expected) in [("other", false), ("review", true)] {
            req.computer = Some(ClientTask::Codex {
                task: prompt.into(),
                timeout_seconds: 30,
            });
            assert_eq!(state.take_cli(&req), expected);
        }
        req.request_id = "again".into();
        assert!(!state.take_cli(&req));
        state.record_message(1, "chat".into(), "Run Codex: review");
        state.retain(2, None, &[]);
        assert!(!state.take_cli(&req));
    }

    #[test]
    fn cli_command_expires_and_can_be_superseded_before_dispatch() {
        let mut state = ClientRequestState::default();
        let mut req = request("run", "thread");
        req.computer = Some(ClientTask::Codex {
            task: "inspect".into(),
            timeout_seconds: 30,
        });
        let send = |state: &mut ClientRequestState, text| {
            state.record_message(1, "thread".into(), text);
        };
        send(&mut state, "Run Codex: inspect");
        send(&mut state, "Stop");
        assert!(!state.take_cli(&req));
        send(&mut state, "Run Codex: inspect");
        state.cli.as_mut().unwrap().issued -= std::time::Duration::from_secs(601);
        assert!(!state.take_cli(&req));
        send(&mut state, "Run Codex: inspect");
        assert!(state.take_cli(&req));
    }

    #[test]
    fn saved_results_survive_switch_and_are_scoped_to_request_and_server() {
        let original = request("r1", "desktop-peer:builder");
        let mut state = ClientRequestState::default();
        state.busy.insert("r1".into());
        state
            .outputs
            .insert("r1".into(), (original.clone(), "result".into()));
        state.retain(0, Some("desktop-peer:reviewer"), &[]);
        assert!(state.busy.contains("r1"));
        assert!(state.outputs.contains_key("r1"));
        state.retain(0, None, &[]);
        assert!(state.outputs.contains_key("r1"));
        state.retain(
            0,
            Some("desktop-peer:builder"),
            std::slice::from_ref(&original),
        );
        assert!(state.outputs.contains_key("r1"));
        state
            .completed
            .insert("r1".into(), Some("desktop-peer:builder".into()));
        state.retain(0, Some("desktop-peer:reviewer"), &[]);
        assert!(state.busy.contains("r1"));
        state.retain(0, Some("desktop-peer:builder"), &[]);
        assert!(!state.outputs.contains_key("r1"));
        assert!(!state.busy.contains("r1"));
        state.busy.insert("other".into());
        state.retain(1, None, &[]);
        assert!(state.busy.is_empty());
    }

    #[tokio::test]
    async fn submission_requires_the_same_pending_request() {
        use axum::{
            Json, Router,
            routing::{get, post},
        };
        let original = request("r1", "desktop-peer:builder");
        let posted = Arc::new(AtomicUsize::new(0));
        let response = original.clone();
        let count = Arc::clone(&posted);
        let app = Router::new()
            .route(
                "/api/input-requests",
                get(move || {
                    let response = response.clone();
                    async move { Json(serde_json::json!({"items": [response]})) }
                }),
            )
            .route(
                "/api/input-requests/:id",
                post(move || {
                    let count = Arc::clone(&count);
                    async move {
                        count.fetch_add(1, Ordering::SeqCst);
                        Json(serde_json::json!({"requestId":"r1", "status":"submitted"}))
                    }
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let api =
            crate::client::ApiClient::new(format!("http://{address}"), &"00".repeat(32)).unwrap();
        let wrong_conversation = request("r1", "desktop-peer:reviewer");
        assert!(matches!(
            submit_if_pending(&api, &wrong_conversation, Some("result".into())).await,
            Err(SubmitError::Stale)
        ));
        assert_eq!(posted.load(Ordering::SeqCst), 0);
        let result = submit_if_pending(&api, &original, Some("result".into())).await;
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(posted.load(Ordering::SeqCst), 1);
        server.abort();
    }
}
