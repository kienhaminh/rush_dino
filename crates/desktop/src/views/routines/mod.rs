//! A bot's routines in a dialog: list, create, edit, run, enable or disable, history and
//! delete (web `AgentLoopsPanel` in the Bot Info panel, routes `/api/agent-loops`).

pub mod model;

#[cfg(test)]
mod routines_tests;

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

use std::collections::HashMap;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement, Render, SharedString, Styled, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon, IconName, Sizable as _, WindowExt as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde_json::Value;

use crate::client::{ApiClient, ApiError};
use crate::fonts::MONO_FONT_FAMILY;
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme, RADIUS_MD, RushTheme, TYPE_MICRO, TYPE_SECONDARY, action_icon,
    destructive_button, dialog_entrance, dialog_surface, field_area, field_control, ghost_button,
    primary_button, secondary_button, segmented_control,
};

use self::model::{
    Cadence, Items, MODEL_TIERS, RoutineDraft, RoutineLoop, RoutineRun, Timezone, format_stamp,
    schedule_label, status_label,
};

/// How often the list refreshes while the dialog is open (web `refetchInterval`).
const LIST_REFRESH: Duration = Duration::from_secs(5);
const DIALOG_WIDTH: f32 = 600.0;
/// Web `LoopHistory` asks for the last 10 runs.
const RUN_HISTORY_LIMIT: usize = 10;

#[derive(Debug, Clone)]
enum Form {
    Closed,
    New,
    Edit(String),
}

pub struct RoutinesDialog {
    app_state: Entity<AppState>,
    agent_id: String,
    routines: Option<Result<Vec<RoutineLoop>, String>>,
    loading: bool,
    form: Form,
    draft: RoutineDraft,
    name_input: Entity<InputState>,
    prompt_input: Entity<TextareaState>,
    interval_input: Entity<InputState>,
    cron_input: Entity<InputState>,
    form_error: Option<String>,
    saving: bool,
    /// Routine with an action in flight (its buttons are locked meanwhile).
    busy_id: Option<String>,
    /// Bumped by every list read; only the newest read's answer is applied, so a poll sent
    /// before a change can never redraw the old state.
    list_generation: u64,
    /// Bumped whenever the form opens or closes, so a save only closes the form it came from.
    form_generation: u64,
    runs_loading: std::collections::HashSet<String>,
    action_error: Option<String>,
    confirm_delete: Option<String>,
    history_open: Option<String>,
    runs: HashMap<String, Result<Vec<RoutineRun>, String>>,
    _poll: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// Opens the routines dialog for one bot.
pub fn open_routines_dialog(
    app_state: Entity<AppState>,
    agent_id: String,
    name: String,
    open_create: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let title: SharedString = format!("{name} routines").into();
    let dialog = cx.new(|cx| RoutinesDialog::new(app_state, agent_id, open_create, window, cx));
    window.open_dialog(cx, move |d, _, cx| {
        d.title(title.clone())
            .w(px(DIALOG_WIDTH))
            .child(dialog.clone())
            .entrance(dialog_entrance())
            .map(|d| dialog_surface(d, cx.rush_theme()))
    });
}

impl RoutinesDialog {
    fn new(
        app_state: Entity<AppState>,
        agent_id: String,
        open_create: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Morning briefing"));
        let submit_on_enter = cx.subscribe(&name_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(cx);
            }
        });
        let prompt_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 6)
                .placeholder("Check unread work, summarize status, and raise blockers.")
        });
        let interval_input = cx.new(|cx| InputState::new(window, cx).placeholder("300"));
        let cron_input = cx.new(|cx| InputState::new(window, cx).placeholder("0 * * * *"));
        let mut dialog = Self {
            app_state,
            agent_id,
            routines: None,
            loading: false,
            form: Form::Closed,
            draft: RoutineDraft::new(),
            name_input,
            prompt_input,
            interval_input,
            cron_input,
            form_error: None,
            saving: false,
            busy_id: None,
            list_generation: 0,
            form_generation: 0,
            runs_loading: std::collections::HashSet::new(),
            action_error: None,
            confirm_delete: None,
            history_open: None,
            runs: HashMap::new(),
            _poll: None,
            _subscriptions: vec![submit_on_enter],
        };
        #[cfg(feature = "visual-snapshot")]
        if let Some(fixture) = snapshot::current() {
            // `{"items": [...], "runs": {"<id>": [...]}, "history": "<id>", "form": "new"|"<id>"}`
            let list: Option<Items<RoutineLoop>> = serde_json::from_value(fixture.clone()).ok();
            dialog.routines = Some(Ok(list.map(|l| l.items).unwrap_or_default()));
            if let Some(runs) = fixture.get("runs").and_then(Value::as_object) {
                for (id, items) in runs {
                    let items: Vec<RoutineRun> =
                        serde_json::from_value(items.clone()).unwrap_or_default();
                    dialog.runs.insert(id.clone(), Ok(items));
                }
            }
            dialog.history_open = fixture
                .get("history")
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
            return dialog;
        }
        if open_create {
            dialog.open_form(Form::New, window, cx);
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

    /// The 5 s poll: skipped while a read is already out.
    fn poll(&mut self, cx: &mut Context<Self>) {
        if !self.loading {
            self.reload(cx);
        }
    }

    /// Always sends a fresh read; an older read still in flight is ignored when it lands.
    fn reload(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            if self.routines.is_none() {
                self.routines = Some(Err("The server is not connected.".to_owned()));
            }
            return;
        };
        self.loading = true;
        self.list_generation += 1;
        let generation = self.list_generation;
        let path = format!(
            "/api/agent-loops?agentId={}",
            ApiClient::path_segment(&self.agent_id)
        );
        self.run(
            cx,
            async move { api.get::<Items<RoutineLoop>>(&path).await },
            move |view, result, _| {
                if generation != view.list_generation {
                    return;
                }
                view.loading = false;
                view.routines = model::list_after_read(
                    view.routines.take(),
                    result.map(|r| r.items).map_err(|e| e.message),
                );
            },
        );
        if let Some(id) = self.history_open.clone() {
            self.load_runs(id, cx);
        }
    }

    fn load_runs(&mut self, id: String, cx: &mut Context<Self>) {
        if self.runs_loading.contains(&id) {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.runs_loading.insert(id.clone());
        let path = format!(
            "/api/agent-loops/{}/runs?limit={RUN_HISTORY_LIMIT}",
            ApiClient::path_segment(&id)
        );
        self.run(
            cx,
            async move { api.get::<Items<RoutineRun>>(&path).await },
            move |view, result, _| {
                view.runs_loading.remove(&id);
                let previous = view.runs.remove(&id);
                if let Some(next) =
                    model::list_after_read(previous, result.map(|r| r.items).map_err(|e| e.message))
                {
                    view.runs.insert(id, next);
                }
            },
        );
    }

    fn open_form(&mut self, form: Form, window: &mut Window, cx: &mut Context<Self>) {
        self.draft = match &form {
            Form::Edit(id) => {
                let found = self
                    .routines
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .and_then(|list| list.iter().find(|r| &r.id == id))
                    .map(RoutineDraft::from_routine);
                match found {
                    Some(draft) => draft,
                    None => {
                        self.action_error = Some("This routine no longer exists.".to_owned());
                        cx.notify();
                        return;
                    }
                }
            }
            _ => RoutineDraft::new(),
        };
        self.form_generation += 1;
        let draft = self.draft.clone();
        for (input, value) in [
            (&self.name_input, draft.name),
            (&self.interval_input, draft.interval_secs),
            (&self.cron_input, draft.cron_expr),
        ] {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.prompt_input
            .update(cx, |input, cx| input.set_value(draft.prompt, window, cx));
        self.form = form;
        self.form_error = None;
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.form_error = Some(model::SERVER_NOT_CONNECTED.to_owned());
            cx.notify();
            return;
        };
        self.draft.name = self.name_input.read(cx).value().to_string();
        self.draft.prompt = self.prompt_input.read(cx).value().to_string();
        self.draft.interval_secs = self.interval_input.read(cx).value().to_string();
        self.draft.cron_expr = self.cron_input.read(cx).value().to_string();
        let (method, path, body) = match &self.form {
            Form::Closed => return,
            Form::New => (
                Method::POST,
                "/api/agent-loops".to_owned(),
                self.draft.create_body(&self.agent_id),
            ),
            Form::Edit(id) => (
                Method::PATCH,
                format!("/api/agent-loops/{}", ApiClient::path_segment(id)),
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
        suffix: &str,
        body: Option<Value>,
        cx: &mut Context<Self>,
    ) {
        if self.busy_id.is_some() {
            return;
        }
        let Some(api) = self.app_state.read(cx).api.clone() else {
            self.action_error = Some(model::SERVER_NOT_CONNECTED.to_owned());
            cx.notify();
            return;
        };
        let path = format!("/api/agent-loops/{}{suffix}", ApiClient::path_segment(&id));
        self.busy_id = Some(id.clone());
        self.action_error = None;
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
        .child(
            Icon::new(IconName::CircleX)
                .size(px(14.0))
                .text_color(rush.danger),
        )
        .child(text(message.to_owned(), TYPE_MICRO, rush.danger))
        .into_any_element()
}

fn field(label: impl Into<SharedString>, control: impl IntoElement, rush: &RushTheme) -> gpui::Div {
    v_flex()
        .w_full()
        .min_w_0()
        .gap_1p5()
        .child(text(label, TYPE_SECONDARY, rush.text))
        .child(control)
}

impl RoutinesDialog {
    fn render_form(&mut self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let editing = matches!(self.form, Form::Edit(_));
        let entity = cx.entity();

        let tier_label = MODEL_TIERS
            .iter()
            .find(|(v, _)| *v == self.draft.model_tier)
            .map(|(_, l)| *l)
            .unwrap_or("Agent default");
        let tier_menu = secondary_button("routine-tier")
            .small()
            .label(tier_label)
            .icon(IconName::ChevronDown)
            .dropdown_menu({
                let entity = entity.clone();
                let selected = self.draft.model_tier.clone();
                move |menu, _, _| {
                    MODEL_TIERS
                        .iter()
                        .fold(menu.min_w(px(160.0)), |menu, (value, label)| {
                            let entity = entity.clone();
                            menu.item(
                                PopupMenuItem::new(*label)
                                    .checked(*value == selected)
                                    .on_click(move |_, _, cx| {
                                        entity.update(cx, |this, cx| {
                                            this.draft.model_tier = (*value).to_owned();
                                            cx.notify();
                                        });
                                    }),
                            )
                        })
                }
            });

        let cadence_menu = secondary_button("routine-cadence")
            .small()
            .label(self.draft.cadence.label())
            .icon(IconName::ChevronDown)
            .dropdown_menu({
                let entity = entity.clone();
                let selected = self.draft.cadence;
                move |menu, _, _| {
                    Cadence::ALL
                        .iter()
                        .fold(menu.min_w(px(180.0)), |menu, cadence| {
                            let entity = entity.clone();
                            let cadence = *cadence;
                            menu.item(
                                PopupMenuItem::new(cadence.label())
                                    .checked(cadence == selected)
                                    .on_click(move |_, _, cx| {
                                        entity.update(cx, |this, cx| {
                                            this.draft.cadence = cadence;
                                            cx.notify();
                                        });
                                    }),
                            )
                        })
                }
            });

        let timezone = segmented_control(
            "routine-timezone",
            &[(Timezone::Local, "Local time"), (Timezone::Utc, "UTC")],
            self.draft.timezone,
            rush,
            {
                let entity = entity.clone();
                move |tz, _, cx| {
                    entity.update(cx, |this, cx| {
                        this.draft.timezone = tz;
                        cx.notify();
                    });
                }
            },
        );

        let schedule: AnyElement = match self.draft.cadence {
            Cadence::Interval => field(
                "Interval (seconds)".to_owned(),
                field_control(Input::new(&self.interval_input)),
                rush,
            )
            .into_any_element(),
            Cadence::Cron => field(
                format!("Cron expression ({})", self.draft.timezone.as_str()),
                field_control(Input::new(&self.cron_input)),
                rush,
            )
            .into_any_element(),
            preset => h_flex()
                .gap_1()
                .child(text("Schedule:", TYPE_MICRO, rush.text_muted))
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(TYPE_MICRO)
                        .text_color(rush.text_muted)
                        .child(preset.preset_cron().unwrap_or_default()),
                )
                .child(text(
                    format!("({})", self.draft.timezone.as_str()),
                    TYPE_MICRO,
                    rush.text_muted,
                ))
                .into_any_element(),
        };

        let quiet = Checkbox::new("routine-quiet")
            .checked(self.draft.quiet_if_empty)
            .label("Stay quiet if nothing new")
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.draft.quiet_if_empty = *checked;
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
                    .child(
                        field(
                            "Routine name",
                            field_control(Input::new(&self.name_input)),
                            rush,
                        )
                        .flex_1(),
                    )
                    .child(
                        field("Model tier", h_flex().child(tier_menu), rush)
                            .flex_shrink_0()
                            .w(px(150.0)),
                    ),
            )
            .child(
                h_flex()
                    .w_full()
                    .gap_3()
                    .items_end()
                    // Menu triggers keep their own width, label at the start, not stretched and centred.
                    .child(field("Cadence", h_flex().child(cadence_menu), rush).flex_1())
                    .child(
                        field("Timezone", timezone, rush)
                            .flex_shrink_0()
                            .w(px(150.0)),
                    ),
            )
            .child(schedule)
            .child(field("Prompt", field_area(&self.prompt_input), rush))
            .child(quiet)
            .when_some(self.form_error.as_deref(), |this, err| {
                this.child(error_line(err, rush))
            })
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_end()
                    .child(
                        ghost_button("routine-cancel")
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
                        primary_button("routine-save")
                            .small()
                            .label(match (self.saving, editing) {
                                (true, true) => "Saving…",
                                (true, false) => "Creating…",
                                (false, true) => "Save changes",
                                (false, false) => "Create routine",
                            })
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.submit(cx))),
                    ),
            )
            .into_any_element()
    }

    fn render_routine(
        &self,
        routine: &RoutineLoop,
        ix: usize,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.busy_id.is_some();
        let confirming = self.confirm_delete.as_deref() == Some(routine.id.as_str());
        let history = self.history_open.as_deref() == Some(routine.id.as_str());

        let mut meta = vec![
            schedule_label(routine),
            if routine.enabled {
                "Enabled"
            } else {
                "Disabled"
            }
            .to_owned(),
        ];
        if routine.quiet_if_empty {
            meta.push("Quiet if empty".to_owned());
        }
        if let Some(status) = routine.last_status.as_deref().filter(|s| !s.is_empty()) {
            meta.push(status_label(status));
        }
        let mut stamps = Vec::new();
        if let Some(last) = routine.last_run_at.as_deref() {
            stamps.push(format!("Last: {}", format_stamp(last)));
        }
        if let Some(next) = routine.next_run_at.as_deref() {
            stamps.push(format!("Next: {}", format_stamp(next)));
        }

        let id = routine.id.clone();
        let enabled = routine.enabled;
        let mut actions = h_flex().gap_1().flex_wrap().child(
            secondary_button(("routine-run", ix))
                .small()
                .label("Run now")
                .disabled(busy)
                .on_click(cx.listener({
                    let id = id.clone();
                    move |this, _, _, cx| this.act(id.clone(), Method::POST, "/run", None, cx)
                })),
        );
        actions = actions
            .child(
                action_icon(("routine-edit", ix), KitIcon::Pencil, "Edit routine")
                    .disabled(busy)
                    .on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, window, cx| {
                            this.open_form(Form::Edit(id.clone()), window, cx)
                        }
                    })),
            )
            .child(
                action_icon(
                    ("routine-toggle", ix),
                    if enabled {
                        KitIcon::Pause
                    } else {
                        KitIcon::Play
                    },
                    if enabled {
                        "Disable routine"
                    } else {
                        "Enable routine"
                    },
                )
                .disabled(busy)
                .on_click(cx.listener({
                    let id = id.clone();
                    move |this, _, _, cx| {
                        this.act(
                            id.clone(),
                            Method::PATCH,
                            "",
                            Some(serde_json::json!({ "enabled": !enabled })),
                            cx,
                        )
                    }
                })),
            )
            .child(
                action_icon(
                    ("routine-history", ix),
                    KitIcon::ClockArrowLeft,
                    if history { "Hide runs" } else { "Show runs" },
                )
                .on_click(cx.listener({
                    let id = id.clone();
                    move |this, _, _, cx| {
                        if this.history_open.as_deref() == Some(id.as_str()) {
                            this.history_open = None;
                        } else {
                            this.history_open = Some(id.clone());
                            this.load_runs(id.clone(), cx);
                        }
                        cx.notify();
                    }
                })),
            );
        actions = if confirming {
            actions
                .child(
                    destructive_button(("routine-delete-confirm", ix))
                        .small()
                        .label("Delete routine")
                        .disabled(busy)
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, _, cx| this.act(id.clone(), Method::DELETE, "", None, cx)
                        })),
                )
                .child(
                    ghost_button(("routine-delete-cancel", ix))
                        .small()
                        .label("Keep it")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_delete = None;
                            cx.notify();
                        })),
                )
        } else {
            actions.child(
                action_icon(("routine-delete", ix), KitIcon::Trash, "Delete routine")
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

        let runs: Option<AnyElement> = history.then(|| match self.runs.get(&routine.id) {
            None => text("Loading run history…", TYPE_MICRO, rush.text_muted).into_any_element(),
            Some(Err(err)) => error_line(err, rush),
            Some(Ok(runs)) if runs.is_empty() => {
                text("No runs recorded yet.", TYPE_MICRO, rush.text_muted).into_any_element()
            }
            Some(Ok(runs)) => v_flex()
                .w_full()
                .gap_1()
                .children(runs.iter().map(|run| {
                    let detail = run
                        .error
                        .clone()
                        .or_else(|| run.summary.clone())
                        .filter(|d| !d.trim().is_empty())
                        .unwrap_or_else(|| "Dispatched".to_owned());
                    h_flex()
                        .w_full()
                        .gap_3()
                        .items_start()
                        .child(
                            text(
                                status_label(&run.status),
                                TYPE_MICRO,
                                if run.status == "failed" {
                                    rush.danger
                                } else {
                                    rush.text
                                },
                            )
                            .w(px(150.0))
                            .flex_shrink_0(),
                        )
                        .child(text(detail, TYPE_MICRO, rush.text_muted).flex_1().min_w_0())
                        .child(
                            text(format_stamp(&run.started_at), TYPE_MICRO, rush.text_subtle)
                                .flex_shrink_0(),
                        )
                }))
                .into_any_element(),
        });

        v_flex()
            .id(("routine-row", ix))
            .w_full()
            .p_3()
            .gap_1()
            .rounded(RADIUS_MD)
            .bg(rush.item)
            .child(text(routine.name.clone(), TYPE_SECONDARY, rush.text))
            .child(text(meta.join(" · "), TYPE_MICRO, rush.text_muted))
            .child(text(routine.prompt.clone(), TYPE_MICRO, rush.text_subtle).line_clamp(2))
            .when(!stamps.is_empty(), |this| {
                this.child(text(stamps.join(" · "), TYPE_MICRO, rush.text_subtle))
            })
            .when_some(
                routine
                    .last_error
                    .as_deref()
                    .filter(|e| !e.trim().is_empty()),
                |this, err| this.child(text(err.to_owned(), TYPE_MICRO, rush.danger)),
            )
            .child(div().pt_1().child(actions))
            .when_some(runs, |this, runs| this.child(div().pt_1().child(runs)))
            .into_any_element()
    }
}

impl Render for RoutinesDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();
        let form_open = !matches!(self.form, Form::Closed);

        let header = h_flex()
            .w_full()
            .gap_3()
            .items_center()
            .justify_between()
            .child(text(
                "Scheduled jobs dispatched into this bot's inbox when due.",
                TYPE_MICRO,
                rush.text_muted,
            ))
            .child(
                secondary_button("routine-new")
                    .small()
                    .label(if form_open { "Close" } else { "New routine" })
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

        let mut body = v_flex()
            .w_full()
            .gap_3()
            .text_size(TYPE_SECONDARY)
            .child(header);
        if form_open {
            body = body.child(self.render_form(&rush, cx));
        }
        if let Some(err) = self.action_error.clone() {
            body = body.child(error_line(&err, &rush));
        }

        let list: AnyElement = match self.routines.clone() {
            None => text("Loading routines…", TYPE_MICRO, rush.text_muted).into_any_element(),
            Some(Err(err)) => v_flex()
                .gap_2()
                .child(error_line(
                    &format!("Unable to load routines: {err}"),
                    &rush,
                ))
                .child(
                    secondary_button("routine-retry")
                        .small()
                        .label("Try again")
                        .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                )
                .into_any_element(),
            Some(Ok(list)) if list.is_empty() => v_flex()
                .gap_0p5()
                .child(text("No routines yet", TYPE_SECONDARY, rush.text))
                .child(text(
                    "Add a routine to run scheduled checks or briefings automatically.",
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
                        .map(|(ix, r)| self.render_routine(r, ix, &rush, cx)),
                )
                .into_any_element(),
        };
        body.child(list)
    }
}
