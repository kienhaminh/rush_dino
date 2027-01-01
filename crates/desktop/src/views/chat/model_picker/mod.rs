//! Chooses the model a bot runs on. One popover lists every provider's models under each other,
//! the ones that bots already use on top, and one search goes over all of them. The keyboard
//! stays in the search field: the arrow keys move the highlight and Return takes it. There is no
//! Auto choice: a bot shows its saved model, or the model it resolves to.

mod list;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, ScrollStrategy, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _,
    px, uniform_list,
};
use gpui_component::{
    IconName, h_flex,
    input::{InputEvent, InputState, MoveDown, MoveUp},
    scroll::ScrollableElement as _,
    tooltip::Tooltip,
    v_flex,
};

use self::list::{Catalog, Choice, InUse, Place, Row, bots_line, choice_of, models_in_use};
use crate::models::{
    AgentSetupPatch, ProviderProfileSummary, effort_label, effort_options, saved_effort,
    selected_effort_index,
};
use crate::shell::quota::exhausted_quotas;
use crate::shell::tray::bot_name;
use crate::state::{AppState, SettingsSectionKind};
use crate::theme::logos::render_provider_logo;
use crate::theme::popover::popover_theme;
use crate::theme::{
    ICON_LG, OPTION_HEIGHT, RushTheme, TYPE_MICRO, TYPE_SECONDARY, TypeScale as _, option_heading,
    option_led, option_mark, option_note, option_row, segmented,
};

const WIDTH: f32 = 320.0;
/// The most lines that show at once. The last is cut in half, which says that there are more.
const LINES: f32 = 10.5;

/// What the highlight can stand on, by what it is and not by its place, for the list changes
/// under it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stop {
    Model(Place, Choice),
    ShowAll(String),
    Retry(String),
    ManageProviders,
}

/// What the list was made from. The server's answers are told apart by where they are kept.
#[derive(Default, PartialEq)]
struct Source {
    connection: u64,
    profiles: Vec<ProviderProfileSummary>,
    models: Vec<Option<(usize, usize)>>,
    failed: HashSet<String>,
}

pub struct ModelPicker {
    app_state: Entity<AppState>,
    open: bool,
    search: Entity<InputState>,
    query: String,
    scroll: UniformListScrollHandle,
    source: Source,
    catalog: Rc<Catalog>,
    /// The lines on show, for the keys.
    rows: Rc<Vec<Row>>,
    highlight: Option<Stop>,
    /// The providers whose long catalog shows whole, until the picker closes.
    unfolded: HashSet<String>,
    _search: Subscription,
    _state: Subscription,
}

impl ModelPicker {
    pub fn new(app_state: Entity<AppState>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (search, on_search) = search_field(window, cx);
        let state_sub = cx.observe(&app_state, |this, _, cx| {
            if this.open {
                cx.notify();
            }
        });
        Self {
            app_state,
            open: false,
            search,
            query: String::new(),
            scroll: UniformListScrollHandle::new(),
            source: Source::default(),
            catalog: Rc::default(),
            rows: Rc::default(),
            highlight: None,
            unfolded: HashSet::new(),
            _search: on_search,
            _state: state_sub,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn set_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open = open;
        if open {
            self.highlight = None;
            self.unfolded.clear();
            self.query.clear();
            self.scroll.scroll_to_item(0, ScrollStrategy::Top);
            // A field belongs to one window, and the picker may have one of its own.
            (self.search, self._search) = search_field(window, cx);
            self.search.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    fn read_catalog(&mut self, cx: &Context<Self>) {
        let state = self.app_state.read(cx);
        let source = Source {
            connection: state.connection_generation,
            profiles: state.provider_profiles.clone(),
            models: state
                .provider_profiles
                .iter()
                .map(|profile| state.provider_models.get(&profile.id))
                .map(|models| models.map(|models| (models.as_ptr() as usize, models.len())))
                .collect(),
            failed: state.failed_provider_models.clone(),
        };
        if source != self.source {
            self.catalog = Rc::new(Catalog::read(
                &state.provider_profiles,
                &state.provider_models,
                &state.failed_provider_models,
            ));
            self.source = source;
        }
    }

    fn stop(&self, row: &Row) -> Option<Stop> {
        let provider = |ix: usize| self.catalog.providers[ix].id.clone();
        match *row {
            Row::Model { model, place } => Some(Stop::Model(place, self.catalog.choice(model))),
            Row::ShowAll(ix) => Some(Stop::ShowAll(provider(ix))),
            Row::Failed(ix) => Some(Stop::Retry(provider(ix))),
            _ => None,
        }
    }

    fn highlighted_row(&self) -> Option<usize> {
        let highlight = self.highlight.as_ref()?;
        self.rows
            .iter()
            .position(|row| self.stop(row).as_ref() == Some(highlight))
    }

    /// Keeps the highlight on something that shows: at first the model in force, and in a
    /// search the likeliest.
    fn settle_highlight(&mut self, chosen: Option<&Choice>) {
        if self.highlight == Some(Stop::ManageProviders) || self.highlighted_row().is_some() {
            return;
        }
        let stops: Vec<Stop> = self.rows.iter().filter_map(|row| self.stop(row)).collect();
        let in_force = |stop: &&Stop| {
            matches!(stop, Stop::Model(place, choice)
                if *place != Place::Found && Some(choice) == chosen)
        };
        self.highlight = stops.iter().find(in_force).or(stops.first()).cloned();
    }

    fn move_highlight(&mut self, down: bool, cx: &mut Context<Self>) {
        let mut stops: Vec<(Option<usize>, Stop)> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(row, line)| Some((Some(row), self.stop(line)?)))
            .collect();
        stops.push((None, Stop::ManageProviders));
        let now = stops
            .iter()
            .position(|(_, stop)| Some(stop) == self.highlight.as_ref());
        let next = match now {
            Some(ix) if down => (ix + 1).min(stops.len() - 1),
            Some(ix) => ix.saturating_sub(1),
            None => 0,
        };
        let (row, stop) = stops.swap_remove(next);
        self.highlight = Some(stop);
        if let Some(row) = row {
            // The heading over the first of its group comes along.
            let heads = !down && row > 0 && !self.rows[row - 1].picks();
            let row = if heads { row - 1 } else { row };
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Does what the line stands for.
    fn take(&mut self, stop: Stop, window: &mut Window, cx: &mut Context<Self>) {
        match stop {
            Stop::Model(_, choice) => self.pick(choice, window, cx),
            Stop::ShowAll(id) => {
                let Some(provider) = self.catalog.providers.iter().position(|p| p.id == id) else {
                    return;
                };
                // The list goes on from the provider's name, whose models now stand in order.
                let first = self
                    .catalog
                    .choice(self.catalog.providers[provider].first());
                self.highlight = Some(Stop::Model(Place::Provider, first));
                self.unfolded.insert(id);
                if let Some(row) = self.rows.iter().position(|r| *r == Row::Provider(provider)) {
                    self.scroll.scroll_to_item_strict(row, ScrollStrategy::Top);
                }
                cx.notify();
            }
            Stop::Retry(_) => self
                .app_state
                .update(cx, |state, cx| state.retry_provider_models(cx)),
            Stop::ManageProviders => {
                self.app_state.update(cx, |state, cx| {
                    state.navigate_settings(SettingsSectionKind::Providers, cx)
                });
                self.set_open(false, window, cx);
            }
        }
    }

    fn active_bot(&self, cx: &Context<Self>) -> String {
        let state = self.app_state.read(cx);
        state
            .active_bot_id
            .clone()
            .unwrap_or_else(|| "main".to_owned())
    }

    /// Saves the pick for the active bot and closes; drops a saved effort the new model
    /// does not offer.
    fn pick(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        let agent_id = self.active_bot(cx);
        let state = self.app_state.read(cx);
        let saved_effort = state
            .agents
            .iter()
            .find(|a| a.matches_id(&agent_id))
            .and_then(|a| saved_effort(a.effort.as_deref()).map(str::to_owned));
        let (profile_id, model) = &choice;
        let mut patch = AgentSetupPatch::model(&agent_id, profile_id, model);
        if let Some(effort) = &saved_effort {
            let catalog = state.provider_models.get(profile_id).map(Vec::as_slice);
            let (efforts, _) = effort_options(catalog, Some(model), None);
            if catalog.is_some() && !efforts.iter().any(|e| e == effort) {
                patch = patch.clearing_effort();
            }
        }
        self.app_state
            .update(cx, |s, cx| s.update_bot_setup(patch, cx));
        self.set_open(false, window, cx);
    }

    /// Reasoning effort of the model in force; none when it offers none. Saves on pick.
    fn effort_row(
        &self,
        agent_id: &str,
        chosen: &Choice,
        rush: RushTheme,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let state = self.app_state.read(cx);
        let saved = state
            .agents
            .iter()
            .find(|a| a.matches_id(agent_id))
            .and_then(|a| a.effort.clone())
            .filter(|e| !e.trim().is_empty());
        let (profile, model) = chosen;
        let catalog = state.provider_models.get(profile).map(Vec::as_slice);
        let (efforts, unsupported) = effort_options(catalog, Some(model), saved.as_deref());
        if unsupported {
            return None;
        }
        let selected = selected_effort_index(&efforts, saved.as_deref());
        let options: Vec<(usize, &'static str)> = efforts
            .iter()
            .enumerate()
            .map(|(index, effort)| (index, effort_label(effort)))
            .collect();
        let (app_state, agent_id) = (self.app_state.clone(), agent_id.to_owned());
        Some(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .pl_2()
                .pb_1()
                .gap_3()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .type_size(TYPE_SECONDARY)
                        .text_color(rush.text)
                        .child("Effort"),
                )
                .child(segmented(
                    "model-picker-effort",
                    &options,
                    selected,
                    &rush,
                    move |index, _, cx| {
                        let patch = AgentSetupPatch::effort(&agent_id, &efforts[index]);
                        app_state.update(cx, |s, cx| s.update_bot_setup(patch, cx));
                    },
                )),
        )
    }
}

fn search_field(
    window: &mut Window,
    cx: &mut Context<ModelPicker>,
) -> (Entity<InputState>, Subscription) {
    let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search all models"));
    let on_search = cx.subscribe_in(
        &search,
        window,
        |this, search, event: &InputEvent, window, cx| match event {
            // Return counts as a change too, though it leaves the text as it was.
            InputEvent::Change if this.open => {
                let query = search.read(cx).value().trim().to_owned();
                if this.query != query {
                    this.query = query;
                    this.highlight = None;
                    this.scroll.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }
            }
            InputEvent::PressEnter { .. } => {
                if let Some(stop) = this.highlight.clone() {
                    this.take(stop, window, cx);
                }
            }
            _ => {}
        },
    );
    (search, on_search)
}

/// A provider with no quota left, and what to say of it.
struct Spent {
    provider: String,
    note: SharedString,
}

/// What the lines are drawn from.
struct Lines {
    catalog: Rc<Catalog>,
    rows: Rc<Vec<Row>>,
    highlight: Option<Stop>,
    chosen: Option<Choice>,
    in_use: Vec<InUse>,
    spent: Vec<Spent>,
    rush: RushTheme,
}

impl Lines {
    fn line(&self, ix: usize, picker: &ModelPicker, cx: &mut Context<ModelPicker>) -> AnyElement {
        let (rush, catalog) = (&self.rush, &self.catalog);
        let row = &self.rows[ix];
        let id = ("model-picker-line", ix);
        let stop = picker.stop(row);
        let highlighted = stop.is_some() && stop == self.highlight;
        let quiet = |text: &str| {
            div()
                .text_color(rush.text_muted)
                .child(SharedString::from(text.to_owned()))
        };
        let line = match *row {
            Row::InUse => {
                return option_heading(None, "Used by Your Bots", rush).into_any_element();
            }
            Row::Provider(provider) => {
                let provider = &catalog.providers[provider];
                let logo = render_provider_logo(&provider.kind, f32::from(ICON_LG), cx)
                    .unwrap_or_else(|| option_mark(IconName::Cpu, rush).into_any_element());
                return option_heading(Some(logo), provider.name.clone(), rush)
                    .when_some(self.spent(&provider.id), |line, spent| {
                        line.child(option_note(spent.note.clone(), rush))
                    })
                    .into_any_element();
            }
            Row::Loading(_) => {
                return option_led(id, None, quiet("Loading models…"), false, rush)
                    .cursor_default()
                    .into_any_element();
            }
            Row::Empty(_) => {
                return option_led(id, None, quiet("No models listed"), false, rush)
                    .cursor_default()
                    .into_any_element();
            }
            Row::Failed(_) => {
                option_led(id, None, quiet("Unable to load models"), highlighted, rush)
                    .child(option_note("Try Again", rush).text_color(rush.accent_text))
            }
            Row::ShowAll(provider) => {
                let count = catalog.providers[provider].count();
                option_led(
                    id,
                    None,
                    quiet(&format!("Show All {count} Models")),
                    highlighted,
                    rush,
                )
            }
            Row::Model { model, place } => {
                let choice = catalog.choice(model);
                let model = &catalog.models[model];
                let provider = &catalog.providers[model.provider];
                let chosen = self.chosen.as_ref() == Some(&choice);
                let spent = self.spent(&provider.id).is_some();
                let label = div()
                    .when(spent, |label| label.text_color(rush.text_muted))
                    .child(model.label.clone());
                let note: Option<SharedString> = match place {
                    Place::Provider => None,
                    Place::Found if spent => {
                        Some(format!("{}, limit reached", provider.name).into())
                    }
                    Place::Found => Some(provider.name.clone()),
                    Place::InUse if spent => Some("Limit reached".into()),
                    Place::InUse => self
                        .in_use
                        .iter()
                        .find(|used| used.choice == choice)
                        .map(|used| bots_line(&used.bots).into()),
                };
                let about = [
                    model.about.clone(),
                    (place != Place::Provider).then(|| provider.name.clone()),
                    Some(model.id.clone().into()),
                ];
                option_row(id, label, chosen, highlighted, rush)
                    .when(model.is_free, |line| {
                        line.child(crate::theme::tag(
                            "Free",
                            crate::theme::TagTone::Success,
                            rush,
                        ))
                    })
                    .when_some(note, |line, note| line.child(option_note(note, rush)))
                    .tooltip(move |window, cx| {
                        let about = about.clone();
                        Tooltip::element(move |_, _| {
                            v_flex()
                                .max_w(px(WIDTH - 60.0))
                                .py_0p5()
                                .type_size(TYPE_MICRO)
                                .children(about.clone().into_iter().flatten())
                        })
                        .build(window, cx)
                    })
            }
        };
        let Some(stop) = stop else {
            return line.into_any_element();
        };
        let pointed = stop.clone();
        line.on_mouse_move(cx.listener(move |this, _, _, cx| {
            if this.highlight.as_ref() != Some(&pointed) {
                this.highlight = Some(pointed.clone());
                cx.notify();
            }
        }))
        .on_click(cx.listener(move |this, _, window, cx| this.take(stop.clone(), window, cx)))
        .into_any_element()
    }

    fn spent(&self, provider: &str) -> Option<&Spent> {
        self.spent.iter().find(|spent| spent.provider == provider)
    }
}

impl Render for ModelPicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let rush = popover_theme(window, cx);
        self.read_catalog(cx);
        let agent_id = self.active_bot(cx);
        let state = self.app_state.read(cx);
        let default_profile = state.provider_profiles.first().map(|p| p.id.as_str());
        let chosen = state
            .agents
            .iter()
            .find(|agent| agent.matches_id(&agent_id))
            .and_then(|agent| choice_of(agent, default_profile));
        let in_use = models_in_use(&state.agents, &agent_id, default_profile, bot_name);
        let loading = state.setup_catalog_loading();
        let now = chrono::Utc::now();
        let spent: Vec<Spent> = exhausted_quotas(&state.subscriptions, now)
            .into_iter()
            .map(|quota| Spent {
                note: quota.note(now.with_timezone(&chrono::Local)).into(),
                provider: quota.profile_id,
            })
            .collect();

        let whole = self.catalog.rows(&in_use, chosen.as_ref(), &self.unfolded);
        // One height for as long as it is open, whatever a search leaves or a catalog adds.
        let grows = |row: &Row| matches!(row, Row::ShowAll(_));
        let lines = if whole.iter().any(grows) {
            LINES
        } else {
            (whole.len() as f32).min(LINES)
        };
        self.rows = Rc::new(if self.query.is_empty() {
            whole
        } else {
            let spent: Vec<String> = spent.iter().map(|s| s.provider.clone()).collect();
            self.catalog.search(&self.query, &in_use, &spent)
        });
        self.settle_highlight(chosen.as_ref());

        let shown = Lines {
            catalog: self.catalog.clone(),
            rows: self.rows.clone(),
            highlight: self.highlight.clone(),
            chosen: chosen.clone(),
            in_use,
            spent,
            rush,
        };
        let effort = chosen
            .as_ref()
            .and_then(|chosen| self.effort_row(&agent_id, chosen, rush, cx));
        let manages = self.highlight == Some(Stop::ManageProviders);
        let list = uniform_list(
            "model-picker-list",
            self.rows.len(),
            cx.processor(move |picker, range: Range<usize>, _, cx| {
                range.map(|ix| shown.line(ix, picker, cx)).collect()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        let note = |text: &'static str| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .type_size(TYPE_SECONDARY)
                .text_color(rush.text_muted)
                .child(text)
        };

        v_flex()
            .w(px(WIDTH))
            .flex_shrink_0()
            .p_2()
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.move_highlight(false, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.move_highlight(true, cx);
                cx.stop_propagation();
            }))
            .map(|panel| {
                if self.catalog.providers.is_empty() {
                    return panel.child(
                        div()
                            .px_2()
                            .py_1()
                            .type_size(TYPE_SECONDARY)
                            .text_color(rush.text_muted)
                            .child(if loading {
                                "Loading models…"
                            } else {
                                "Connect a provider to choose a model."
                            }),
                    );
                }
                panel
                    .child(crate::theme::search_field(&self.search, &rush))
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .mt_1()
                            .h(OPTION_HEIGHT * lines)
                            .child(list)
                            .vertical_scrollbar(&self.scroll)
                            .when(self.rows.is_empty(), |list| {
                                list.child(note("No matching models"))
                            }),
                    )
            })
            .child(div().mx_2().my_2().h(px(1.0)).flex_shrink_0().bg(rush.hair))
            .children(effort)
            .child(
                option_led(
                    "model-picker-manage",
                    Some(option_mark(IconName::Settings, &rush).into_any_element()),
                    "Manage Providers",
                    manages,
                    &rush,
                )
                .on_mouse_move(cx.listener(|this, _, _, cx| {
                    if this.highlight != Some(Stop::ManageProviders) {
                        this.highlight = Some(Stop::ManageProviders);
                        cx.notify();
                    }
                }))
                .on_click(
                    cx.listener(|this, _, window, cx| this.take(Stop::ManageProviders, window, cx)),
                ),
            )
    }
}
