//! Settings › Evals: bot-agnostic system evals entered via Main (`Zulius`), 3-role model
//! selection, USD/token cost controls, standalone baseline diagnosis, 2-tier hill-climb
//! optimization across the live team, and bundle apply/rollback.

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, PathPromptOptions, Styled, div, px,
};
use gpui_component::{
    Disableable as _, Sizable as _, h_flex,
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
    v_flex,
};
use gpui_kit_assets::IconName as KitIcon;

use crate::fonts::MONO_FONT_FAMILY;
use crate::models::evals::{
    EvalEstimateRequest, EvalEstimateResponse, EvalIterationItem, EvalModelOption,
    EvalModelsResponse, EvalPromptVersionItem, EvalRunDetail, EvalRunSummary, EvalSuiteItem,
    EvalTemplateItem, StartEvalRunRequest,
};
use crate::theme::TypeScale as _;
use crate::theme::{
    RADIUS_MD, RushTheme, TYPE_MICRO, TYPE_SECONDARY, TagTone, detail_list, error_line, form_field,
    ghost_button, meta_row, note, plain_reason, primary_button, removal_button, secondary_button,
    segmented_control, select_button, tag,
};

use super::SettingsView;
use super::components::{
    DotTone, GROUP_GAP, inline_feedback, page_header, settings_group, settings_row, status_line,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CostRole {
    Execution,
    Judge,
    Optimizer,
}

pub struct EvalsState {
    pub suites: Option<Result<Vec<EvalSuiteItem>, String>>,
    pub templates: Vec<EvalTemplateItem>,
    pub model_catalog: Option<EvalModelsResponse>,
    pub estimate: Option<EvalEstimateResponse>,
    pub runs: Option<Result<Vec<EvalRunSummary>, String>>,
    pub active_detail: Option<EvalRunDetail>,
    pub versions: Option<Result<Vec<EvalPromptVersionItem>, String>>,
    pub selected_suite_id: Option<String>,
    pub execution_model: Option<String>,
    pub judge_model: Option<String>,
    pub optimizer_model: Option<String>,
    pub max_iterations: usize,
    pub trials_per_case: usize,
    pub max_budget_usd: f64,
    pub max_total_tokens: u64,
    pub max_delegations_per_case: usize,
    pub patience: usize,
    pub rubric_judge_enabled: bool,
    pub selected_run_id: Option<String>,
    pub selected_iteration: Option<i64>,
    pub loading: bool,
    pub busy: bool,
    pub feedback: Option<(String, bool)>,
    pub confirm_apply: Option<(String, i64, String)>,
    pub confirm_rollback: Option<(String, String)>,
    pub poll_task: Option<gpui::Task<()>>,
}

impl Default for EvalsState {
    fn default() -> Self {
        Self {
            suites: None,
            templates: Vec::new(),
            model_catalog: None,
            estimate: None,
            runs: None,
            active_detail: None,
            versions: None,
            selected_suite_id: None,
            execution_model: None,
            judge_model: None,
            optimizer_model: None,
            max_iterations: 5,
            trials_per_case: 1,
            max_budget_usd: 2.0,
            max_total_tokens: 500_000,
            max_delegations_per_case: 4,
            patience: 2,
            rubric_judge_enabled: true,
            selected_run_id: None,
            selected_iteration: None,
            loading: false,
            busy: false,
            feedback: None,
            confirm_apply: None,
            confirm_rollback: None,
            poll_task: None,
        }
    }
}

impl SettingsView {
    pub(super) fn refresh_evals(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.evals.loading {
            return;
        }
        self.evals.loading = true;
        let selected_run = self.evals.selected_run_id.clone();

        self.spawn_api(
            cx,
            async move {
                let (suites, templates, models, runs, versions) = tokio::join!(
                    api.eval_suites(),
                    api.eval_templates(),
                    api.eval_models(),
                    api.eval_runs(),
                    api.eval_versions(),
                );
                let detail_id = selected_run.or_else(|| {
                    runs.as_ref()
                        .ok()
                        .and_then(|list| list.first().map(|r| r.id.clone()))
                });
                let detail = match detail_id {
                    Some(id) => Some((id.clone(), api.eval_run_detail(&id).await)),
                    None => None,
                };
                (suites, templates, models, runs, versions, detail)
            },
            |view, (suites, templates, models, runs, versions, detail), cx| {
                view.evals.loading = false;
                if let Ok(tpls) = templates {
                    view.evals.templates = tpls;
                }
                if let Ok(cat) = models {
                    view.evals.model_catalog = Some(cat);
                }
                match suites {
                    Ok(list) => {
                        if view.evals.selected_suite_id.is_none()
                            && let Some(first) = list.first()
                        {
                            view.evals.selected_suite_id = Some(first.id.clone());
                        }
                        view.evals.suites = Some(Ok(list));
                    }
                    Err(err) => view.evals.suites = Some(Err(err.message)),
                }
                match runs {
                    Ok(list) => {
                        if view.evals.selected_run_id.is_none()
                            && let Some(first) = list.first()
                        {
                            view.evals.selected_run_id = Some(first.id.clone());
                        }
                        view.evals.runs = Some(Ok(list));
                    }
                    Err(err) => view.evals.runs = Some(Err(err.message)),
                }
                view.evals.versions = Some(versions.map_err(|e| e.message));

                if let Some((run_id, Ok(d))) = detail {
                    view.evals.selected_run_id = Some(run_id);
                    if view.evals.selected_iteration.is_none() {
                        view.evals.selected_iteration = d.run.best_iteration.or(Some(0));
                    }
                    let running = d.run.status == "running";
                    view.evals.active_detail = Some(d);
                    if running {
                        view.ensure_eval_polling(cx);
                    }
                }
                view.refresh_eval_estimate(cx);
            },
        );
    }

    fn refresh_eval_estimate(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let Some(suite_id) = self.evals.selected_suite_id.clone() else {
            self.evals.estimate = None;
            return;
        };
        let req = EvalEstimateRequest {
            suite_id,
            max_iterations: self.evals.max_iterations,
            trials_per_case: self.evals.trials_per_case,
            max_delegations_per_case: self.evals.max_delegations_per_case,
            rubric_judge_enabled: self.evals.rubric_judge_enabled,
            execution_model: self.evals.execution_model.clone(),
            judge_model: self.evals.judge_model.clone(),
            optimizer_model: self.evals.optimizer_model.clone(),
        };
        self.spawn_api(
            cx,
            async move { api.estimate_eval_run(&req).await },
            |view, res, _| {
                if let Ok(est) = res {
                    view.evals.estimate = Some(est);
                }
            },
        );
    }

    fn ensure_eval_polling(&mut self, cx: &mut Context<Self>) {
        if self.evals.poll_task.is_some() {
            return;
        }
        self.evals.poll_task = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(2))
                    .await;
                let should_continue = this
                    .update(cx, |view, cx| {
                        let running = view
                            .evals
                            .active_detail
                            .as_ref()
                            .is_some_and(|d| d.run.status == "running")
                            || view
                                .evals
                                .runs
                                .as_ref()
                                .and_then(|r| r.as_ref().ok())
                                .is_some_and(|list| list.iter().any(|r| r.status == "running"));
                        if !running {
                            view.evals.poll_task = None;
                            return false;
                        }
                        view.poll_active_eval_run(cx);
                        true
                    })
                    .unwrap_or(false);
                if !should_continue {
                    break;
                }
            }
        }));
    }

    fn poll_active_eval_run(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let Some(run_id) = self.evals.selected_run_id.clone() else {
            return;
        };
        self.spawn_api(
            cx,
            async move {
                tokio::join!(
                    api.eval_run_detail(&run_id),
                    api.eval_runs(),
                    api.eval_versions()
                )
            },
            |view, (detail, runs, versions), _| {
                if let Ok(d) = detail {
                    if let Some(best) = d.run.best_iteration {
                        view.evals.selected_iteration = Some(best);
                    }
                    let running = d.run.status == "running";
                    view.evals.active_detail = Some(d);
                    if !running {
                        view.evals.poll_task = None;
                    }
                }
                if let Ok(list) = runs {
                    view.evals.runs = Some(Ok(list));
                }
                if let Ok(v) = versions {
                    view.evals.versions = Some(Ok(v));
                }
            },
        );
    }

    fn open_eval_file_picker(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import eval suite (.toml, .json, .yaml)".into()),
        });
        let settings = cx.entity();
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(chosen))) = paths.await else {
                return;
            };
            let Some(path) = chosen.into_iter().next() else {
                return;
            };
            let filename = path.file_name().and_then(|n| n.to_str()).map(str::to_owned);
            match std::fs::read_to_string(&path) {
                Ok(raw_text) => {
                    settings.update(cx, |view, cx| {
                        view.import_eval_suite_text(filename, raw_text, cx);
                    });
                }
                Err(err) => {
                    settings.update(cx, |view, _| {
                        view.evals.feedback = Some((format!("Could not read file: {err}"), true));
                    });
                }
            }
        })
        .detach();
    }

    fn import_eval_suite_text(
        &mut self,
        filename: Option<String>,
        raw_text: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.evals.busy {
            return;
        }
        self.evals.busy = true;
        self.evals.feedback = None;
        self.spawn_api(
            cx,
            async move { api.import_eval_suite(filename.as_deref(), &raw_text).await },
            |view, res, cx| {
                view.evals.busy = false;
                match res {
                    Ok(suite) => {
                        let msg =
                            format!("Imported \"{}\" ({} cases).", suite.name, suite.case_count);
                        view.evals.selected_suite_id = Some(suite.id.clone());
                        view.evals.feedback = Some((msg, false));
                        view.hide_note_later(|v| Some(&mut v.evals.feedback), cx);
                        view.refresh_evals(cx);
                    }
                    Err(err) => view.evals.feedback = Some((err.message, true)),
                }
            },
        );
    }

    fn delete_suite(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.evals.busy {
            return;
        }
        self.evals.busy = true;
        self.evals.feedback = None;
        let id_clone = id.clone();
        self.spawn_api(
            cx,
            async move { api.delete_eval_suite(&id).await },
            move |view, res, cx| {
                view.evals.busy = false;
                match res {
                    Ok(()) => {
                        if view.evals.selected_suite_id.as_deref() == Some(&id_clone) {
                            view.evals.selected_suite_id = None;
                        }
                        view.evals.feedback = Some(("Suite deleted.".to_owned(), false));
                        view.hide_note_later(|v| Some(&mut v.evals.feedback), cx);
                        view.refresh_evals(cx);
                    }
                    Err(err) => view.evals.feedback = Some((err.message, true)),
                }
            },
        );
    }

    fn launch_eval_run(&mut self, mode: &'static str, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        let Some(suite_id) = self.evals.selected_suite_id.clone() else {
            self.evals.feedback = Some(("Select or import an eval suite first.".to_owned(), true));
            return;
        };

        let req = StartEvalRunRequest {
            suite_id,
            mode: mode.to_owned(),
            max_iterations: self.evals.max_iterations,
            trials_per_case: self.evals.trials_per_case,
            max_budget_usd: self.evals.max_budget_usd,
            max_total_tokens: self.evals.max_total_tokens,
            max_delegations_per_case: self.evals.max_delegations_per_case,
            patience: self.evals.patience,
            rubric_judge_enabled: self.evals.rubric_judge_enabled,
            execution_model: self.evals.execution_model.clone(),
            judge_model: self.evals.judge_model.clone(),
            optimizer_model: self.evals.optimizer_model.clone(),
        };

        self.evals.busy = true;
        self.evals.feedback = None;
        self.spawn_api(
            cx,
            async move { api.start_eval_run(&req).await },
            move |view, res, cx| {
                view.evals.busy = false;
                match res {
                    Ok(run) => {
                        view.evals.selected_run_id = Some(run.id.clone());
                        view.evals.selected_iteration = Some(0);
                        view.evals.active_detail = Some(EvalRunDetail {
                            run,
                            iterations: Vec::new(),
                        });
                        let label = if mode == "baseline_only" {
                            "Baseline evaluation started from Main bot across isolated workspace."
                        } else {
                            "System hill-climb started from Main bot across isolated workspace."
                        };
                        view.evals.feedback = Some((label.to_owned(), false));
                        view.ensure_eval_polling(cx);
                        view.refresh_evals(cx);
                    }
                    Err(err) => view.evals.feedback = Some((err.message, true)),
                }
            },
        );
    }

    fn stop_active_eval_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.evals.busy {
            return;
        }
        self.evals.busy = true;
        self.spawn_api(
            cx,
            async move { api.stop_eval_run(&run_id).await },
            |view, res, cx| {
                view.evals.busy = false;
                match res {
                    Ok(_) => {
                        view.evals.feedback = Some(("Cancellation requested.".to_owned(), false));
                        view.poll_active_eval_run(cx);
                    }
                    Err(err) => view.evals.feedback = Some((err.message, true)),
                }
            },
        );
    }

    pub(super) fn select_eval_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        self.evals.selected_run_id = Some(run_id.clone());
        self.evals.selected_iteration = None;
        self.spawn_api(
            cx,
            async move { api.eval_run_detail(&run_id).await },
            |view, res, cx| match res {
                Ok(detail) => {
                    view.evals.selected_iteration = detail.run.best_iteration.or(Some(0));
                    let running = detail.run.status == "running";
                    view.evals.active_detail = Some(detail);
                    if running {
                        view.ensure_eval_polling(cx);
                    }
                }
                Err(err) => view.evals.feedback = Some((err.message, true)),
            },
        );
    }

    pub(super) fn confirm_apply_eval_run(
        &mut self,
        run_id: String,
        iteration: i64,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.evals.busy {
            return;
        }
        self.evals.busy = true;
        self.evals.confirm_apply = None;
        self.evals.feedback = None;
        self.spawn_api(
            cx,
            async move { api.apply_eval_run(&run_id, Some(iteration)).await },
            |view, res, cx| {
                view.evals.busy = false;
                match res {
                    Ok(ver) => {
                        view.evals.feedback = Some((
                            format!(
                                "Applied change bundle through v{} ({}, {}). Rollback snapshot saved.",
                                ver.iteration, ver.target_bot, ver.target_surface
                            ),
                            false,
                        ));
                        view.hide_note_later(|v| Some(&mut v.evals.feedback), cx);
                        view.refresh_evals(cx);
                    }
                    Err(err) => view.evals.feedback = Some((err.message, true)),
                }
            },
        );
    }

    pub(super) fn confirm_rollback_eval_version(
        &mut self,
        version_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(api) = self.app_state.read(cx).api.clone() else {
            return;
        };
        if self.evals.busy {
            return;
        }
        let bundle_id = self
            .evals
            .versions
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|list| list.iter().find(|v| v.id == version_id))
            .and_then(|v| v.bundle_id.clone());

        self.evals.busy = true;
        self.evals.confirm_rollback = None;
        self.evals.feedback = None;
        self.spawn_api(
            cx,
            async move {
                if let Some(bid) = bundle_id {
                    api.rollback_eval_bundle(&bid)
                        .await
                        .map(|_| "Rolled back applied change bundle.".to_owned())
                } else {
                    api.rollback_eval_version(&version_id).await.map(|ver| {
                        format!("Rolled back {} ({}).", ver.target_bot, ver.target_surface)
                    })
                }
            },
            |view, res, cx| {
                view.evals.busy = false;
                match res {
                    Ok(msg) => {
                        view.evals.feedback = Some((msg, false));
                        view.hide_note_later(|v| Some(&mut v.evals.feedback), cx);
                        view.refresh_evals(cx);
                    }
                    Err(err) => view.evals.feedback = Some((err.message, true)),
                }
            },
        );
    }
}

pub fn render_evals_section(
    view: &mut SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let mut root = v_flex()
        .w_full()
        .gap(GROUP_GAP)
        .child(page_header("Evals & System Hill-Climb", rush));

    if let Some((message, is_error)) = view.evals.feedback.as_ref() {
        root = root.child(inline_feedback(message, *is_error, rush));
    }

    root.child(render_suites_section(view, rush, cx))
        .child(render_models_and_guards_section(view, rush, cx))
        .child(render_run_monitor_section(view, rush, cx))
        .child(render_versions_section(view, rush, cx))
        .into_any_element()
}

fn render_suites_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.evals.busy;
    let mut actions = Vec::new();
    for (idx, tpl) in view.evals.templates.iter().enumerate() {
        let filename = tpl.filename.clone();
        let raw = tpl.raw_text.clone();
        let label = match tpl.format.as_str() {
            "toml" => "Sample TOML",
            "yaml" => "Sample YAML",
            "json" => "Sample JSON",
            _ => "Sample",
        };
        actions.push(
            ghost_button(("eval-template", idx))
                .label(label)
                .disabled(busy)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.import_eval_suite_text(Some(filename.clone()), raw.clone(), cx);
                }))
                .into_any_element(),
        );
    }
    actions.push(
        secondary_button("eval-import-file")
            .label("Import file")
            .icon(KitIcon::Plus)
            .disabled(busy)
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_eval_file_picker(cx);
            }))
            .into_any_element(),
    );

    let trailing = h_flex()
        .items_center()
        .gap_1()
        .children(actions)
        .into_any_element();

    let rows: Vec<AnyElement> = match view.evals.suites.as_ref() {
        None => vec![note("Loading eval suites…", rush).py_3().into_any_element()],
        Some(Err(err)) => vec![inline_feedback(&plain_reason(err), true, rush)],
        Some(Ok(list)) if list.is_empty() => vec![
            note(
                "No eval suites imported yet. Import a .toml, .json, or .yaml task suite or load a starter sample.",
                rush,
            )
            .py_3()
            .into_any_element(),
        ],
        Some(Ok(list)) => list
            .iter()
            .enumerate()
            .map(|(idx, suite)| {
                let selected = view.evals.selected_suite_id.as_deref() == Some(suite.id.as_str());
                let suite_id = suite.id.clone();
                let id_for_del = suite.id.clone();
                let summary = format!(
                    "Core {}, Holdout {}, Near-miss {}, Invariant {}",
                    suite.core_count,
                    suite.holdout_count,
                    suite.near_miss_count,
                    suite.invariant_count
                );
                let tone = if selected {
                    DotTone::Ok
                } else {
                    DotTone::Idle
                };
                let status = status_line(
                    tone,
                    suite.format.to_ascii_uppercase(),
                    Some(&summary),
                    false,
                    rush,
                );
                let btns = vec![
                    secondary_button(("eval-suite-use", idx))
                        .label(if selected { "Selected" } else { "Select" })
                        .disabled(selected || busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.evals.selected_suite_id = Some(suite_id.clone());
                            this.refresh_eval_estimate(cx);
                            cx.notify();
                        }))
                        .into_any_element(),
                    removal_button(("eval-suite-del", idx))
                        .label("Delete")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.delete_suite(id_for_del.clone(), cx);
                        }))
                        .into_any_element(),
                ];
                settings_row(suite.name.clone(), Some(status), None, btns, rush).into_any_element()
            })
            .collect(),
    };

    settings_group(
        Some("Eval suites"),
        Some(trailing),
        Some("Task-first suites work with 1 bot or a full team: every case enters through Main, and holdouts stay hidden from the optimizer."),
        vec![detail_list(rows, rush).into_any_element()],
        rush,
    )
    .into_any_element()
}

fn format_model_option_label(opt: &EvalModelOption) -> String {
    if let (Some(inp), Some(out)) = (opt.input_per_1m, opt.output_per_1m) {
        format!("{} (${inp:.2}/${out:.2} per 1M)", opt.label)
    } else {
        format!("{} (unpriced)", opt.label)
    }
}

fn render_model_picker(
    id: &'static str,
    role: CostRole,
    disabled: bool,
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let catalog = view.evals.model_catalog.as_ref();
    let models = catalog.map(|c| c.models.as_slice()).unwrap_or(&[]);
    let default_hint = catalog
        .map(|c| c.default_model.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("server default");
    let (selected, default_label) = match role {
        CostRole::Execution => (
            view.evals.execution_model.as_deref(),
            "Team default (each bot's model)".to_owned(),
        ),
        CostRole::Judge => (
            view.evals.judge_model.as_deref(),
            format!("Provider default ({default_hint})"),
        ),
        CostRole::Optimizer => (
            view.evals.optimizer_model.as_deref(),
            format!("Provider default ({default_hint})"),
        ),
    };
    let current_label = selected
        .and_then(|sel| models.iter().find(|m| m.id == sel))
        .map(format_model_option_label)
        .or_else(|| selected.map(str::to_owned))
        .unwrap_or_else(|| default_label.clone());

    let settings = cx.entity();
    let owned_models = models.to_vec();
    let current_owned = selected.map(str::to_owned);
    let default_owned = default_label;

    select_button(id, current_label, rush)
        .disabled(disabled)
        .dropdown_menu(move |mut menu, _, _| {
            let settings_def = settings.clone();
            menu = menu.min_w(px(280.0)).item(
                PopupMenuItem::new(default_owned.clone())
                    .checked(current_owned.is_none())
                    .on_click(move |_, _, cx| {
                        settings_def.update(cx, |this, cx| {
                            match role {
                                CostRole::Execution => this.evals.execution_model = None,
                                CostRole::Judge => this.evals.judge_model = None,
                                CostRole::Optimizer => this.evals.optimizer_model = None,
                            }
                            this.refresh_eval_estimate(cx);
                            cx.notify();
                        });
                    }),
            );
            for opt in &owned_models {
                let id_val = opt.id.clone();
                let is_sel = current_owned.as_deref() == Some(id_val.as_str());
                let settings_item = settings.clone();
                menu = menu.item(
                    PopupMenuItem::new(format_model_option_label(opt))
                        .checked(is_sel)
                        .on_click(move |_, _, cx| {
                            settings_item.update(cx, |this, cx| {
                                match role {
                                    CostRole::Execution => {
                                        this.evals.execution_model = Some(id_val.clone())
                                    }
                                    CostRole::Judge => {
                                        this.evals.judge_model = Some(id_val.clone())
                                    }
                                    CostRole::Optimizer => {
                                        this.evals.optimizer_model = Some(id_val.clone())
                                    }
                                }
                                this.refresh_eval_estimate(cx);
                                cx.notify();
                            });
                        }),
                );
            }
            menu
        })
        .into_any_element()
}

fn render_models_and_guards_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.evals.busy;
    let active_running = view
        .evals
        .active_detail
        .as_ref()
        .filter(|d| d.run.status == "running")
        .map(|d| d.run.id.clone());
    let locked = busy || active_running.is_some();

    let exec_picker = render_model_picker(
        "eval-exec-model",
        CostRole::Execution,
        locked,
        view,
        rush,
        cx,
    );
    let judge_picker =
        render_model_picker("eval-judge-model", CostRole::Judge, locked, view, rush, cx);
    let opt_picker = render_model_picker(
        "eval-opt-model",
        CostRole::Optimizer,
        locked,
        view,
        rush,
        cx,
    );

    let budget_choice = if (view.evals.max_budget_usd - 0.5).abs() < 0.01 {
        50u32
    } else if (view.evals.max_budget_usd - 1.0).abs() < 0.01 {
        100u32
    } else if (view.evals.max_budget_usd - 5.0).abs() < 0.01 {
        500u32
    } else if (view.evals.max_budget_usd - 10.0).abs() < 0.01 {
        1000u32
    } else {
        200u32
    };
    let settings_budget = cx.entity();
    let budget_seg = segmented_control(
        "eval-budget",
        &[
            (50u32, "$0.50"),
            (100u32, "$1"),
            (200u32, "$2"),
            (500u32, "$5"),
            (1000u32, "$10"),
        ],
        budget_choice,
        rush,
        move |cents, _, cx| {
            settings_budget.update(cx, |this, cx| {
                this.evals.max_budget_usd = f64::from(cents) / 100.0;
                cx.notify();
            });
        },
    );

    let settings_tokens = cx.entity();
    let token_seg = segmented_control(
        "eval-token-cap",
        &[
            (200_000u64, "200k"),
            (500_000u64, "500k"),
            (1_000_000u64, "1M"),
            (2_000_000u64, "2M"),
        ],
        view.evals.max_total_tokens,
        rush,
        move |cap, _, cx| {
            settings_tokens.update(cx, |this, cx| {
                this.evals.max_total_tokens = cap;
                cx.notify();
            });
        },
    );

    let settings_iters = cx.entity();
    let iters_seg = segmented_control(
        "eval-iters",
        &[
            (3usize, "3 iters"),
            (5usize, "5 iters"),
            (8usize, "8 iters"),
        ],
        view.evals.max_iterations,
        rush,
        move |v, _, cx| {
            settings_iters.update(cx, |this, cx| {
                this.evals.max_iterations = v;
                this.refresh_eval_estimate(cx);
                cx.notify();
            });
        },
    );

    let settings_del = cx.entity();
    let del_seg = segmented_control(
        "eval-delegations",
        &[
            (0usize, "Main only"),
            (2usize, "Up to 2"),
            (4usize, "Up to 4"),
        ],
        view.evals.max_delegations_per_case,
        rush,
        move |v, _, cx| {
            settings_del.update(cx, |this, cx| {
                this.evals.max_delegations_per_case = v;
                this.refresh_eval_estimate(cx);
                cx.notify();
            });
        },
    );

    let settings_judge = cx.entity();
    let rubric_row = settings_row(
        "Rubric judge",
        None,
        Some(
            "Score open-ended replies alongside deterministic assertions using the Judge model."
                .to_owned(),
        ),
        [Switch::new("eval-rubric-judge")
            .checked(view.evals.rubric_judge_enabled)
            .small()
            .color(rush.accent)
            .on_change(move |checked: &bool, _, cx| {
                let on = *checked;
                settings_judge.update(cx, |this, cx| {
                    this.evals.rubric_judge_enabled = on;
                    this.refresh_eval_estimate(cx);
                    cx.notify();
                });
            })
            .into_any_element()],
        rush,
    )
    .into_any_element();

    let estimate_text = if let Some(est) = &view.evals.estimate {
        let mut msg = format!(
            "Estimated baseline ~${:.3} (~{}k tok), max hill-climb ~${:.3} (~{}k tok)",
            est.baseline_est_usd,
            est.baseline_est_tokens / 1000,
            est.max_hill_climb_est_usd,
            est.max_hill_climb_est_tokens / 1000
        );
        if !est.unpriced_roles.is_empty() {
            msg.push_str(&format!(
                ". Unpriced ({}) — protected by Token cap",
                est.unpriced_roles.join(", ")
            ));
        }
        msg
    } else {
        "Select a suite to preview cost and token estimates before running.".to_owned()
    };

    let rows = vec![
        settings_row(
            "Bot execution model",
            None,
            Some("Runs Main and any delegated teammates during eval trials.".to_owned()),
            [exec_picker],
            rush,
        )
        .into_any_element(),
        settings_row(
            "Rubric judge model",
            None,
            Some("Prefer a fast, low-cost model for rubric grading.".to_owned()),
            [judge_picker],
            rush,
        )
        .into_any_element(),
        settings_row(
            "Prompt optimizer model",
            None,
            Some("Analyzes multi-bot traces and drafts candidate improvements.".to_owned()),
            [opt_picker],
            rush,
        )
        .into_any_element(),
        settings_row("USD budget cap", None, None, [budget_seg], rush).into_any_element(),
        settings_row(
            "Token cap guardrail",
            None,
            Some("Hard ceiling enforced across Bots + Judge + Optimizer (essential for unpriced models).".to_owned()),
            [token_seg],
            rush,
        )
        .into_any_element(),
        settings_row("Hill-climb iterations", None, None, [iters_seg], rush).into_any_element(),
        settings_row(
            "Peer delegations per case",
            None,
            Some("Capped at 2 hops inside the isolated sandbox with zero live side effects.".to_owned()),
            [del_seg],
            rush,
        )
        .into_any_element(),
        rubric_row,
        settings_row("Pre-run estimate", None, Some(estimate_text), [], rush).into_any_element(),
    ];

    let no_suite = view.evals.selected_suite_id.is_none();
    let header_actions = if let Some(run_id) = active_running {
        removal_button("eval-stop-run")
            .label("Stop run")
            .disabled(busy)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.stop_active_eval_run(run_id.clone(), cx);
            }))
            .into_any_element()
    } else {
        h_flex()
            .items_center()
            .gap_2()
            .child(
                secondary_button("eval-run-baseline")
                    .label("Evaluate baseline")
                    .disabled(busy || no_suite)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.launch_eval_run("baseline_only", cx);
                    })),
            )
            .child(
                primary_button("eval-start-run")
                    .label("Start hill-climb")
                    .disabled(busy || no_suite)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.launch_eval_run("hill_climb", cx);
                    })),
            )
            .into_any_element()
    };

    settings_group(
        Some("Models & cost controls"),
        Some(header_actions),
        None,
        vec![detail_list(rows, rush).into_any_element()],
        rush,
    )
    .into_any_element()
}

fn render_run_monitor_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let mut children: Vec<AnyElement> = Vec::new();

    if let Some(Ok(runs)) = view.evals.runs.as_ref()
        && !runs.is_empty()
    {
        let selected_id = view.evals.selected_run_id.as_deref();
        let pills = h_flex()
            .flex_wrap()
            .gap_1()
            .children(runs.iter().take(6).enumerate().map(|(idx, r)| {
                let is_sel = selected_id == Some(r.id.as_str());
                let run_id = r.id.clone();
                let btn = if is_sel {
                    secondary_button(("eval-run-pick", idx))
                } else {
                    ghost_button(("eval-run-pick", idx))
                };
                let mode_tag = if r.mode == "baseline_only" {
                    "baseline"
                } else {
                    "hill-climb"
                };
                btn.label(format!("{mode_tag} ({})", r.status))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.select_eval_run(run_id.clone(), cx);
                    }))
            }));
        children.push(form_field("Recent runs", pills, rush).into_any_element());
    }

    let Some(detail) = view.evals.active_detail.as_ref() else {
        children.push(
            note(
                "Run Evaluate baseline to benchmark current quality, or Start hill-climb to optimize bottlenecks automatically.",
                rush,
            )
            .py_3()
            .into_any_element(),
        );
        return settings_group(
            Some("Diagnosis, trajectory & cost"),
            None,
            None,
            children,
            rush,
        )
        .into_any_element();
    };

    let run = &detail.run;
    let tone = match run.status.as_str() {
        "running" => DotTone::Live,
        "completed" => DotTone::Ok,
        "failed" => DotTone::Bad,
        "stopped" => DotTone::Stopped,
        _ => DotTone::Idle,
    };
    let baseline_pct = run
        .baseline_score
        .map(|s| format!("{:.0}%", s * 100.0))
        .unwrap_or_else(|| "—".into());
    let best_pct = run
        .best_score
        .map(|s| format!("{:.0}%", s * 100.0))
        .unwrap_or_else(|| "—".into());
    let progress_detail = format!(
        "{}, iter {}/{}, baseline {} -> best {}, {} tok",
        if run.mode == "baseline_only" {
            "Baseline"
        } else {
            "Hill-climb"
        },
        run.current_iteration,
        run.max_iterations,
        baseline_pct,
        best_pct,
        run.total_tokens
    );
    children.push(
        settings_row(
            run.suite_name.clone(),
            Some(status_line(
                tone,
                run.status.clone(),
                Some(&progress_detail),
                true,
                rush,
            )),
            None,
            [],
            rush,
        )
        .into_any_element(),
    );
    if let Some(meta) = meta_row(
        [
            format!("Total ${:.3}", run.total_cost_usd),
            format!("Bots ${:.3}", run.bot_cost_usd),
            format!("Judge ${:.3}", run.judge_cost_usd),
            format!("Optimizer ${:.3}", run.optimizer_cost_usd),
        ],
        rush,
    ) {
        children.push(meta.into_any_element());
    }
    if let Some(err) = &run.error {
        children.push(error_line(err, rush).into_any_element());
    }

    if !run.diagnosis.is_empty() {
        let diag_text = run
            .diagnosis
            .iter()
            .map(|line| format!("• {line}"))
            .collect::<Vec<_>>()
            .join("\n");
        children.push(
            form_field(
                "Current-state bottleneck diagnosis",
                div()
                    .w_full()
                    .p_3()
                    .rounded(RADIUS_MD)
                    .bg(rush.surface)
                    .border_1()
                    .border_color(rush.border)
                    .type_size(TYPE_MICRO)
                    .text_color(rush.text)
                    .child(diag_text),
                rush,
            )
            .into_any_element(),
        );
    }

    if detail.iterations.is_empty() {
        children.push(
            note(
                "Running baseline from Main bot in isolated workspaces…",
                rush,
            )
            .py_2()
            .into_any_element(),
        );
    } else {
        let iter_rows: Vec<AnyElement> = detail
            .iterations
            .iter()
            .enumerate()
            .map(|(idx, iter)| {
                render_iteration_row(idx, iter, view.evals.selected_iteration, rush, cx)
            })
            .collect();
        children.push(detail_list(iter_rows, rush).into_any_element());

        let selected_iter_num = view
            .evals
            .selected_iteration
            .or(run.best_iteration)
            .unwrap_or(0);
        if let Some(chosen) = detail
            .iterations
            .iter()
            .find(|i| i.iteration == selected_iter_num)
            .or_else(|| detail.iterations.last())
        {
            children.push(render_selected_iteration_detail(run, chosen, rush, cx));
        }
    }

    settings_group(
        Some("Diagnosis, trajectory & cost"),
        None,
        None,
        children,
        rush,
    )
    .into_any_element()
}

fn render_iteration_row(
    idx: usize,
    iter: &EvalIterationItem,
    selected: Option<i64>,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let is_sel = selected == Some(iter.iteration);
    let iter_num = iter.iteration;
    let tone = match iter.status.as_str() {
        "kept" | "baseline" => TagTone::Success,
        "guard_rejected" => TagTone::Attention,
        _ => TagTone::Neutral,
    };
    let score_text = iter
        .overall_score
        .map(|s| format!("{:.0}%", s * 100.0))
        .unwrap_or_else(|| "blocked".to_owned());
    let iter_title = if iter.target_bot.is_empty() {
        format!("Baseline (v{})", iter.iteration)
    } else {
        format!("v{} — {}", iter.iteration, iter.target_bot)
    };
    let mut summary_parts = vec![
        score_text,
        format!("{}/{} passed", iter.passed_count, iter.total_count),
    ];
    if !iter.target_bot.is_empty() {
        if let Some(sk) = &iter.target_skill {
            summary_parts.push(format!("skill:{sk}"));
        } else if !iter.target_surface.is_empty() {
            summary_parts.push(iter.target_surface.clone());
        }
    }
    let detail = if !iter.guard_errors.is_empty() {
        iter.guard_errors.join("; ")
    } else if !iter.verdict_reasons.is_empty() {
        iter.verdict_reasons.join("; ")
    } else {
        iter.rationale.clone()
    };

    settings_row(
        iter_title,
        meta_row(summary_parts, rush).map(|el| el.into_any_element()),
        Some(detail),
        [
            tag(iter.status.clone(), tone, rush).into_any_element(),
            secondary_button(("eval-iter-inspect", idx))
                .label(if is_sel { "Viewing" } else { "Inspect" })
                .disabled(is_sel)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.evals.selected_iteration = Some(iter_num);
                    cx.notify();
                }))
                .into_any_element(),
        ],
        rush,
    )
    .into_any_element()
}

fn render_selected_iteration_detail(
    run: &EvalRunSummary,
    iter: &EvalIterationItem,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let mut box_col = v_flex().w_full().gap_3();

    if !iter.diff_text.trim().is_empty() {
        let diff_preview: String = iter.diff_text.chars().take(6000).collect();
        box_col = box_col.child(form_field(
            format!("Unified diff (v{}, {})", iter.iteration, iter.target_bot),
            div()
                .w_full()
                .p_3()
                .rounded(RADIUS_MD)
                .bg(rush.surface)
                .border_1()
                .border_color(rush.border)
                .font_family(MONO_FONT_FAMILY)
                .type_size(TYPE_MICRO)
                .text_color(rush.text)
                .child(diff_preview),
            rush,
        ));
    }

    if !iter.delegation_traces.is_empty() {
        let hop_rows = iter.delegation_traces.iter().map(|hop| {
            let sub = format!(
                "{} -> {} ({}), tools [{}], {} tok (${:.3})\nBrief: {}\nReply: {}",
                hop.from_bot,
                hop.to_bot,
                hop.kind,
                hop.called_tools.join(", "),
                hop.total_tokens,
                hop.cost_usd,
                hop.brief_excerpt,
                hop.reply_excerpt
            );
            settings_row(hop.case_id.clone(), None, Some(sub), [], rush).into_any_element()
        });
        box_col = box_col.child(form_field(
            "Team delegation trace",
            detail_list(hop_rows, rush),
            rush,
        ));
    }

    let can_apply = iter.iteration > 0 && iter.status == "kept";
    if !iter.candidate_text.trim().is_empty() {
        let apply_run_id = run.id.clone();
        let apply_iter = iter.iteration;
        let label = format!("change bundle through v{}", iter.iteration);
        let mut header = h_flex().w_full().items_center().justify_between().child(
            div()
                .type_size(TYPE_SECONDARY)
                .font_weight(FontWeight::MEDIUM)
                .text_color(rush.text)
                .child(format!(
                    "Case breakdown ({}/{} passed)",
                    iter.passed_count, iter.total_count
                )),
        );
        if can_apply {
            header = header.child(
                secondary_button("eval-apply-iteration")
                    .label(format!("Apply bundle through v{}", iter.iteration))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.evals.confirm_apply =
                            Some((apply_run_id.clone(), apply_iter, label.clone()));
                        cx.notify();
                    })),
            );
        }
        box_col = box_col.child(header);
    }

    if !iter.results.is_empty() {
        let case_rows = iter.results.iter().map(|c| {
            let tone = if c.passed {
                TagTone::Success
            } else {
                TagTone::Attention
            };
            let mut sub = format!(
                "{}, score {:.0}%{}",
                c.kind,
                c.score * 100.0,
                c.rubric_score
                    .map(|r| format!(", rubric {:.0}%", r * 100.0))
                    .unwrap_or_default()
            );
            if !c.failures.is_empty() {
                sub.push_str(&format!(" — {}", c.failures.join("; ")));
            } else if let Some(reason) = &c.rubric_reason {
                sub.push_str(&format!(" — {reason}"));
            }
            settings_row(
                c.case_id.clone(),
                None,
                Some(sub),
                [tag(if c.passed { "Pass" } else { "Fail" }, tone, rush).into_any_element()],
                rush,
            )
            .into_any_element()
        });
        box_col = box_col.child(detail_list(case_rows, rush));
    }

    box_col.into_any_element()
}

fn render_versions_section(
    view: &SettingsView,
    rush: &RushTheme,
    cx: &mut Context<SettingsView>,
) -> AnyElement {
    let busy = view.evals.busy;
    let rows: Vec<AnyElement> = match view.evals.versions.as_ref() {
        None => vec![
            note("Loading version history…", rush)
                .py_3()
                .into_any_element(),
        ],
        Some(Err(err)) => vec![inline_feedback(&plain_reason(err), true, rush)],
        Some(Ok(list)) if list.is_empty() => vec![
            note("No eval tuning updates have been applied yet.", rush)
                .py_3()
                .into_any_element(),
        ],
        Some(Ok(list)) => list
            .iter()
            .enumerate()
            .map(|(idx, ver)| {
                let surface_label = ver
                    .skill
                    .as_deref()
                    .map(|sk| format!("{} ({})", ver.target_surface, sk))
                    .unwrap_or_else(|| ver.target_surface.clone());
                let detail = if let Some(rb) = &ver.rolled_back_at {
                    format!("Applied {}, rolled back {}", ver.applied_at, rb)
                } else {
                    format!(
                        "Applied {}, hash {}",
                        ver.applied_at,
                        &ver.after_hash[..ver.after_hash.len().min(8)]
                    )
                };
                let version_tag =
                    tag(format!("v{}", ver.iteration), TagTone::Neutral, rush).into_any_element();
                let trailing: Vec<AnyElement> = if ver.rolled_back_at.is_some() {
                    vec![
                        version_tag,
                        tag("Rolled back", TagTone::Neutral, rush).into_any_element(),
                    ]
                } else {
                    let ver_id = ver.id.clone();
                    let label = if ver.bundle_id.is_some() {
                        format!("{} ({}) + bundle", ver.target_bot, surface_label)
                    } else {
                        format!("{} ({})", ver.target_bot, surface_label)
                    };
                    vec![
                        version_tag,
                        removal_button(("eval-ver-rollback", idx))
                            .label("Rollback")
                            .disabled(busy)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.evals.confirm_rollback = Some((ver_id.clone(), label.clone()));
                                cx.notify();
                            }))
                            .into_any_element(),
                    ]
                };
                settings_row(
                    format!("{} ({surface_label})", ver.target_bot),
                    None,
                    Some(detail),
                    trailing,
                    rush,
                )
                .into_any_element()
            })
            .collect(),
    };

    settings_group(
        Some("Applied bundles & rollback"),
        None,
        Some("Every applied change bundle stores pre-apply snapshots so you can roll back cleanly with one click."),
        vec![detail_list(rows, rush).into_any_element()],
        rush,
    )
    .into_any_element()
}
