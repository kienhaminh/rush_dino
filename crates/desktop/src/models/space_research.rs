//! The Research Space as the desktop page reads it: wire types from `/api/spaces/research/*`
//! and the page's rules (docs/features/research.md, Screen).

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use super::space_build::{BuildAgentMessage, ThreadMessages, turn_active};
use super::space_pages::Load;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ResearchProject {
    pub id: String,
    pub name: String,
    pub path: String,
    pub default_branch: String,
    pub primary_metric: String,
    pub experiment_count: i64,
    pub live_run_count: i64,
    pub paper_count: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ResearchExperiment {
    pub id: String,
    pub project_id: String,
    pub parent_id: Option<String>,
    pub title: String,
    pub hypothesis: String,
    pub command: String,
    pub base_branch: String,
    pub branch_name: Option<String>,
    pub conversation_id: String,
    pub mission_id: String,
    pub status: String,
    pub summary: String,
    pub metrics: BTreeMap<String, f64>,
    pub run_count: i64,
    pub active_run_id: Option<String>,
    pub active_run_state: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ResearchRun {
    pub id: String,
    pub experiment_id: String,
    pub label: String,
    pub backend: String,
    pub status: String,
    pub sessions_done: i64,
    pub sessions_total: Option<i64>,
    pub metrics: BTreeMap<String, f64>,
    pub series: Vec<f64>,
    pub created_at: String,
    pub updated_at: String,
    pub finished_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ResearchPaper {
    pub id: String,
    pub project_id: String,
    pub experiment_id: Option<String>,
    pub title: String,
    pub source: String,
    pub url: Option<String>,
    pub quote: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct ResearchProjectList {
    pub items: Vec<ResearchProject>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ResearchProjectDetail {
    pub project: ResearchProject,
    pub experiments: Vec<ResearchExperiment>,
    pub runs: Vec<ResearchRun>,
    pub papers: Vec<ResearchPaper>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ResearchExperimentDetail {
    pub experiment: ResearchExperiment,
    pub project: ResearchProject,
    pub parent: Option<ResearchExperiment>,
    pub runs: Vec<ResearchRun>,
    pub papers: Vec<ResearchPaper>,
    pub team_messages: Vec<BuildAgentMessage>,
}

pub fn experiment_status_label(status: &str) -> &'static str {
    match status {
        "running" => "Running",
        "done" => "Done",
        "failed" => "Failed",
        "frozen" => "Frozen",
        _ => "Planned",
    }
}

pub fn run_status_label(status: &str) -> &'static str {
    match status {
        "queued" => "Queued",
        "running" => "Running",
        "done" => "Done",
        "failed" => "Failed",
        "oom" => "OOM",
        _ => "Cancelled",
    }
}

pub fn is_live_run(run: &ResearchRun) -> bool {
    matches!(run.status.as_str(), "running" | "queued")
}

pub fn backend_label(backend: &str) -> String {
    match backend {
        "local" => "Local".to_owned(),
        "ssh" => "SSH".to_owned(),
        "modal" => "Modal".to_owned(),
        other => capitalize(other),
    }
}

fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `task_success` → `Task success`.
pub fn metric_label(name: &str) -> String {
    let words: String = name.chars().map(|c| if c == '_' || c == '-' { ' ' } else { c }).collect();
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    capitalize(&words)
}

/// The primary metric reads as a percentage; others as plain numbers. 100 and up drop decimals.
pub fn format_metric(value: Option<f64>, percent: bool) -> String {
    let Some(value) = value.filter(|v| v.is_finite()) else {
        return "—".to_owned();
    };
    let rounded = if value.abs() >= 100.0 { format!("{value:.0}") } else { format!("{value:.1}") };
    if percent { format!("{rounded}%") } else { rounded }
}

/// `+17.1`, `−0.9` (a real minus sign), or nothing without both sides.
pub fn format_delta(value: Option<f64>, base: Option<f64>) -> Option<String> {
    let delta = value? - base?;
    let text = format!("{:.1}", delta.abs());
    Some(if delta < 0.0 { format!("−{text}") } else { format!("+{text}") })
}

/// The metric tiles: the primary metric first, then the rest by name.
pub fn metric_names(metrics: &BTreeMap<String, f64>, primary: &str) -> Vec<String> {
    let rest = metrics.keys().filter(|k| k.as_str() != primary).cloned();
    if metrics.contains_key(primary) {
        std::iter::once(primary.to_owned()).chain(rest).collect()
    } else {
        rest.collect()
    }
}

pub struct TreeRow<'a> {
    pub experiment: &'a ResearchExperiment,
    pub depth: usize,
}

/// Experiments depth-first from their roots, each child under its parent, in the given order.
pub fn experiment_tree(experiments: &[ResearchExperiment]) -> Vec<TreeRow<'_>> {
    let ids: std::collections::HashSet<&str> = experiments.iter().map(|e| e.id.as_str()).collect();
    let mut children: HashMap<&str, Vec<&ResearchExperiment>> = HashMap::new();
    let mut roots = Vec::new();
    for e in experiments {
        match e.parent_id.as_deref().filter(|p| ids.contains(p)) {
            Some(parent) => children.entry(parent).or_default().push(e),
            None => roots.push(e),
        }
    }
    fn visit<'a>(
        e: &'a ResearchExperiment,
        depth: usize,
        children: &HashMap<&str, Vec<&'a ResearchExperiment>>,
        rows: &mut Vec<TreeRow<'a>>,
    ) {
        rows.push(TreeRow { experiment: e, depth });
        for child in children.get(e.id.as_str()).into_iter().flatten() {
            visit(child, depth + 1, children, rows);
        }
    }
    let mut rows = Vec::new();
    for root in roots {
        visit(root, 0, &children, &mut rows);
    }
    rows
}

/// Experiments with a value for the primary metric, highest first.
pub fn comparison<'a>(experiments: &'a [ResearchExperiment], primary: &str) -> Vec<(&'a ResearchExperiment, f64)> {
    let mut rows: Vec<_> = experiments
        .iter()
        .filter_map(|e| e.metrics.get(primary).copied().filter(|v| v.is_finite()).map(|v| (e, v)))
        .collect();
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    rows
}

/// The bar scale: the highest value, and at least 100 for percentages.
pub fn comparison_max(rows: &[(&ResearchExperiment, f64)], percent: bool) -> f64 {
    let floor = if percent { 100.0 } else { 0.0 };
    rows.iter().map(|(_, v)| *v).fold(floor, f64::max)
}

/// The short name of an experiment in a comparison: its branch without `orx/`.
pub fn short_name(experiment: &ResearchExperiment) -> String {
    match &experiment.branch_name {
        Some(branch) => branch.strip_prefix("orx/").unwrap_or(branch).to_owned(),
        None => experiment.title.clone(),
    }
}

/// A new experiment's title from the first line of its prompt, at most 60 characters.
pub fn title_from_prompt(prompt: &str) -> String {
    let line = prompt.trim().lines().next().unwrap_or("");
    if line.is_empty() {
        return "Experiment".to_owned();
    }
    if line.chars().count() > 60 {
        let head: String = line.chars().take(57).collect();
        return format!("{head}…");
    }
    line.to_owned()
}

/// Without a choice, the project's most recently updated experiment opens.
pub fn latest_experiment(experiments: &[ResearchExperiment]) -> Option<&ResearchExperiment> {
    experiments.iter().max_by(|a, b| a.updated_at.cmp(&b.updated_at))
}

/// Paper links open only on the web: `https://` or `http://`.
pub fn paper_link_ok(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

/// What the Run button sends Main.
pub fn run_message(command: &str) -> String {
    format!("Run the experiment command `{command}` on its branch and record the run.")
}

/// The composer hint and send label: steering a running turn, or a message to the team.
pub fn composer_placeholder(working: bool) -> &'static str {
    if working { "Steer the running experiment…" } else { "Message the team, or @mention a bot…" }
}

// --- The page ---

/// What the Research center shows: the selected experiment's feed, or a project tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ResearchView {
    #[default]
    Feed,
    Compare,
    Literature,
    Compute,
}

/// The Research page's data while the app runs (seeded by the screenshot harness).
#[derive(Debug, Clone, Default)]
pub struct ResearchPageData {
    pub loaded: bool,
    pub error: Option<String>,
    pub projects: Vec<ResearchProject>,
    pub chosen_project: Option<String>,
    pub project: Load<ResearchProjectDetail>,
    pub chosen_experiment: Option<String>,
    pub experiment: Option<ResearchExperimentDetail>,
    pub thread: ThreadMessages,
    pub view: ResearchView,
    /// The New experiment form is open, with the parent it grows from.
    pub new_experiment: Option<Option<String>>,
    /// A send, create or add in flight.
    pub busy: bool,
    /// The last write's error (such as `409 experiment_busy`), shown above the composer.
    pub action_error: Option<String>,
    pub sent: super::space_pages::SentCount,
}

impl ResearchPageData {
    /// The chosen project, else the first.
    pub fn project_id(&self) -> Option<String> {
        self.chosen_project.clone().or_else(|| self.projects.first().map(|p| p.id.clone()))
    }

    pub fn project(&self) -> Option<&ResearchProject> {
        let id = self.project_id()?;
        self.project
            .ready()
            .map(|d| &d.project)
            .filter(|p| p.id == id)
            .or_else(|| self.projects.iter().find(|p| p.id == id))
    }

    /// The open project's experiments, once its detail for that project has loaded.
    pub fn experiments(&self) -> &[ResearchExperiment] {
        match self.project.ready() {
            Some(d) if Some(&d.project.id) == self.project_id().as_ref() => &d.experiments,
            _ => &[],
        }
    }

    /// The chosen experiment, else the project's most recently updated one.
    pub fn experiment_id(&self) -> Option<String> {
        self.chosen_experiment.clone().or_else(|| latest_experiment(self.experiments()).map(|e| e.id.clone()))
    }

    pub fn experiment(&self) -> Option<&ResearchExperiment> {
        let id = self.experiment_id()?;
        self.experiment
            .as_ref()
            .map(|d| &d.experiment)
            .filter(|e| e.id == id)
            .or_else(|| self.experiments().iter().find(|e| e.id == id))
    }

    /// The open experiment's detail, when it is the loaded one.
    pub fn detail(&self) -> Option<&ResearchExperimentDetail> {
        let id = self.experiment_id()?;
        self.experiment.as_ref().filter(|d| d.experiment.id == id)
    }

    pub fn working(&self) -> bool {
        turn_active(self.thread.state.as_ref(), self.experiment().and_then(|e| e.active_run_state.as_deref()))
    }

    pub fn select_project(&mut self, id: &str) {
        self.chosen_project = Some(id.to_owned());
        self.chosen_experiment = None;
        self.project = Load::Idle;
        self.clear_experiment();
        self.view = ResearchView::Feed;
        self.new_experiment = None;
    }

    pub fn select_experiment(&mut self, id: &str) {
        if self.experiment_id().as_deref() != Some(id) {
            self.clear_experiment();
        }
        self.chosen_experiment = Some(id.to_owned());
        self.view = ResearchView::Feed;
        self.new_experiment = None;
    }

    pub fn show_view(&mut self, view: ResearchView) {
        self.view = view;
        self.new_experiment = None;
    }

    pub fn start_new_experiment(&mut self, parent: Option<String>) {
        self.new_experiment = Some(parent);
        self.action_error = None;
    }

    fn clear_experiment(&mut self) {
        self.experiment = None;
        self.thread = ThreadMessages::default();
        self.action_error = None;
    }
}

#[cfg(test)]
#[path = "space_research_tests.rs"]
mod tests;
