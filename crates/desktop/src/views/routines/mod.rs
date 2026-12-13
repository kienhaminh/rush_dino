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
    Anchor, AnyElement, App, AppContext as _, Context, Entity, InteractiveElement as _,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Task, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon, IconName, Sizable as _, WindowExt as _,
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState, TextareaState},
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde_json::Value;

use crate::client::{ApiClient, ApiError};
use crate::state::AppState;
use crate::theme::{
    ActiveRushTheme, RushTheme, TYPE_MICRO, TYPE_SECONDARY, action_icon, destructive_button,
    dialog_entrance, dialog_surface, field_area, field_control, ghost_button, grouped_list,
    list_row, primary_button, secondary_button, section_label, toolbar_title,
};

use self::model::{
    Cadence, IntervalUnit, Items, RoutineDraft, RoutineLoop, RoutineRun, Timezone, format_stamp,
    schedule_label, status_label,
};

/// How often the list refreshes while the dialog is open (web `refetchInterval`).
const LIST_REFRESH: Duration = Duration::from_secs(5);
const DIALOG_WIDTH: f32 = 520.0;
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
    let title: SharedString = format!("{name}'s routines").into();
    let dialog = cx.new(|cx| RoutinesDialog::new(app_state, agent_id, open_create, window, cx));
    window.open_dialog(cx, move |d, _, cx| {
        d.title(toolbar_title(div()).mr_6().truncate().child(title.clone()))
            .w(px(DIALOG_WIDTH))
            .px_5()
            .py_4()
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
        let name_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. Morning briefing"));
        let submit_on_enter = cx.subscribe(&name_input, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                this.submit(cx);
            }
        });
        let prompt_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 6)
                .placeholder("What to do each time it runs")
        });
        let interval_input = cx.new(|cx| InputState::new(window, cx).placeholder("5"));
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
            (&self.interval_input, draft.interval),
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
        self.draft.interval = self.interval_input.read(cx).value().to_string();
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

/// Fits the longest form label ("Prompt") with the bot form's spacing.
const FORM_LABEL_WIDTH: f32 = 64.0;

/// A label in its own column, on the first text line of the control beside it; an empty label
/// keeps the column so a checkbox or note lines up under the fields.
fn form_row(label: &'static str, control: impl IntoElement, rush: &RushTheme) -> gpui::Div {
    h_flex()
        .w_full()
        .items_start()
        .gap_3()
        .child(
            div()
                .w(px(FORM_LABEL_WIDTH))
                .flex_shrink_0()
                // Centres the 18px line on a 28px single-line field.
                .pt(px(5.0))
                .text_size(TYPE_SECONDARY)
                .line_height(px(18.0))
                .text_color(rush.text_muted)
                .child(label),
        )
        .child(div().flex_1().min_w_0().child(control))
}

/// A secondary button that opens a menu: its current choice and a chevron.
fn menu_button(
    id: &'static str,
    label: &'static str,
    rush: &RushTheme,
) -> gpui_component::button::Button {
    secondary_button(id).child(
        h_flex().gap_1p5().items_center().child(label).child(
            Icon::new(IconName::ChevronDown)
                .size(px(12.0))
                .text_color(rush.icon),
        ),
    )
}

/// What a routine row says under its name: the schedule, then when it runs next. A routine
/// that is off has no next run; its switch says it is off.
fn schedule_line(routine: &RoutineLoop) -> String {
    let schedule = schedule_label(routine);
    match routine.next_run_at.as_deref().filter(|_| routine.enabled) {
        Some(next) => format!("{schedule} · Next {}", format_stamp(next)),
        None => schedule,
    }
}

/// The last run's outcome when it needs a look: a failure (with its error), or a skip. A
/// routine that ran fine says nothing.
fn outcome_line(routine: &RoutineLoop) -> Option<(String, bool)> {
    let error = routine
        .last_error
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty());
    let status = routine.last_status.as_deref().unwrap_or_default();
    if status == "failed" || error.is_some() {
        return Some((
            error.map_or_else(|| "The last run failed.".to_owned(), str::to_owned),
            true,
        ));
    }
    status
        .starts_with("skipped")
        .then(|| (status_label(status), false))
}

impl RoutinesDialog {
    fn close_form(&mut self, cx: &mut Context<Self>) {
        self.form = Form::Closed;
        self.form_generation += 1;
        self.form_error = None;
        cx.notify();
    }

    /// The create or edit form, as one cell of the routine list.
    fn render_form(&mut self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        let editing = matches!(self.form, Form::Edit(_));
        let entity = cx.entity();

        let cadence_menu = menu_button("routine-cadence", self.draft.cadence.label(), rush)
            .disabled(self.saving)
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

        // Presets say everything in the menu; the custom cadences take their value beside it.
        // Times are the computer's local time; a routine saved in UTC keeps it and says so.
        let custom: Option<AnyElement> = match self.draft.cadence {
            Cadence::Interval => Some(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(px(64.0))
                            .child(field_control(Input::new(&self.interval_input))),
                    )
                    .child(
                        menu_button(
                            "routine-interval-unit",
                            self.draft.interval_unit.label(),
                            rush,
                        )
                        .disabled(self.saving)
                        .dropdown_menu({
                            let entity = entity.clone();
                            let selected = self.draft.interval_unit;
                            move |menu, _, _| {
                                IntervalUnit::ALL.iter().fold(
                                    menu.min_w(px(120.0)),
                                    |menu, unit| {
                                        let entity = entity.clone();
                                        let unit = *unit;
                                        menu.item(
                                            PopupMenuItem::new(unit.label())
                                                .checked(unit == selected)
                                                .on_click(move |_, _, cx| {
                                                    entity.update(cx, |this, cx| {
                                                        this.draft.interval_unit = unit;
                                                        cx.notify();
                                                    });
                                                }),
                                        )
                                    },
                                )
                            }
                        }),
                    )
                    .into_any_element(),
            ),
            Cadence::Cron => Some(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(field_control(Input::new(&self.cron_input))),
                    )
                    .when(self.draft.timezone == Timezone::Utc, |this| {
                        this.child(text("UTC", TYPE_SECONDARY, rush.text_muted))
                    })
                    .into_any_element(),
            ),
            _ => None,
        };

        let quiet = Checkbox::new("routine-quiet")
            .checked(self.draft.quiet_if_empty)
            .label("Stay quiet if nothing new")
            .on_click(cx.listener(|this, checked: &bool, _, cx| {
                this.draft.quiet_if_empty = *checked;
                cx.notify();
            }));

        // The form takes the list's place on the dialog surface: fields never sit inside the
        // list's `item` fill (a card inside the dialog card).
        v_flex()
            .w_full()
            .gap_3()
            .child(section_label(
                if editing {
                    "Edit routine"
                } else {
                    "New routine"
                },
                rush,
            ))
            .child(form_row(
                "Name",
                field_control(Input::new(&self.name_input)),
                rush,
            ))
            .child(form_row(
                "When",
                h_flex()
                    .w_full()
                    .gap_2()
                    .items_center()
                    .child(cadence_menu)
                    .children(custom),
                rush,
            ))
            .child(form_row("Prompt", field_area(&self.prompt_input), rush))
            .child(form_row("", quiet, rush))
            .when_some(self.form_error.as_deref(), |this, err| {
                this.child(form_row("", error_line(err, rush), rush))
            })
            .child(
                h_flex()
                    .w_full()
                    .gap_2()
                    .justify_end()
                    .child(
                        ghost_button("routine-cancel")
                            .label("Cancel")
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.close_form(cx))),
                    )
                    .child(
                        primary_button("routine-save")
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

    /// One routine: its name, schedule and anything wrong with the last run, with Run now, Edit,
    /// a ⋯ menu (runs, delete) and the on/off switch at the end of the row.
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
        let id = routine.id.clone();
        let enabled = routine.enabled;

        let mut info = v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(
                text(routine.name.clone(), TYPE_SECONDARY, rush.text)
                    .truncate()
                    .when(!enabled, |this| this.text_color(rush.text_muted)),
            )
            .child(text(schedule_line(routine), TYPE_MICRO, rush.text_muted).truncate());
        if let Some((line, failed)) = outcome_line(routine) {
            info = info.child(
                h_flex()
                    .min_w_0()
                    .gap_1()
                    .items_center()
                    .when(failed, |this| {
                        this.child(
                            Icon::new(IconName::CircleX)
                                .size(px(12.0))
                                .flex_shrink_0()
                                .text_color(rush.danger),
                        )
                    })
                    .child(
                        text(
                            line,
                            TYPE_MICRO,
                            if failed { rush.danger } else { rush.text_muted },
                        )
                        .truncate(),
                    ),
            );
        }

        let trailing: AnyElement = if confirming {
            h_flex()
                .flex_shrink_0()
                .gap_1()
                .items_center()
                .child(
                    ghost_button(("routine-delete-cancel", ix))
                        .label("Keep it")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm_delete = None;
                            cx.notify();
                        })),
                )
                .child(
                    destructive_button(("routine-delete-confirm", ix))
                        .label("Delete routine")
                        .disabled(busy)
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, _, cx| this.act(id.clone(), Method::DELETE, "", None, cx)
                        })),
                )
                .into_any_element()
        } else {
            let entity = cx.entity();
            let danger = rush.danger;
            h_flex()
                .flex_shrink_0()
                .gap_0p5()
                .items_center()
                .child(
                    action_icon(("routine-run", ix), KitIcon::Play, "Run now")
                        .disabled(busy)
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, _, cx| {
                                this.act(id.clone(), Method::POST, "/run", None, cx)
                            }
                        })),
                )
                .child(
                    action_icon(("routine-edit", ix), KitIcon::Pencil, "Edit routine")
                        .disabled(busy || self.saving)
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _, window, cx| {
                                this.open_form(Form::Edit(id.clone()), window, cx)
                            }
                        })),
                )
                .child(
                    action_icon(
                        ("routine-more", ix),
                        KitIcon::Ellipsis,
                        format!("More for {}", routine.name),
                    )
                    .disabled(busy)
                    // Opens leftward from the ⋯, so the menu stays over the row.
                    .dropdown_menu_with_anchor(Anchor::TopRight, {
                        let id = id.clone();
                        move |menu, _, _| {
                            let (show, hide) = (entity.clone(), entity.clone());
                            let (runs_id, delete_id) = (id.clone(), id.clone());
                            menu.min_w(px(160.0))
                                .item(
                                    PopupMenuItem::new(if history {
                                        "Hide runs"
                                    } else {
                                        "Show runs"
                                    })
                                    .on_click(
                                        move |_, _, cx| {
                                            show.update(cx, |this, cx| {
                                                this.toggle_runs(runs_id.clone(), cx)
                                            });
                                        },
                                    ),
                                )
                                .item(
                                    PopupMenuItem::element(move |_, _| {
                                        div().text_color(danger).child("Delete routine")
                                    })
                                    .on_click(
                                        move |_, _, cx| {
                                            hide.update(cx, |this, cx| {
                                                this.confirm_delete = Some(delete_id.clone());
                                                cx.notify();
                                            });
                                        },
                                    ),
                                )
                        }
                    }),
                )
                .child(
                    div().pl_2().child(
                        Switch::new(("routine-enabled", ix))
                            .checked(enabled)
                            .small()
                            .color(rush.accent)
                            .disabled(busy)
                            .tooltip(if enabled {
                                "Turn routine off"
                            } else {
                                "Turn routine on"
                            })
                            .accessibility_label(format!("{} on", routine.name))
                            .on_change(cx.listener({
                                let id = id.clone();
                                move |this, checked: &bool, _, cx| {
                                    this.act(
                                        id.clone(),
                                        Method::PATCH,
                                        "",
                                        Some(serde_json::json!({ "enabled": *checked })),
                                        cx,
                                    )
                                }
                            })),
                    ),
                )
                .into_any_element()
        };

        let runs: Option<AnyElement> = history.then(|| match self.runs.get(&routine.id) {
            None => text("Loading run history…", TYPE_MICRO, rush.text_muted).into_any_element(),
            Some(Err(err)) => error_line(err, rush),
            Some(Ok(runs)) if runs.is_empty() => {
                text("No runs yet.", TYPE_MICRO, rush.text_muted).into_any_element()
            }
            Some(Ok(runs)) => v_flex()
                .w_full()
                .gap_1()
                .children(runs.iter().map(|run| {
                    let failed = run.status == "failed";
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
                            text(format_stamp(&run.started_at), TYPE_MICRO, rush.text_subtle)
                                .w(px(96.0))
                                .flex_shrink_0(),
                        )
                        .child(
                            text(
                                status_label(&run.status),
                                TYPE_MICRO,
                                if failed { rush.danger } else { rush.text },
                            )
                            .w(px(140.0))
                            .flex_shrink_0(),
                        )
                        .child(
                            text(detail, TYPE_MICRO, rush.text_muted)
                                .flex_1()
                                .min_w_0()
                                .line_clamp(2),
                        )
                }))
                .into_any_element(),
        });

        v_flex()
            .id(("routine-row", ix))
            .w_full()
            .child(list_row().child(info).child(trailing))
            .when_some(runs, |this, runs| {
                this.child(div().w_full().px_4().pb_3().child(runs))
            })
            .into_any_element()
    }

    fn toggle_runs(&mut self, id: String, cx: &mut Context<Self>) {
        if self.history_open.as_deref() == Some(id.as_str()) {
            self.history_open = None;
        } else {
            self.history_open = Some(id.clone());
            self.load_runs(id, cx);
        }
        cx.notify();
    }

    /// The list's last row: opens a blank form in its place.
    fn render_add_row(&self, rush: &RushTheme, cx: &mut Context<Self>) -> AnyElement {
        list_row()
            .id("routine-new")
            .cursor_pointer()
            .text_color(rush.text_muted)
            .hover(|s| s.bg(rush.fill).text_color(rush.text))
            .on_click(cx.listener(|this, _, window, cx| {
                if !this.saving {
                    this.open_form(Form::New, window, cx);
                }
            }))
            .text_size(TYPE_SECONDARY)
            .child(Icon::new(KitIcon::Plus).size(px(14.0)))
            .child("New routine")
            .into_any_element()
    }
}

impl Render for RoutinesDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();

        let mut body = v_flex()
            .w_full()
            .gap_3()
            .text_size(TYPE_SECONDARY)
            .when_some(self.action_error.clone(), |this, err| {
                this.child(error_line(&err, &rush))
            });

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
                        .label("Try again")
                        .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                )
                .into_any_element(),
            Some(Ok(list)) => {
                if list.is_empty() && matches!(self.form, Form::Closed) {
                    body = body.child(text(
                        "A routine sends this bot a prompt on a schedule, like a morning briefing.",
                        TYPE_SECONDARY,
                        rush.text_muted,
                    ));
                }
                if matches!(self.form, Form::Closed) {
                    let mut rows: Vec<AnyElement> = Vec::with_capacity(list.len() + 1);
                    for (ix, routine) in list.iter().enumerate() {
                        rows.push(self.render_routine(routine, ix, &rush, cx));
                    }
                    rows.push(self.render_add_row(&rush, cx));
                    grouped_list(rows, &rush).into_any_element()
                } else {
                    self.render_form(&rush, cx)
                }
            }
        };
        body.child(list)
    }
}
