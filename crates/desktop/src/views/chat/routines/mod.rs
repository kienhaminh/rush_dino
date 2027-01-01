//! A bot's routines in a dialog: list, create, edit, run, enable or disable, history and
//! delete (web `AgentLoopsPanel` in the Bot Info panel, routes `/api/routines`).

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
    Anchor, AnyElement, App, AppContext as _, Context, Entity, Focusable as _,
    InteractiveElement as _, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Task, Window, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{
    Disableable, Icon, IconName, WindowExt as _, h_flex,
    input::{Input, InputEvent, InputState, TextareaState},
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;
use reqwest::Method;
use serde_json::Value;

use crate::client::{ApiClient, ApiError};
use crate::state::AppState;
use crate::theme::error_line;
use crate::theme::menu::{DropdownMenu as _, MenuItem};
use crate::theme::{
    ActiveRushTheme, RushTheme, SmoothHoverExt as _, TYPE_MICRO, TYPE_SECONDARY, action_icon,
    checkbox, detail_heading, detail_list, field_control, list_row, primary_button, toggle,
};
use crate::theme::{
    DialogWidth, dialog_frame, dialog_title, field_area_invalid, field_invalid, form_field,
    select_button,
};

use self::model::{
    Cadence, Field, IntervalUnit, Items, PlaybookOption, Routine, RoutineDraft, RoutineRun,
    ScheduleKind, Timezone, format_stamp, schedule_label, status_label,
};
use crate::theme::TypeScale as _;

/// How often the list refreshes while the dialog is open (web `refetchInterval`).
const LIST_REFRESH: Duration = Duration::from_secs(5);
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
    routines: Option<Result<Vec<Routine>, String>>,
    skills: Vec<PlaybookOption>,
    loading: bool,
    form: Form,
    draft: RoutineDraft,
    name_input: Entity<InputState>,
    prompt_input: Entity<TextareaState>,
    settings_input: Entity<TextareaState>,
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
    let title: SharedString = format!("{name}'s Routines").into();
    let dialog = cx.new(|cx| RoutinesDialog::new(app_state, agent_id, open_create, window, cx));
    window.open_dialog(cx, move |d, _, cx| {
        dialog_frame(
            crate::theme::titled(d, dialog_title(title.clone()).mr_6()),
            DialogWidth::Large,
            cx,
        )
        .child(dialog.clone())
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
        let submit_on_enter = cx.subscribe_in(
            &name_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit(window, cx);
                }
            },
        );
        let prompt_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 6)
                .placeholder("What to do each time it runs")
        });
        let settings_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 5)
                .placeholder("{}")
        });
        let interval_input = cx.new(|cx| InputState::new(window, cx).placeholder("15"));
        let cron_input = cx.new(|cx| InputState::new(window, cx).placeholder("0 * * * *"));
        let mut dialog = Self {
            app_state,
            agent_id,
            routines: None,
            skills: Vec::new(),
            loading: false,
            form: Form::Closed,
            draft: RoutineDraft::new(),
            name_input,
            prompt_input,
            settings_input,
            interval_input,
            cron_input,
            form_error: None,
            saving: false,
            busy_id: None,
            list_generation: 0,
            form_generation: 0,
            runs_loading: std::collections::HashSet::new(),
            action_error: None,
            history_open: None,
            runs: HashMap::new(),
            _poll: None,
            _subscriptions: vec![submit_on_enter],
        };
        #[cfg(feature = "visual-snapshot")]
        if let Some(fixture) = snapshot::current() {
            // `{"items": [...], "runs": {"<id>": [...]}, "history": "<id>", "form": "new"|"<id>"}`
            let list: Option<Items<Routine>> = serde_json::from_value(fixture.clone()).ok();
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
        dialog.hydrate_from_cache(cx);
        dialog.reload(cx);
        dialog.load_skills(cx);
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

    fn hydrate_from_cache(&mut self, cx: &Context<Self>) {
        let Some(identity) = self.app_state.read(cx).server_identity() else {
            return;
        };
        let social = crate::client::cache::app::load_social(&identity);
        if let Some(entry) = social.routines.get(&self.agent_id)
            && let Ok(list) = serde_json::from_value::<Items<Routine>>(entry.value.clone())
        {
            self.routines = Some(Ok(list.items));
        }
        if let Some(raw_skills) = social.routine_skills
            && let Ok(mut list) = serde_json::from_value::<Items<PlaybookOption>>(raw_skills)
        {
            list.items.sort_by(|a, b| {
                b.playbook
                    .is_some()
                    .cmp(&a.playbook.is_some())
                    .then_with(|| a.name.cmp(&b.name))
            });
            self.skills = list.items;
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
        let req_identity = self.app_state.read(cx).server_identity();
        self.loading = true;
        self.list_generation += 1;
        let generation = self.list_generation;
        let path = format!(
            "/api/routines?agentId={}",
            ApiClient::path_segment(&self.agent_id)
        );
        self.run(
            cx,
            async move { api.get_json(&path).await },
            move |view, result, cx| {
                if generation != view.list_generation {
                    return;
                }
                view.loading = false;
                let parsed = match result {
                    Ok(raw) => match serde_json::from_value::<Items<Routine>>(raw.clone()) {
                        Ok(list) => {
                            if let Some(identity) = req_identity
                                && view.app_state.read(cx).server_identity().as_ref()
                                    == Some(&identity)
                            {
                                let agent_id = view.agent_id.clone();
                                let rt = view.app_state.read(cx).runtime().clone();
                                crate::client::cache::app::update_social(
                                    &identity,
                                    rt.handle(),
                                    |cache| {
                                        cache.put_routines(&agent_id, raw);
                                    },
                                );
                            }
                            Ok(list.items)
                        }
                        Err(e) => Err(e.to_string()),
                    },
                    Err(e) => Err(e.message),
                };
                view.routines = model::list_after_read(view.routines.take(), parsed);
            },
        );
        if let Some(id) = self.history_open.clone() {
            self.load_runs(id, cx);
        }
    }

    fn load_skills(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let req_identity = self.app_state.read(cx).server_identity();
        self.run(
            cx,
            async move { api.get_json("/api/skills").await },
            move |view, result, cx| match result {
                Ok(raw) => match serde_json::from_value::<Items<PlaybookOption>>(raw.clone()) {
                    Ok(mut list) => {
                        if let Some(identity) = req_identity
                            && view.app_state.read(cx).server_identity().as_ref() == Some(&identity)
                        {
                            let rt = view.app_state.read(cx).runtime().clone();
                            crate::client::cache::app::update_social(
                                &identity,
                                rt.handle(),
                                |cache| {
                                    cache.routine_skills = Some(raw);
                                },
                            );
                        }
                        list.items.sort_by(|a, b| {
                            b.playbook
                                .is_some()
                                .cmp(&a.playbook.is_some())
                                .then_with(|| a.name.cmp(&b.name))
                        });
                        view.skills = list.items;
                    }
                    Err(err) => {
                        if view.skills.is_empty() {
                            view.action_error = Some(format!("Could not load playbooks: {err}"));
                        }
                    }
                },
                Err(err) => {
                    if view.skills.is_empty() {
                        view.action_error =
                            Some(format!("Could not load playbooks: {}", err.message));
                    }
                }
            },
        );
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
            "/api/routines/{}/runs?limit={RUN_HISTORY_LIMIT}",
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
        self.settings_input.update(cx, |input, cx| {
            input.set_value(draft.playbook_settings, window, cx)
        });
        self.form = form;
        self.form_error = None;
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        self.draft.playbook_settings = self.settings_input.read(cx).value().to_string();
        self.draft.interval = self.interval_input.read(cx).value().to_string();
        self.draft.cron_expr = self.cron_input.read(cx).value().to_string();
        let (method, path, body) = match &self.form {
            Form::Closed => return,
            Form::New => (
                Method::POST,
                "/api/routines".to_owned(),
                self.draft.create_body(&self.agent_id),
            ),
            Form::Edit(id) => (
                Method::PATCH,
                format!("/api/routines/{}", ApiClient::path_segment(id)),
                self.draft.update_body(),
            ),
        };
        let body = match body {
            Ok(body) => body,
            Err(message) => {
                if let Some(field) = model::invalid_field(message) {
                    let handle = match field {
                        Field::Name => self.name_input.focus_handle(cx),
                        Field::Prompt => self.prompt_input.focus_handle(cx),
                        Field::Settings => self.settings_input.focus_handle(cx),
                        Field::When
                            if self.draft.schedule_kind == ScheduleKind::Once
                                || self.draft.cadence == Cadence::Interval =>
                        {
                            self.interval_input.focus_handle(cx)
                        }
                        Field::When => self.cron_input.focus_handle(cx),
                    };
                    handle.focus(window, cx);
                }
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
        let path = format!("/api/routines/{}{suffix}", ApiClient::path_segment(&id));
        self.busy_id = Some(id.clone());
        self.action_error = None;
        cx.notify();
        self.run(
            cx,
            async move { api.send_json::<Value>(method, &path, body.as_ref()).await },
            move |view, result, cx| {
                view.busy_id = None;
                if let Err(err) = result {
                    view.action_error = Some(err.message);
                }
                view.reload(cx);
            },
        );
    }
}

fn text(value: impl Into<SharedString>, size: gpui::Pixels, color: gpui::Hsla) -> gpui::Div {
    div().type_size(size).text_color(color).child(value.into())
}

/// What a routine row says under its name: the schedule, then when it runs next. A routine
/// that is off or a one-shot check-in already shows its time in the schedule label.
fn schedule_line(routine: &Routine) -> String {
    let schedule = schedule_label(routine);
    if routine.schedule_kind == "once" {
        return schedule;
    }
    match routine.next_run_at.as_deref().filter(|_| routine.enabled) {
        Some(next) => format!("{schedule}, next {}", format_stamp(next)),
        None => schedule,
    }
}

/// The last run's outcome when it needs a look: a failure (with its error), or a skip. A
/// routine that ran fine says nothing.
fn outcome_line(routine: &Routine) -> Option<(String, bool)> {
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
        let invalid = self.form_error.as_deref().and_then(model::invalid_field);
        let feedback = |field| {
            self.form_error
                .as_deref()
                .filter(|_| invalid == field)
                .map(|message| error_line(message, rush))
        };

        let kind_menu = select_button("routine-kind", self.draft.schedule_kind.label(), rush)
            .disabled(self.saving || editing)
            .dropdown_menu({
                let entity = entity.clone();
                let selected = self.draft.schedule_kind;
                move |menu, _, _| {
                    ScheduleKind::ALL
                        .iter()
                        .fold(menu.min_w(px(180.0)), |menu, kind| {
                            let entity = entity.clone();
                            let kind = *kind;
                            menu.item(
                                MenuItem::new(kind.label())
                                    .checked(kind == selected)
                                    .on_click(move |_, _, cx| {
                                        entity.update(cx, |this, cx| {
                                            this.draft.schedule_kind = kind;
                                            if kind == ScheduleKind::Once {
                                                this.draft.quiet_if_empty = true;
                                            }
                                            cx.notify();
                                        });
                                    }),
                            )
                        })
                }
            });

        let selected_skill_label = self
            .draft
            .skill_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("None (Custom Prompt)")
            .to_owned();
        let playbook_options = self.skills.clone();
        let is_new = !editing;
        let playbook_menu = select_button("routine-playbook", selected_skill_label, rush)
            .disabled(self.saving)
            .dropdown_menu({
                let entity = entity.clone();
                let selected = self.draft.skill_name.clone();
                move |menu, _, _| {
                    let entity_none = entity.clone();
                    let mut menu = menu.min_w(px(220.0)).item(
                        MenuItem::new("None (Custom Prompt)")
                            .checked(selected.is_none())
                            .on_click(move |_, _, cx| {
                                entity_none.update(cx, |this, cx| {
                                    this.draft.select_playbook(None, is_new);
                                    cx.notify();
                                });
                            }),
                    );
                    for option in &playbook_options {
                        let entity = entity.clone();
                        let opt = option.clone();
                        let checked = selected.as_deref() == Some(opt.name.as_str());
                        let label = if opt.playbook.is_some() {
                            format!("{} (playbook)", opt.name)
                        } else {
                            opt.name.clone()
                        };
                        menu = menu.item(MenuItem::new(label).checked(checked).on_click(
                            move |_, window, cx| {
                                let opt = opt.clone();
                                entity.update(cx, |this, cx| {
                                    this.draft.select_playbook(Some(&opt), is_new);
                                    let cron = this.draft.cron_expr.clone();
                                    this.cron_input
                                        .update(cx, |input, cx| input.set_value(cron, window, cx));
                                    cx.notify();
                                });
                            },
                        ));
                    }
                    menu
                }
            });

        let delay_row = h_flex()
            .flex_1()
            .min_w_0()
            .gap_2()
            .items_center()
            .child(div().w(px(64.0)).child(field_invalid(
                field_control(Input::new(&self.interval_input), rush),
                invalid == Some(Field::When),
                rush,
            )))
            .child(
                select_button("routine-delay-unit", self.draft.interval_unit.label(), rush)
                    .disabled(self.saving)
                    .dropdown_menu({
                        let entity = entity.clone();
                        let selected = self.draft.interval_unit;
                        move |menu, _, _| {
                            IntervalUnit::ALL
                                .iter()
                                .fold(menu.min_w(px(120.0)), |menu, unit| {
                                    let entity = entity.clone();
                                    let unit = *unit;
                                    menu.item(
                                        MenuItem::new(unit.label())
                                            .checked(unit == selected)
                                            .on_click(move |_, _, cx| {
                                                entity.update(cx, |this, cx| {
                                                    this.draft.interval_unit = unit;
                                                    cx.notify();
                                                });
                                            }),
                                    )
                                })
                        }
                    }),
            )
            .child(text("from now", TYPE_SECONDARY, rush.text_muted));

        let cadence_menu = select_button("routine-cadence", self.draft.cadence.label(), rush)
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
                                MenuItem::new(cadence.label())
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
                    .child(div().w(px(64.0)).child(field_invalid(
                        field_control(Input::new(&self.interval_input), rush),
                        invalid == Some(Field::When),
                        rush,
                    )))
                    .child(
                        select_button(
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
                                            MenuItem::new(unit.label())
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
                    .child(div().flex_1().min_w_0().child(field_invalid(
                        field_control(Input::new(&self.cron_input), rush),
                        invalid == Some(Field::When),
                        rush,
                    )))
                    .when(self.draft.timezone == Timezone::Utc, |this| {
                        this.child(text("UTC", TYPE_SECONDARY, rush.text_muted))
                    })
                    .into_any_element(),
            ),
            _ => None,
        };

        let quiet = checkbox("routine-quiet")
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
            .child(detail_heading(
                if editing {
                    "Edit Routine"
                } else {
                    "New Routine"
                },
                rush,
            ))
            .child(form_field(
                "Name",
                field_invalid(
                    field_control(Input::new(&self.name_input), rush),
                    invalid == Some(Field::Name),
                    rush,
                ),
                rush,
            ))
            .children(feedback(Some(Field::Name)))
            .child(form_field("Type", kind_menu, rush))
            .child(form_field(
                if self.draft.schedule_kind == ScheduleKind::Once {
                    "Run in"
                } else {
                    "When"
                },
                if self.draft.schedule_kind == ScheduleKind::Once {
                    delay_row.into_any_element()
                } else {
                    h_flex()
                        .w_full()
                        .gap_2()
                        .items_center()
                        .child(cadence_menu)
                        .children(custom)
                        .into_any_element()
                },
                rush,
            ))
            .children(feedback(Some(Field::When)))
            .child(form_field("Playbook", playbook_menu, rush))
            .when(self.draft.skill_name.is_some(), |this| {
                this.child(form_field(
                    "Settings (JSON)",
                    field_area_invalid(
                        &self.settings_input,
                        invalid == Some(Field::Settings),
                        rush,
                    ),
                    rush,
                ))
                .children(feedback(Some(Field::Settings)))
            })
            .child(form_field(
                if self.draft.skill_name.is_some() {
                    "Extra notes (optional)"
                } else {
                    "Prompt"
                },
                field_area_invalid(&self.prompt_input, invalid == Some(Field::Prompt), rush),
                rush,
            ))
            .children(feedback(Some(Field::Prompt)))
            .child(quiet)
            .children(feedback(None))
            .child(
                crate::theme::dialog_footer()
                    .child(
                        crate::theme::cancel_button("routine-cancel")
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, _, cx| this.close_form(cx))),
                    )
                    .child(
                        primary_button("routine-save")
                            .label(match (self.saving, editing) {
                                (true, true) => "Saving…",
                                (true, false) => "Creating…",
                                (false, true) => "Save Changes",
                                (false, false) => "Create Routine",
                            })
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                    ),
            )
            .into_any_element()
    }

    /// One routine: its name, schedule and anything wrong with the last run, with Run now, Edit,
    /// a ⋯ menu (runs, delete) and the on/off switch at the end of the row.
    fn render_routine(
        &self,
        routine: &Routine,
        ix: usize,
        rush: &RushTheme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let busy = self.busy_id.is_some();
        let history = self.history_open.as_deref() == Some(routine.id.as_str());
        let id = routine.id.clone();
        let enabled = routine.enabled;

        let mut title_row = h_flex().min_w_0().gap_2().items_center().child(
            text(routine.name.clone(), TYPE_SECONDARY, rush.text)
                .truncate()
                .when(!enabled, |this| this.text_color(rush.text_muted)),
        );
        if let Some(skill) = routine.skill_name.as_deref().filter(|s| !s.is_empty()) {
            title_row = title_row.child(crate::theme::tag(
                skill.to_owned(),
                crate::theme::TagTone::Neutral,
                rush,
            ));
        }
        let mut info = v_flex()
            .flex_1()
            .min_w_0()
            .gap_0p5()
            .child(title_row)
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
                                .size(crate::theme::ICON_SM)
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

        let trailing: AnyElement = {
            let entity = cx.entity();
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
                    action_icon(("routine-edit", ix), KitIcon::Pencil, "Edit Routine")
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
                                    MenuItem::new(if history { "Hide Runs" } else { "Show Runs" })
                                        .on_click(move |_, _, cx| {
                                            show.update(cx, |this, cx| {
                                                this.toggle_runs(runs_id.clone(), cx)
                                            });
                                        }),
                                )
                                .item(MenuItem::new("Delete Routine").destructive().on_click(
                                    move |_, window, cx| {
                                        let (view, id) = (hide.clone(), delete_id.clone());
                                        crate::theme::confirm_dialog(
                                            crate::theme::Confirm {
                                                title: "Delete this routine?".into(),
                                                body: "It won't run again.".into(),
                                                action: "Delete Routine".into(),
                                                destructive: true,
                                            },
                                            move |_, cx| {
                                                let id = id.clone();
                                                view.update(cx, |this, cx| {
                                                    this.act(id, Method::DELETE, "", None, cx)
                                                });
                                            },
                                            window,
                                            cx,
                                        );
                                    },
                                ))
                        }
                    }),
                )
                .child(
                    div().pl_2().child(
                        toggle(("routine-enabled", ix), rush)
                            .checked(enabled)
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
            Some(Err(err)) => error_line(err, rush).into_any_element(),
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

        let settings_line: Option<AnyElement> = history
            .then(|| {
                routine
                    .playbook_settings
                    .as_ref()
                    .and_then(|v| v.as_object())
                    .filter(|map| !map.is_empty())
                    .map(|map| {
                        let summary = serde_json::to_string(map).unwrap_or_default();
                        crate::theme::kv_row("Settings", summary, rush).into_any_element()
                    })
            })
            .flatten();

        v_flex()
            .id(("routine-row", ix))
            .w_full()
            .child(list_row().child(info).child(trailing))
            .when_some(settings_line, |this, line| {
                this.child(div().w_full().pb_2().child(line))
            })
            .when_some(runs, |this, runs| {
                this.child(div().w_full().pb_3().child(runs))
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
            .px_2()
            .cursor_pointer()
            .rounded(crate::theme::RADIUS_SM)
            .text_color(rush.text_muted)
            .smooth()
            .hover_bg(rush.fill)
            .hover_text(rush.text)
            .active_bg(rush.selection)
            .on_click(cx.listener(|this, _, window, cx| {
                if !this.saving {
                    this.open_form(Form::New, window, cx);
                }
            }))
            .type_size(TYPE_SECONDARY)
            .child(Icon::new(KitIcon::Plus).size(crate::theme::ICON_MD))
            .child("New Routine")
            .into_any_element()
    }
}

impl Render for RoutinesDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = *cx.rush_theme();

        let mut body = v_flex()
            .w_full()
            .gap_3()
            .type_size(TYPE_SECONDARY)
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
                    crate::theme::retry_button("routine-retry")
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
                    let recurring: Vec<(usize, &Routine)> = list
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.schedule_kind != "once")
                        .collect();
                    let pending_once: Vec<(usize, &Routine)> = list
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.schedule_kind == "once" && r.enabled)
                        .collect();
                    let mut sections = v_flex().w_full().gap_3();
                    if !pending_once.is_empty() {
                        let rows: Vec<AnyElement> = pending_once
                            .into_iter()
                            .map(|(ix, routine)| self.render_routine(routine, ix, &rush, cx))
                            .collect();
                        sections = sections
                            .child(detail_heading("Pending Check-Ins", &rush))
                            .child(detail_list(rows, &rush));
                    }
                    let mut recurring_rows: Vec<AnyElement> =
                        Vec::with_capacity(recurring.len() + 1);
                    for (ix, routine) in recurring {
                        recurring_rows.push(self.render_routine(routine, ix, &rush, cx));
                    }
                    recurring_rows.push(self.render_add_row(&rush, cx));
                    sections = sections
                        .when(
                            !list.is_empty()
                                && list.iter().any(|r| r.schedule_kind == "once" && r.enabled),
                            |this| this.child(detail_heading("Recurring", &rush)),
                        )
                        .child(detail_list(recurring_rows, &rush));
                    sections.into_any_element()
                } else {
                    self.render_form(&rush, cx)
                }
            }
        };
        body.child(list)
    }
}
