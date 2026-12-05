//! A bot's event triggers in a dialog: list, create, edit, test fire, enable or
//! disable, deliveries audit and delete (routes `/api/event-triggers`).

pub mod model;

#[cfg(test)]
mod triggers_tests;

/// Fixture seam for `capture_ui`: the dialog normally loads its list from the server.
#[cfg(feature = "visual-snapshot")]
pub mod snapshot {
    use std::cell::RefCell;

    use serde_json::Value;

    thread_local! {
        static FIXTURE: RefCell<Option<Value>> = const { RefCell::new(None) };
    }

    /// Seeds every dialog opened on this thread from now on; `None` clears it.
    pub fn set(fixture: Option<Value>) {
        FIXTURE.with(|f| *f.borrow_mut() = fixture);
    }

    pub(super) fn current() -> Option<Value> {
        FIXTURE.with(|f| f.borrow().clone())
    }
}

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement, Render, SharedString, Styled, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon, IconName, Sizable as _, WindowExt as _, checkbox::Checkbox, h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    v_flex,
};
use reqwest::Method;
use serde_json::{Value, json};

use crate::client::{ApiClient, ApiError};
use crate::fonts::MONO_FONT_FAMILY;
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme, RADIUS_MD, RushTheme, TYPE_MICRO, TYPE_SECONDARY, destructive_button,
    dialog_entrance, dialog_surface, field_area, field_control, ghost_button, primary_button,
    secondary_button, segmented_control,
};
use crate::views::routines::model::{Items, SERVER_NOT_CONNECTED, format_stamp, list_after_read};

use self::model::{
    EventTriggerDeliveryItem, EventTriggerItem, FireTriggerOutcome, TriggerDraft, TrustLevel,
    cooldown_label, default_test_event, delivery_status_label, trust_label,
};

const LIST_REFRESH: Duration = Duration::from_secs(5);
const DIALOG_WIDTH: f32 = 620.0;
const DELIVERIES_LIMIT: usize = 20;

#[derive(Debug, Clone)]
enum Form {
    Closed,
    New,
    Edit(String),
}

pub struct TriggersDialog {
    app_state: Entity<AppState>,
    agent_id: String,
    triggers: Option<Result<Vec<EventTriggerItem>, String>>,
    loading: bool,
    form: Form,
    draft: TriggerDraft,
    name_input: Entity<InputState>,
    source_input: Entity<InputState>,
    filter_input: Entity<InputState>,
    cooldown_input: Entity<InputState>,
    prompt_input: Entity<TextareaState>,
    form_error: Option<String>,
    saving: bool,
    busy_id: Option<String>,
    list_generation: u64,
    form_generation: u64,
    deliveries_loading: HashSet<String>,
    action_error: Option<String>,
    fire_notice: Option<String>,
    confirm_delete: Option<String>,
    deliveries_open: Option<String>,
    deliveries: HashMap<String, Result<Vec<EventTriggerDeliveryItem>, String>>,
    _poll: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// Opens the event triggers dialog for one bot.
pub fn open_triggers_dialog(
    app_state: Entity<AppState>,
    agent_id: String,
    name: String,
    window: &mut Window,
    cx: &mut App,
) {
    let title: SharedString = format!("{name} event triggers").into();
    let dialog = cx.new(|cx| TriggersDialog::new(app_state, agent_id, window, cx));
    window.open_dialog(cx, move |d, _, cx| {
        d.title(title.clone())
            .w(px(DIALOG_WIDTH))
            .child(dialog.clone())
            .entrance(dialog_entrance())
            .map(|d| dialog_surface(d, cx.rush_theme()))
    });
}

impl TriggersDialog {
    fn new(
        app_state: Entity<AppState>,
        agent_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("PR review webhook"));
        let submit_on_enter = cx.subscribe(&name_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(cx);
            }
        });
        let source_input = cx.new(|cx| InputState::new(window, cx).placeholder("github"));
        let filter_input = cx.new(|cx| InputState::new(window, cx).placeholder("* or pull_request.*"));
        let cooldown_input = cx.new(|cx| InputState::new(window, cx).placeholder("60"));
        let prompt_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 6)
                .placeholder("Handle {{event}} cleanly:\n{{payload}}")
        });
        let mut dialog = Self {
            app_state,
            agent_id,
            triggers: None,
            loading: false,
            form: Form::Closed,
            draft: TriggerDraft::new(),
            name_input,
            source_input,
            filter_input,
            cooldown_input,
            prompt_input,
            form_error: None,
            saving: false,
            busy_id: None,
            list_generation: 0,
            form_generation: 0,
            deliveries_loading: HashSet::new(),
            action_error: None,
            fire_notice: None,
            confirm_delete: None,
            deliveries_open: None,
            deliveries: HashMap::new(),
            _poll: None,
            _subscriptions: vec![submit_on_enter],
        };
        #[cfg(feature = "visual-snapshot")]
        if let Some(fixture) = snapshot::current() {
            let list: Option<Items<EventTriggerItem>> = serde_json::from_value(fixture.clone()).ok();
            dialog.triggers = Some(Ok(list.map(|l| l.items).unwrap_or_default()));
            if let Some(deliveries) = fixture.get("deliveries").and_then(Value::as_object) {
                for (id, items) in deliveries {
                    let items: Vec<EventTriggerDeliveryItem> =
                        serde_json::from_value(items.clone()).unwrap_or_default();
                    dialog.deliveries.insert(id.clone(), Ok(items));
                }
            }
            dialog.deliveries_open = fixture
                .get("deliveriesOpen")
                .and_then(Value::as_str)
                .map(str::to_owned);
            match fixture.get("form").and_then(Value::as_str) {
                Some("new") => dialog.open_form(Form::New, window, cx),
                Some(id) => dialog.open_form(Form::Edit(id.to_owned()), window, cx),
                None => {}
            }
            dialog.form_error = fixture
                .get("formError")
                .and_then(Value::as_str)
                .map(str::to_owned);
            dialog.fire_notice = fixture
                .get("fireNotice")
                .and_then(Value::as_str)
                .map(str::to_owned);
            return dialog;
        }
        dialog.reload(cx);
        dialog._poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LIST_REFRESH).await;
                if this.update(cx, |view, cx| view.poll(cx)).is_err() {
                    break;
                }
            }
        }));
        dialog
    }

    fn run<T, F>(
        &self,
        cx: &mut Context<Self>,
        fut: F,
        on_done: impl FnOnce(&mut Self, Result<T, ApiError>, &mut Context<Self>) + 'static,
    ) where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, ApiError>> + Send + 'static,
    {
        let rt = self.app_state.read(cx).runtime().clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt.spawn(async move {
            let _ = tx.send(fut.await);
        });
        cx.spawn(async move |this, cx| {
            if let Ok(result) = rx.await {
                let _ = this.update(cx, |view, cx| {
                    on_done(view, result, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        if !self.loading {
            self.reload(cx);
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            if self.triggers.is_none() {
                self.triggers = Some(Err("The server is not connected.".to_owned()));
            }
            return;
        };
        self.loading = true;
        self.list_generation += 1;
        let generation = self.list_generation;
        let path = format!(
            "/api/event-triggers?targetBotId={}",
            ApiClient::path_segment(&self.agent_id)
        );
        self.run(
            cx,
            async move { api.get::<Items<EventTriggerItem>>(&path).await },
            move |view, result, _| {
                if generation != view.list_generation {
                    return;
                }
                view.loading = false;
                view.triggers = list_after_read(
                    view.triggers.take(),
                    result.map(|r| r.items).map_err(|e| e.message),
                );
            },
        );
        if let Some(id) = self.deliveries_open.clone() {
            self.load_deliveries(id, cx);
        }
    }

    fn load_deliveries(&mut self, id: String, cx: &mut Context<Self>) {
        if self.deliveries_loading.contains(&id) {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.deliveries_loading.insert(id.clone());
        let path = format!(
            "/api/event-triggers/{}/deliveries?limit={DELIVERIES_LIMIT}",
            ApiClient::path_segment(&id)
        );
        self.run(
            cx,
            async move { api.get::<Items<EventTriggerDeliveryItem>>(&path).await },
            move |view, result, _| {
                view.deliveries_loading.remove(&id);
                let previous = view.deliveries.remove(&id);
                if let Some(next) =
                    list_after_read(previous, result.map(|r| r.items).map_err(|e| e.message))
                {
                    view.deliveries.insert(id, next);
                }
            },
        );
    }

    fn open_form(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        self.draft = match &form {
            Form::Edit(id) => {
                let found = self
                    .triggers
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .and_then(|list| list.iter().find(|t| &t.id == id))
                    .map(TriggerDraft::from_trigger);
                match found {
                    Some(draft) => draft,
                    None => {
                        self.action_error = Some("This trigger no longer exists.".to_owned());
                        cx.notify();
                        return;
                    }
                }
            }
            _ => TriggerDraft::new(),
        };
        self.form_generation += 1;
        let draft = self.draft.clone();
        for (input, value) in [
            (&self.name_input, draft.name),
            (&self.source_input, draft.source),
            (&self.filter_input, draft.event_filter),
            (&self.cooldown_input, draft.cooldown_seconds),
        ] {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.prompt_input
            .update(cx, |input, cx| input.set_value(draft.prompt_template, window, cx));
        self.form = form;
        self.form_error = None;
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.form_error = Some(SERVER_NOT_CONNECTED.to_owned());
            cx.notify();
            return;
        };
        self.draft.name = self.name_input.read(cx).value().to_string();
        self.draft.source = self.source_input.read(cx).value().to_string();
        self.draft.event_filter = self.filter_input.read(cx).value().to_string();
        self.draft.cooldown_seconds = self.cooldown_input.read(cx).value().to_string();
        self.draft.prompt_template = self.prompt_input.read(cx).value().to_string();
        let (method, path, body) = match &self.form {
            Form::Closed => return,
            Form::New => (
                Method::POST,
                "/api/event-triggers".to_owned(),
                self.draft.create_body(&self.agent_id),
            ),
            Form::Edit(id) => (
                Method::PATCH,
                format!("/api/event-triggers/{}", ApiClient::path_segment(id)),
                self.draft.update_body(),
            ),
        };
        let body = match body {
            Ok(body) => body,
            Err(message) => {
                self.form_error = Some(message.to_owned());
                cx.notify();
                return;
            }
        };
        self.saving = true;
        self.form_error = None;
        cx.notify();
        let form_generation = self.form_generation;
        self.run(
            cx,
            async move { api.send_json::<Value>(method, &path, Some(&body)).await },
            move |view, result, cx| {
                view.saving = false;
                match result {
                    Ok(_) => {
                        if view.form_generation == form_generation {
                            view.form = Form::Closed;
                            view.form_generation += 1;
                        }
                        view.reload(cx);
                    }
                    Err(err) => view.form_error = Some(err.message),
                }
            },
        );
    }

    fn act(
        &mut self,
        id: String,
        method: Method,
        body: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        if self.busy_id.is_some() {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.action_error = Some(SERVER_NOT_CONNECTED.to_owned());
            cx.notify();
            return;
        };
        let path = format!("/api/event-triggers/{}", ApiClient::path_segment(&id));
        self.busy_id = Some(id.clone());
        self.action_error = None;
        self.fire_notice = None;
        cx.notify();
        self.run(
            cx,
            async move { api.send_json::<Value>(method, &path, body.as_ref()).await },
            move |view, result, cx| {
                view.busy_id = None;
                if view.confirm_delete.as_deref() == Some(id.as_str()) {
                    view.confirm_delete = None;
                }
                if let Err(err) = result {
                    view.action_error = Some(err.message);
                }
                view.reload(cx);
            },
        );
    }

    fn test_fire(&mut self, trigger: &EventTriggerItem, cx: &mut Context<Self>) {
        if self.busy_id.is_some() {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.action_error = Some(SERVER_NOT_CONNECTED.to_owned());
            cx.notify();
            return;
        };
        let id = trigger.id.clone();
        let event_type = default_test_event(&trigger.event_filter);
        let body = json!({
            "eventType": event_type,
            "payload": {
                "test": true,
                "source": trigger.source,
            }
        });
        let path = format!("/api/event-triggers/{}/fire", ApiClient::path_segment(&id));
        self.busy_id = Some(id.clone());
        self.action_error = None;
        self.fire_notice = None;
        cx.notify();
        self.run(
            cx,
            async move { api.post_json::<FireTriggerOutcome>(&path, Some(&body)).await },
            move |view, result, cx| {
                view.busy_id = None;
                match result {
                    Ok(outcome) => {
                        let status = delivery_status_label(&outcome.delivery.status);
                        let detail = outcome
                            .delivery
                            .detail
                            .as_deref()
                            .filter(|d| !d.trim().is_empty())
                            .map(|d| format!(" — {d}"))
                            .unwrap_or_default();
                        view.fire_notice = Some(format!(
                            "Test fire ({}): {status}{detail}",
                            outcome.delivery.event_type
                        ));
                        view.deliveries_open = Some(id.clone());
                        view.reload(cx);
                    }
                    Err(err) => {
                        view.action_error = Some(err.message);
                    }
                }
            },
        );
    }

    fn render_form(&self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let editing = matches!(self.form, Form::Edit(_));
        let entity = cx.entity();

        let trust = segmented_control(
            "trigger-trust",
            &[
                (TrustLevel::External, "External"),
                (TrustLevel::Operator, "Operator"),
            ],
            self.draft.trust_level,
            rush,
            {
                let entity = entity.clone();
                move |level, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.draft.trust_level = level;
                        cx.notify();
                    });
                }
            },
        );

        let enabled = Checkbox::new("trigger-enabled")
            .checked(self.draft.enabled)
            .label("Enabled")
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.draft.enabled = *checked;
                cx.notify();
            }));

        v_flex()
            .w_full()
            .p_3()
            .gap_3()
            .rounded(RADIUS_MD)
            .bg(rush.item)
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_end()
                    .child(field("Trigger name", field_control(Input::new(&self.name_input)), rush).flex_1())
                    .child(
                        field("Source", field_control(Input::new(&self.source_input)), rush)
                            .flex_shrink_0()
                            .w(px(180.0)),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_end()
                    .child(
                        field("Event filter", field_control(Input::new(&self.filter_input)), rush).flex_1(),
                    )
                    .child(
                        field("Cooldown (seconds)", field_control(Input::new(&self.cooldown_input)), rush)
                            .flex_shrink_0()
                            .w(px(150.0)),
                    ),
            )
            .child(
                v_flex()
                    .w_full()
                    .gap_1()
                    .child(field("Trust framing", h_flex().child(trust), rush))
                    .child(text(
                        match self.draft.trust_level {
                            TrustLevel::External => {
                                "External payloads wake the bot quarantined as untrusted third_party data."
                            }
                            TrustLevel::Operator => {
                                "Operator triggers bypass third_party quarantine and run as operator-trusted events."
                            }
                        },
                        TYPE_MICRO,
                        rush.text_subtle,
                    )),
            )
            .child(field("Prompt template", field_area(Textarea::new(&self.prompt_input)), rush))
            .child(enabled)
            .when_some(self.form_error.as_deref(), |this, err| this.child(error_line(err, rush)))
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_end()
                    .child(
                        ghost_button("trigger-cancel")
                            .small()
                            .label("Cancel")
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.form = Form::Closed;
                                this.form_generation += 1;
                                this.form_error = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        primary_button("trigger-save")
                            .small()
                            .label(match (self.saving, editing) {
                                (true, true) => "Saving…",
                                (true, false) => "Creating…",
                                (false, true) => "Save changes",
                                (false, false) => "Create trigger",
                            })
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
            .into_any_element()
    }

    fn render_trigger(
        &self,
        trigger: &EventTriggerItem,
        ix: usize,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.busy_id.is_some();
        let confirming = self.confirm_delete.as_deref() == Some(trigger.id.as_str());
        let deliveries_open = self.deliveries_open.as_deref() == Some(trigger.id.as_str());

        let meta = [
            format!("Source: {}", trigger.source),
            format!("Filter: {}", trigger.event_filter),
            trust_label(&trigger.trust_level).to_owned(),
            cooldown_label(trigger.cooldown_seconds),
            if trigger.enabled { "Enabled" } else { "Disabled" }.to_owned(),
        ];

        let id = trigger.id.clone();
        let enabled = trigger.enabled;
        let snapshot_trigger = trigger.clone();
        let mut actions = h_flex().gap_1().flex_wrap().child(
            secondary_button(("trigger-fire", ix))
                .small()
                .label("Test fire")
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.test_fire(&snapshot_trigger, cx);
                })),
        );
        actions = actions
            .child(
                ghost_button(("trigger-edit", ix))
                    .small()
                    .label("Edit")
                    .disabled(busy)
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, window, cx| this.open_form(Form::Edit(id.clone()), window, cx)
                    })),
            )
            .child(
                ghost_button(("trigger-toggle", ix))
                    .small()
                    .label(if enabled { "Disable" } else { "Enable" })
                    .disabled(busy)
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| {
                            this.act(
                                id.clone(),
                                Method::PATCH,
                                Some(json!({ "enabled": !enabled })),
                                cx,
                            )
                        }
                    })),
            )
            .child(
                ghost_button(("trigger-deliveries", ix))
                    .small()
                    .label(if deliveries_open { "Hide deliveries" } else { "Deliveries" })
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| {
                            if this.deliveries_open.as_deref() == Some(id.as_str()) {
                                this.deliveries_open = None;
                            } else {
                                this.deliveries_open = Some(id.clone());
                                this.load_deliveries(id.clone(), cx);
                            }
                            cx.notify();
                        }
                    })),
            );
        actions = if confirming {
            actions
                .child(
                    destructive_button(("trigger-delete-confirm", ix))
                        .small()
                        .label("Delete trigger")
                        .disabled(busy)
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, _, cx| this.act(id.clone(), Method::DELETE, None, cx)
                        })),
                )
                .child(
                    ghost_button(("trigger-delete-cancel", ix))
                        .small()
                        .label("Keep it")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_delete = None;
                            cx.notify();
                        })),
                )
        } else {
            actions.child(
                ghost_button(("trigger-delete", ix))
                    .small()
                    .label("Delete")
                    .disabled(busy)
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| {
                            this.confirm_delete = Some(id.clone());
                            cx.notify();
                        }
                    })),
            )
        };

        let deliveries_el: Option<AnyElement> =
            deliveries_open.then(|| match self.deliveries.get(&trigger.id) {
                None => {
                    text("Loading deliveries…", TYPE_MICRO, rush.text_muted).into_any_element()
                }
                Some(Err(err)) => error_line(err, rush),
                Some(Ok(items)) if items.is_empty() => {
                    text("No deliveries recorded yet.", TYPE_MICRO, rush.text_muted)
                        .into_any_element()
                }
                Some(Ok(items)) => v_flex()
                    .w_full()
                    .gap_1()
                    .children(items.iter().map(|item| {
                        let status_color = match item.status.as_str() {
                            "dispatched" => rush.success,
                            "blocked" => rush.danger,
                            "cooldown" | "filtered" | "deduped" => rush.attention,
                            _ => rush.text_muted,
                        };
                        let detail = item
                            .detail
                            .as_deref()
                            .filter(|d| !d.trim().is_empty())
                            .map(|d| format!("{} — {d}", item.event_type))
                            .unwrap_or_else(|| item.event_type.clone());
                        h_flex()
                            .w_full()
                            .gap_3()
                            .items_start()
                            .child(
                                text(
                                    delivery_status_label(&item.status),
                                    TYPE_MICRO,
                                    status_color,
                                )
                                .w(px(110.0))
                                .flex_shrink_0(),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(TYPE_MICRO)
                                    .text_color(rush.text_muted)
                                    .flex_1()
                                    .min_w_0()
                                    .child(detail),
                            )
                            .child(
                                text(format_stamp(&item.created_at), TYPE_MICRO, rush.text_subtle)
                                    .flex_shrink_0(),
                            )
                    }))
                    .into_any_element(),
            });

        v_flex()
            .id(("trigger-row", ix))
            .w_full()
            .p_3()
            .gap_1()
            .rounded(RADIUS_MD)
            .bg(rush.item)
            .child(text(trigger.name.clone(), TYPE_SECONDARY, rush.text))
            .child(text(meta.join(" · "), TYPE_MICRO, rush.text_muted))
            .child(text(trigger.prompt_template.clone(), TYPE_MICRO, rush.text_subtle).line_clamp(2))
            .when_some(trigger.last_fired_at.as_deref(), |this, last| {
                this.child(text(
                    format!("Last fired: {}", format_stamp(last)),
                    TYPE_MICRO,
                    rush.text_subtle,
                ))
            })
            .child(div().pt_1().child(actions))
            .when_some(deliveries_el, |this, el| this.child(div().pt_1().child(el)))
            .into_any_element()
    }
}

impl Render for TriggersDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let form_open = !matches!(self.form, Form::Closed);

        let header = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .justify_between()
            .child(text(
                "Event rules that wake this bot when matching webhooks or events arrive.",
                TYPE_MICRO,
                rush.text_muted,
            ))
            .child(
                secondary_button("trigger-new")
                    .small()
                    .label(if form_open { "Close" } else { "New trigger" })
                    .disabled(self.saving)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if form_open {
                            this.form = Form::Closed;
                            this.form_generation += 1;
                            this.form_error = None;
                            cx.notify();
                        } else {
                            this.open_form(Form::New, window, cx)
                        }
                    })),
            );

        let mut body = v_flex().w_full().gap_3().text_size(TYPE_SECONDARY).child(header);
        if form_open {
            body = body.child(self.render_form(&rush, cx));
        }
        if let Some(notice) = self.fire_notice.clone() {
            body = body.child(text(notice, TYPE_MICRO, rush.success));
        }
        if let Some(err) = self.action_error.clone() {
            body = body.child(error_line(&err, &rush));
        }

        let list: AnyElement = match self.triggers.clone() {
            None => text("Loading event triggers…", TYPE_MICRO, rush.text_muted).into_any_element(),
            Some(Err(err)) => v_flex()
                .gap_2()
                .child(error_line(&format!("Unable to load event triggers: {err}"), &rush))
                .child(
                    secondary_button("trigger-retry")
                        .small()
                        .label("Try again")
                        .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                )
                .into_any_element(),
            Some(Ok(list)) if list.is_empty() => v_flex()
                .gap_0p5()
                .child(text("No event triggers yet", TYPE_SECONDARY, rush.text))
                .child(text(
                    "Add a trigger to wake this bot automatically from external webhooks or operator events.",
                    TYPE_MICRO,
                    rush.text_muted,
                ))
                .into_any_element(),
            Some(Ok(list)) => v_flex()
                .w_full()
                .gap_2()
                .children(
                    list.iter()
                        .enumerate()
                        .map(|(ix, t)| self.render_trigger(t, ix, &rush, cx)),
                )
                .into_any_element(),
        };
        body.child(list)
    }
}

fn text(value: impl Into<SharedString>, size: gpui::Pixels, color: gpui::Hsla) -> gpui::Div {
    div()
        .text_size(size)
        .line_height(px(if size == TYPE_MICRO { 16.0 } else { 18.0 }))
        .text_color(color)
        .child(value.into())
}

fn error_line(message: &str, rush: &RushTheme) -> AnyElement {
    h_flex()
        .gap_1p5()
        .items_start()
        .child(Icon::new(IconName::CircleX).size(px(14.0)).text_color(rush.danger))
        .child(text(message.to_owned(), TYPE_MICRO, rush.danger))
        .into_any_element()
}

fn field(label: impl Into<SharedString>, control: impl IntoElement, rush: &RushTheme) -> gpui::Div {
    v_flex()
        .gap_1()
        .child(text(label, TYPE_MICRO, rush.text_muted))
        .child(control)
}
