//! Brain page rules (docs/features/memory.md, "The desktop Brain screen"): the server's Memory
//! records, Pinned instructions, changelog and skills, joined into what the page lists. The
//! view in `crate::views::brain` only renders these.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Datelike as _, TimeZone};
use serde::Deserialize;

// ---- Server payloads (decoded leniently: unknown fields ignored, missing ones defaulted)

/// A derived Memory record or Guidance item (`GET /api/dreams/records`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DerivedRecord {
    pub id: String,
    pub scope: String,
    pub memory_scope: String,
    /// `memory` or `guidance`.
    pub kind: String,
    pub subject: String,
    pub attribute: String,
    pub claim_scope: String,
    pub polarity: String,
    pub conditions: String,
    pub target: Option<String>,
    pub issue: Option<String>,
    pub tier: String,
    pub text: String,
    pub qualifiers: Vec<String>,
    pub evidence: Vec<String>,
    pub status: String,
    pub version: i64,
    pub created_at: String,
    pub updated_at: String,
    /// How a Guidance item fared in measured Main turns; only Guidance has one.
    pub effect: Option<GuidanceEffect>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GuidanceEffect {
    pub opportunities: i64,
    pub complied: i64,
    pub harmed: i64,
    pub flagged: i64,
    pub verdict: String,
}

/// A Pinned instruction (`GET /api/pinned-instructions`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PinnedInstruction {
    pub id: String,
    pub scope_owner: String,
    pub source_bot_id: Option<String>,
    pub text: String,
    pub subject: String,
    pub attribute: String,
    pub conversation_id: Option<String>,
    pub source_message_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub superseded_by: Option<String>,
    /// Whether it fits the prompt budget.
    pub delivered: bool,
}

impl PinnedInstruction {
    pub fn scope_key(&self) -> String {
        if self.scope_owner.is_empty() {
            "general".to_owned()
        } else {
            format!("bot:{}", self.scope_owner)
        }
    }
}

/// One entry of Brain's changelog (`GET /api/brain/changes`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BrainChange {
    /// The dream change id (what undo takes), or the pin id for a pin Main created.
    pub id: String,
    pub at: String,
    /// `dreamer`, `main` or `operator`.
    pub actor: String,
    /// `memory`, `guidance` or `pin`.
    pub kind: String,
    /// `added`, `edited`, `retired` or `deleted`.
    pub action: String,
    pub operation: String,
    /// The text after the change; for a retire or delete, the text it took away.
    pub text: Option<String>,
    pub previous_text: Option<String>,
    pub original_text: Option<String>,
    pub reason: Option<String>,
    pub record_id: Option<String>,
    pub attribute: Option<String>,
    pub pin_id: Option<String>,
    pub dream_id: Option<String>,
    pub undoable: bool,
    pub undone_at: Option<String>,
}

/// An installed skill (`GET /api/skills`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SkillRecord {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub path: String,
    pub tools: Vec<String>,
    pub is_built_in: bool,
    pub enabled: bool,
    pub used_by: Vec<SkillUser>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SkillUser {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct RecordsResponse {
    pub records: Vec<DerivedRecord>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PinsResponse {
    pub pins: Vec<PinnedInstruction>,
    pub budget_chars: usize,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ChangesResponse {
    pub changes: Vec<BrainChange>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SkillsResponse {
    pub items: Vec<SkillRecord>,
}

/// A Dreamer skill or SOP delta proposal (`GET /api/dreams/skill-proposals`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SkillProposal {
    pub id: String,
    pub dream_id: String,
    pub skill: String,
    pub base_hash: String,
    pub candidate: String,
    pub diff: String,
    pub rationale: String,
    pub evidence: Vec<String>,
    pub status: String,
    pub created_at: String,
    pub decided_at: Option<String>,
    pub applied_at: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SkillProposalView {
    #[serde(flatten)]
    pub proposal: SkillProposal,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SkillProposalsResponse {
    pub proposals: Vec<SkillProposalView>,
}

/// One Self-Improvement Memory (SIM) ledger row (`GET /api/dreams/sim`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SimEntry {
    pub id: String,
    pub dream_id: Option<String>,
    pub change_id: Option<String>,
    pub proposal_id: Option<String>,
    pub record_id: Option<String>,
    pub issue_key: String,
    pub target_scope: String,
    pub target_model: String,
    pub edit_diff: String,
    pub rationale: String,
    pub predicted_effect: String,
    pub observed_effect: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct SimResponse {
    pub entries: Vec<SimEntry>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CalibrationSummary {
    pub labeled: i64,
    pub opportunity_agreement: Option<f64>,
    pub compliance_agreement: Option<f64>,
}

/// Operator health digest and calibration status (`GET /api/dreams/health`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DreamHealthDigest {
    pub calibration: CalibrationSummary,
    pub calibration_circuit_breaker_tripped: bool,
    pub guidance_active: i64,
    pub guidance_staged: i64,
    pub guidance_reverted: i64,
    pub guidance_retired: i64,
    pub operator_undos: i64,
    pub sim_stale_model: i64,
    pub sim_rejected: i64,
    pub tool_errors_7d: i64,
    pub corrections_7d: i64,
    pub pending_skill_proposals: i64,
    pub queued_learning_agenda: i64,
    pub flagged_research_briefs: i64,
}

/// A recurring gap queued for offline research (`GET /api/dreams/learning-agenda`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LearningAgendaItem {
    pub id: String,
    pub gap_key: String,
    pub target_scope: String,
    pub query: String,
    pub summary: String,
    pub evidence: Vec<String>,
    pub occurrence_count: i64,
    pub priority: i64,
    pub status: String,
    pub brief_id: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct AgendaResponse {
    pub items: Vec<LearningAgendaItem>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ResearchSource {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// A quarantined `third_party` web research brief (`GET /api/dreams/research-briefs`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ResearchBrief {
    pub id: String,
    pub agenda_id: String,
    pub dream_id: String,
    pub provenance: String,
    pub target_scope: String,
    pub query: String,
    pub summary: String,
    pub sources: Vec<ResearchSource>,
    pub lint_status: String,
    pub lint_findings: Vec<String>,
    pub proposal_id: Option<String>,
    pub freshness_at: String,
    pub created_at: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct ResearchBriefsResponse {
    pub briefs: Vec<ResearchBrief>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CollisionRecordView {
    pub id: String,
    pub kind: String,
    pub subject: String,
    pub attribute: String,
    pub claim_scope: String,
    pub text: String,
    pub status: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NearCollision {
    pub change_id: String,
    pub dream_id: String,
    pub created_at: String,
    pub differs: Vec<String>,
    pub new_record: CollisionRecordView,
    pub existing_record: CollisionRecordView,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct CollisionsResponse {
    pub collisions: Vec<NearCollision>,
}

// ---- Loaded state

/// One source's load state. A reload keeps `Ready` data on screen until the answer arrives.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum BrainLoad<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> BrainLoad<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Self::Ready(value) => Some(value),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn is_loading(&self) -> bool {
        matches!(self, Self::Loading)
    }

    pub fn error(&self) -> Option<&str> {
        match self {
            Self::Failed(message) => Some(message),
            _ => None,
        }
    }

    fn mark_loading(&mut self) {
        if !matches!(self, Self::Ready(_)) {
            *self = Self::Loading;
        }
    }
}

/// An operator undo in flight or finished, keyed by change id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoState {
    Pending,
    Done,
    Failed(String),
}

/// Everything the Brain page shows, held on `AppState` so it outlives the view.
#[derive(Debug, Clone, Default)]
pub struct BrainData {
    pub records: BrainLoad<Vec<DerivedRecord>>,
    pub collisions: BrainLoad<Vec<NearCollision>>,
    pub pins: BrainLoad<Vec<PinnedInstruction>>,
    pub changes: BrainLoad<Vec<BrainChange>>,
    pub skills: BrainLoad<Vec<SkillRecord>>,
    pub skill_proposals: BrainLoad<Vec<SkillProposal>>,
    pub health: BrainLoad<DreamHealthDigest>,
    pub sim: BrainLoad<Vec<SimEntry>>,
    pub agenda: BrainLoad<Vec<LearningAgendaItem>>,
    pub briefs: BrainLoad<Vec<ResearchBrief>>,
    pub undo: HashMap<String, UndoState>,
    pub proposal_action: HashMap<String, UndoState>,
    pub collision_action: HashMap<String, UndoState>,
    pub agenda_action: HashMap<String, UndoState>,
    pub agenda_enqueue: Option<UndoState>,
    /// Bumped by each load; an answer from an older load is dropped.
    generation: u64,
}

impl BrainData {
    pub fn needs_load(&self) -> bool {
        matches!(self.records, BrainLoad::Idle)
    }

    /// Starts a load of every source and returns its generation.
    pub fn begin_load(&mut self) -> u64 {
        self.generation += 1;
        self.records.mark_loading();
        self.collisions.mark_loading();
        self.pins.mark_loading();
        self.changes.mark_loading();
        self.skills.mark_loading();
        self.skill_proposals.mark_loading();
        self.health.mark_loading();
        self.sim.mark_loading();
        self.agenda.mark_loading();
        self.briefs.mark_loading();
        self.generation
    }

    pub fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }

    pub fn changes_or_empty(&self) -> &[BrainChange] {
        self.changes.ready().map_or(&[], Vec::as_slice)
    }
}

// ---- Tabs, filters

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BrainTab {
    #[default]
    Memory,
    Skills,
    Learning,
}

impl BrainTab {
    pub const ALL: [Self; 3] = [Self::Memory, Self::Skills, Self::Learning];

    /// The tabs in the sidebar: Learning shows Dreaming's own workings (judge scores, edit
    /// deltas, raw gap scopes), so it is a Developer mode tab.
    pub fn shown(developer_mode: bool) -> &'static [Self] {
        if developer_mode {
            &Self::ALL
        } else {
            &Self::ALL[..2]
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Memory => "Memory",
            Self::Skills => "Skills",
            Self::Learning => "Learning",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LearningSection {
    #[default]
    Health,
    Agenda,
    Research,
}

/// The tab's count, once its data is loaded.
pub fn tab_count(data: &BrainData, tab: BrainTab) -> Option<usize> {
    match tab {
        BrainTab::Memory => {
            let records = data.records.ready()?;
            let pins = data.pins.ready().map_or(&[][..], Vec::as_slice);
            Some(
                memory_entries(records, pins, &[])
                    .iter()
                    .filter(|e| e.status == StatusFilter::InUse)
                    .count(),
            )
        }
        BrainTab::Skills => data.skills.ready().map(Vec::len),
        BrainTab::Learning => {
            let proposals = data.skill_proposals.ready();
            let agenda = data.agenda.ready();
            if proposals.is_none() && agenda.is_none() {
                return None;
            }
            let pending = proposals.map_or(0, |items| {
                items
                    .iter()
                    .filter(|p| matches!(p.status.as_str(), "proposed" | "acknowledged"))
                    .count()
            });
            let queued = agenda.map_or(0, |items| {
                items.iter().filter(|a| a.status == "queued").count()
            });
            let total = pending + queued;
            (total > 0).then_some(total)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    Memory,
    Guidance,
    Pinned,
}

impl EntryKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Memory => "Memory",
            Self::Guidance => "Guidance",
            Self::Pinned => "Pinned",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KindFilter {
    #[default]
    All,
    Memory,
    Guidance,
    Pinned,
}

impl KindFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Memory, Self::Guidance, Self::Pinned];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All Kinds",
            Self::Memory => "Memory",
            Self::Guidance => "Guidance",
            Self::Pinned => "Pinned",
        }
    }

    fn admits(self, kind: EntryKind) -> bool {
        match self {
            Self::All => true,
            Self::Memory => kind == EntryKind::Memory,
            Self::Guidance => kind == EntryKind::Guidance,
            Self::Pinned => kind == EntryKind::Pinned,
        }
    }

    fn admits_change(self, kind: &str) -> bool {
        match self {
            Self::All => true,
            Self::Memory => kind == "memory",
            Self::Guidance => kind == "guidance",
            Self::Pinned => kind == "pin",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StatusFilter {
    #[default]
    InUse,
    Retired,
}

impl StatusFilter {
    pub fn label(self) -> &'static str {
        match self {
            Self::InUse => "In Use",
            Self::Retired => "Retired",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Recent,
    MostUsed,
}

impl Order {
    pub fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::MostUsed => "Most Used",
        }
    }
}

/// The Memory tab's filter. `scope`/`actor` of `None` mean all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryFilter {
    pub scope: Option<String>,
    pub kind: KindFilter,
    pub actor: Option<String>,
    pub order: Order,
    pub status: StatusFilter,
    pub query: String,
}

/// The actors who can have learned something, in menu order.
pub const ACTORS: [&str; 3] = ["dreamer", "main", "operator"];

// ---- Memory entries

/// A record or pin as the Memory list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryEntry {
    /// The record id or pin id.
    pub id: String,
    pub kind: EntryKind,
    /// `general`, or the server's scope (`project:<id>`, `bot:<id>`).
    pub scope: String,
    pub text: String,
    pub status: StatusFilter,
    /// Who learned it: `dreamer`, `main` or `operator`.
    pub actor: String,
    pub created_at: String,
    pub updated_at: String,
    /// Measured uses; only Guidance has them.
    pub uses: Option<i64>,
    /// Observations a record rests on.
    pub evidence: usize,
    /// Waiting silently in `staged` until the target bot sleeps past cooldown.
    pub staged: bool,
    search: String,
}

/// What a record's status means on Brain; dropped, rejected and proposed records are not shown.
pub fn record_state(status: &str) -> Option<StatusFilter> {
    match status {
        "active" | "waiting" | "staged" => Some(StatusFilter::InUse),
        "retired" | "superseded" => Some(StatusFilter::Retired),
        _ => None,
    }
}

pub fn record_scope_key(record: &DerivedRecord) -> &str {
    if !record.memory_scope.trim().is_empty() {
        record.memory_scope.as_str()
    } else {
        record.scope.as_str()
    }
}

fn scope_key(scope: &str) -> String {
    match scope {
        "" | "global" | "general" => "general".to_owned(),
        other => other.to_owned(),
    }
}

/// "General", or a project's or bot's id.
fn scope_label(key: &str) -> String {
    match key {
        "" | "global" | "general" => "General".to_owned(),
        other => other.split_once(':').map_or(other, |(_, id)| id).to_owned(),
    }
}

/// The names the desktop knows for project and bot scopes: Spaces by id, bots by id.
/// A scope it cannot name keeps its id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeNames {
    projects: HashMap<String, String>,
    bots: HashMap<String, String>,
}

impl ScopeNames {
    pub fn new(
        projects: impl IntoIterator<Item = (String, String)>,
        bots: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        let named = |(id, name): (String, String)| {
            let name = name.trim().to_owned();
            (!name.is_empty()).then_some((id, name))
        };
        Self {
            projects: projects.into_iter().filter_map(named).collect(),
            bots: bots.into_iter().filter_map(named).collect(),
        }
    }

    /// "General", a project's or bot's name, else its id.
    pub fn label(&self, key: &str) -> String {
        let named = match key.split_once(':') {
            Some(("project", id)) => self.projects.get(id),
            Some(("bot", id)) => self.bots.get(id),
            _ => None,
        };
        named.cloned().unwrap_or_else(|| scope_label(key))
    }

    /// A bot's name, else its id.
    pub fn bot(&self, id: &str) -> String {
        self.bots.get(id).cloned().unwrap_or_else(|| id.to_owned())
    }
}

/// The bots an item reaches through its scope, and how to say it. A project's members are not
/// known to the desktop, so a project names its work instead of listing bots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Audience {
    pub bots: Vec<String>,
    pub label: String,
}

pub fn scope_audience(key: &str, names: &ScopeNames, bots: &[String]) -> Audience {
    match key.split_once(':') {
        Some(("project", _)) => Audience {
            bots: Vec::new(),
            label: format!("Work in {}", names.label(key)),
        },
        Some(("bot", id)) => Audience {
            bots: vec![id.to_owned()],
            label: format!("{} only", names.bot(id)),
        },
        _ => Audience {
            bots: bots.to_vec(),
            label: "Whole team".to_owned(),
        },
    }
}

/// The bot a Guidance target names: `main` or `agent:<id>`; other targets name no bot.
pub fn target_bot(target: &str) -> Option<String> {
    match target.split_once(':') {
        None if target == "main" => Some("main".to_owned()),
        Some(("agent", id)) if !id.is_empty() => Some(id.to_owned()),
        _ => None,
    }
}

pub fn memory_entries(
    records: &[DerivedRecord],
    pins: &[PinnedInstruction],
    changes: &[BrainChange],
) -> Vec<MemoryEntry> {
    let from_records = records.iter().filter_map(|record| {
        let status = record_state(&record.status)?;
        let kind = if record.kind == "guidance" {
            EntryKind::Guidance
        } else {
            EntryKind::Memory
        };
        let mut search = vec![
            record.text.as_str(),
            &record.subject,
            &record.attribute,
            &record.conditions,
        ];
        search.extend(record.issue.as_deref());
        search.extend(record.qualifiers.iter().map(String::as_str));
        Some(MemoryEntry {
            id: record.id.clone(),
            kind,
            scope: scope_key(record_scope_key(record)),
            text: record.text.clone(),
            status,
            actor: learned_by(&record.id, changes),
            created_at: record.created_at.clone(),
            updated_at: record.updated_at.clone(),
            uses: record.effect.as_ref().map(|e| e.opportunities),
            evidence: record.evidence.len(),
            staged: record.status == "staged",
            search: search.join("\n").to_lowercase(),
        })
    });
    let from_pins = pins.iter().map(|pin| MemoryEntry {
        id: pin.id.clone(),
        kind: EntryKind::Pinned,
        scope: pin.scope_key(),
        text: pin.text.clone(),
        status: if pin.superseded_by.is_some() {
            StatusFilter::Retired
        } else {
            StatusFilter::InUse
        },
        actor: pin_actor(pin, changes),
        created_at: pin.created_at.clone(),
        updated_at: pin.updated_at.clone(),
        uses: None,
        evidence: 0,
        staged: false,
        search: [pin.text.as_str(), &pin.subject, &pin.attribute]
            .join("\n")
            .to_lowercase(),
    });
    from_records.chain(from_pins).collect()
}

fn pin_actor(pin: &PinnedInstruction, changes: &[BrainChange]) -> String {
    entry_history(&pin.id, changes)
        .into_iter()
        .find(|c| c.action == "added")
        .map(|c| c.actor.clone())
        .or_else(|| pin.source_bot_id.clone())
        .unwrap_or_else(|| {
            if pin.source_message_id.is_some() {
                "main"
            } else {
                "operator"
            }
            .to_owned()
        })
}

/// Whether every word of `query` is in `haystack` (already lowercase).
fn matches_words(query: &str, haystack: &str) -> bool {
    query
        .split_whitespace()
        .all(|word| haystack.contains(&word.to_lowercase()))
}

pub fn filter_entries<'a>(
    entries: &'a [MemoryEntry],
    filter: &MemoryFilter,
) -> Vec<&'a MemoryEntry> {
    let mut shown: Vec<&MemoryEntry> = entries
        .iter()
        .filter(|e| e.status == filter.status)
        .filter(|e| filter.kind.admits(e.kind))
        .filter(|e| filter.scope.as_ref().is_none_or(|scope| &e.scope == scope))
        .filter(|e| filter.actor.as_ref().is_none_or(|actor| &e.actor == actor))
        .filter(|e| matches_words(&filter.query, &e.search))
        .collect();
    shown.sort_by(|left, right| {
        let by_use = match filter.order {
            Order::MostUsed => right.uses.unwrap_or(-1).cmp(&left.uses.unwrap_or(-1)),
            Order::Recent => std::cmp::Ordering::Equal,
        };
        by_use.then_with(|| right.updated_at.cmp(&left.updated_at))
    });
    shown
}

/// A Scope filter option: `key` of `None` is All.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeCount {
    pub key: Option<String>,
    pub label: String,
    pub count: usize,
}

/// General first, then by the name on screen; the key breaks ties between equal names.
fn scope_order(key: &str, names: &ScopeNames) -> (bool, String, String) {
    (
        key != "general",
        names.label(key).to_lowercase(),
        key.to_owned(),
    )
}

/// All, General, then each other scope by name, counting entries with `status`.
pub fn scope_counts(
    entries: &[MemoryEntry],
    status: StatusFilter,
    names: &ScopeNames,
) -> Vec<ScopeCount> {
    let mut counts: BTreeMap<(bool, String, String), (String, usize)> = BTreeMap::new();
    counts.insert(scope_order("general", names), ("general".to_owned(), 0));
    let mut all = 0;
    for entry in entries.iter().filter(|e| e.status == status) {
        all += 1;
        counts
            .entry(scope_order(&entry.scope, names))
            .or_insert_with(|| (entry.scope.clone(), 0))
            .1 += 1;
    }
    std::iter::once(ScopeCount {
        key: None,
        label: "All".to_owned(),
        count: all,
    })
    .chain(counts.into_values().map(|(key, count)| ScopeCount {
        label: names.label(&key),
        key: Some(key),
        count,
    }))
    .collect()
}

/// Groups already-filtered entries by scope, General first, keeping their order.
pub fn group_by_scope<'a>(
    entries: Vec<&'a MemoryEntry>,
    names: &ScopeNames,
) -> Vec<(String, Vec<&'a MemoryEntry>)> {
    let mut groups: BTreeMap<(bool, String, String), Vec<&MemoryEntry>> = BTreeMap::new();
    for entry in entries {
        groups
            .entry(scope_order(&entry.scope, names))
            .or_default()
            .push(entry);
    }
    groups
        .into_values()
        .map(|items| (names.label(&items[0].scope), items))
        .collect()
}

/// Where a row's item came from: a pin is the user's words; a record rests on Observations.
pub fn entry_source(entry: &MemoryEntry) -> String {
    let observations = plural(entry.evidence, "observation", "observations");
    match entry.kind {
        EntryKind::Pinned => "Pinned (your words)".to_owned(),
        EntryKind::Guidance => format!("Guidance ({observations})"),
        EntryKind::Memory => observations,
    }
}

/// A Guidance item's measured uses ("31×"); nothing else is measured yet.
pub fn uses_label(entry: &MemoryEntry) -> Option<String> {
    entry.uses.map(|uses| format!("{}×", uses.max(0)))
}

// ---- Inline code

/// A run of an item's text: plain, or code the bots wrote between backticks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSpan {
    pub text: String,
    pub code: bool,
}

impl TextSpan {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            code: false,
        }
    }

    pub fn code(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            code: true,
        }
    }
}

/// Splits `text` at matched backticks; an unmatched or empty pair stays as written.
pub fn inline_code(text: &str) -> Vec<TextSpan> {
    let mut spans: Vec<TextSpan> = Vec::new();
    let push_text = |spans: &mut Vec<TextSpan>, part: &str| {
        if part.is_empty() {
            return;
        }
        match spans.last_mut() {
            Some(last) if !last.code => last.text.push_str(part),
            _ => spans.push(TextSpan::text(part)),
        }
    };
    let mut rest = text;
    while let Some(open) = rest.find('`') {
        let after = &rest[open + 1..];
        match after.find('`') {
            Some(close) if close > 0 => {
                push_text(&mut spans, &rest[..open]);
                spans.push(TextSpan::code(&after[..close]));
                rest = &after[close + 1..];
            }
            _ => {
                push_text(&mut spans, &rest[..=open]);
                rest = after;
            }
        }
    }
    push_text(&mut spans, rest);
    spans
}

/// The text without its backticks, for one-line rows.
pub fn plain_text(text: &str) -> String {
    inline_code(text)
        .into_iter()
        .map(|span| span.text)
        .collect()
}

/// The text as wrap units: words split at whitespace outside code, with a code span and the
/// punctuation touching it kept together.
pub fn quote_words(text: &str) -> Vec<Vec<TextSpan>> {
    let mut words: Vec<Vec<TextSpan>> = Vec::new();
    let mut current: Vec<TextSpan> = Vec::new();
    for span in inline_code(text) {
        if span.code {
            current.push(span);
            continue;
        }
        let mut parts = span.text.split(char::is_whitespace).peekable();
        while let Some(part) = parts.next() {
            if !part.is_empty() {
                current.push(TextSpan::text(part));
            }
            // Whitespace follows every part but the last: the word ends there.
            if parts.peek().is_some() && !current.is_empty() {
                words.push(std::mem::take(&mut current));
            }
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

// ---- Changelog

fn touches(change: &BrainChange, id: &str) -> bool {
    change.record_id.as_deref() == Some(id)
        || change.pin_id.as_deref() == Some(id)
        || (change.kind == "pin" && change.record_id.is_none() && change.id == id)
}

/// An entry's changelog, oldest first.
pub fn entry_history<'a>(id: &str, changes: &'a [BrainChange]) -> Vec<&'a BrainChange> {
    let mut history: Vec<&BrainChange> = changes.iter().filter(|c| touches(c, id)).collect();
    history.sort_by(|left, right| left.at.cmp(&right.at));
    history
}

/// Who added a record: its first `added` change, else its first change, else the Dreamer.
fn learned_by(id: &str, changes: &[BrainChange]) -> String {
    let history = entry_history(id, changes);
    history
        .iter()
        .find(|c| c.action == "added")
        .or(history.first())
        .map_or_else(|| "dreamer".to_owned(), |c| c.actor.clone())
}

/// The changelog for History, newest first as the server sends it.
pub fn filter_changes<'a>(
    changes: &'a [BrainChange],
    kind: KindFilter,
    actor: Option<&str>,
    query: &str,
) -> Vec<&'a BrainChange> {
    changes
        .iter()
        .filter(|c| kind.admits_change(&c.kind))
        .filter(|c| actor.is_none_or(|actor| c.actor == actor))
        .filter(|c| {
            let haystack = [
                c.text.as_deref(),
                c.previous_text.as_deref(),
                c.original_text.as_deref(),
                c.reason.as_deref(),
                c.attribute.as_deref(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();
            matches_words(query, &haystack)
        })
        .collect()
}

/// An entry's change today: "Edited" at "10:10".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentChange {
    pub action: &'static str,
    pub time: String,
}

/// The entry's latest change, when it was today.
pub fn recent_change<Tz: TimeZone>(
    id: &str,
    changes: &[BrainChange],
    now: &DateTime<Tz>,
) -> Option<RecentChange>
where
    Tz::Offset: std::fmt::Display,
{
    let last = entry_history(id, changes).into_iter().last()?;
    let at = DateTime::parse_from_rfc3339(&last.at)
        .ok()?
        .with_timezone(&now.timezone());
    let action = match last.action.as_str() {
        "added" => "Added",
        "edited" => "Edited",
        "retired" => "Retired",
        "deleted" => "Deleted",
        _ => "Changed",
    };
    (at.date_naive() == now.date_naive()).then(|| RecentChange {
        action,
        time: at.format("%H:%M").to_string(),
    })
}

/// What a change did, after its actor's name: "Dreamer merged older memories into it".
pub fn change_phrase(change: &BrainChange) -> String {
    match change.operation.as_str() {
        "add" => "added it",
        "split" => "split it from a broader memory",
        "merge" => "merged older memories into it",
        "rephrase" | "pin_rephrase" => "reworded it",
        "retire" | "pin_retire" => "retired it",
        "return" => "brought it back",
        "reclassify" => "moved it between short- and long-term",
        "delete" | "pin_delete" => "deleted it",
        "pin_add" if change.actor == "main" => "pinned your words",
        "pin_add" => "pinned it",
        _ => return format!("{} it", action_label(&change.action).to_lowercase()),
    }
    .to_owned()
}

/// The text a rewording replaced; a merge's inputs are not one text, so it has none.
pub fn change_was(change: &BrainChange) -> Option<&str> {
    matches!(change.operation.as_str(), "rephrase" | "pin_rephrase")
        .then_some(change.previous_text.as_deref())
        .flatten()
        .filter(|text| !text.trim().is_empty())
}

/// What Esc does next on the Brain page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EscapeStep {
    CloseInspector,
    ClearSearch,
    HideSearch,
    LeaveHistory,
}

/// Esc closes the inspector, then clears search, then hides it, then leaves History.
pub fn escape_step(
    inspector_open: bool,
    search_shown: bool,
    query: &str,
    history: bool,
) -> Option<EscapeStep> {
    if inspector_open {
        Some(EscapeStep::CloseInspector)
    } else if !query.is_empty() {
        Some(EscapeStep::ClearSearch)
    } else if search_shown {
        Some(EscapeStep::HideSearch)
    } else {
        history.then_some(EscapeStep::LeaveHistory)
    }
}

pub fn can_undo(change: &BrainChange, state: Option<&UndoState>) -> bool {
    change.undoable
        && change.undone_at.is_none()
        && !matches!(state, Some(UndoState::Pending | UndoState::Done))
}

/// The three reasons the server takes for an undo, with their menu labels.
pub const UNDO_REASONS: [(&str, &str); 3] = [
    ("wrong", "Undo: It Is Wrong"),
    ("unclear", "Undo: It Is Unclear"),
    ("not_now", "Undo: Not Now"),
];

/// A refused undo as one sentence: 409 means the change can no longer be undone.
pub fn undo_error(status: Option<u16>, message: &str) -> String {
    let message = message.trim();
    // The client keeps only the status for most server errors; say what that status means.
    let generic = message.starts_with("Server returned HTTP");
    match (status, message.is_empty() || generic) {
        (Some(409), true) => {
            "Can't undo this: it changed since, or it can no longer be undone.".to_owned()
        }
        (Some(code), true) if generic => {
            format!("Couldn't undo. The server returned an error (HTTP {code}).")
        }
        (_, true) => "Couldn't undo. Try again.".to_owned(),
        (Some(409), false) => format!("Can't undo this: {message}"),
        (_, false) => format!("Couldn't undo: {message}"),
    }
}

// ---- Labels

fn sentence_case(text: &str) -> String {
    let text = text.trim();
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

pub fn actor_label(actor: &str) -> String {
    match actor {
        "dreamer" => "Dreamer".to_owned(),
        "main" => "Main".to_owned(),
        "operator" => "Operator".to_owned(),
        other => sentence_case(other),
    }
}

pub fn action_label(action: &str) -> &str {
    match action {
        "added" => "Added",
        "edited" => "Edited",
        "retired" => "Retired",
        "deleted" => "Deleted",
        other => other,
    }
}

pub fn change_kind_label(kind: &str) -> &str {
    match kind {
        "memory" => "Memory",
        "guidance" => "Guidance",
        "pin" => "Pinned",
        other => other,
    }
}

pub fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

// ---- Time

fn parse_at<Tz: TimeZone>(iso: &str, now: &DateTime<Tz>) -> Option<DateTime<Tz>> {
    DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|at| at.with_timezone(&now.timezone()))
}

/// "12 Nov", or "12 Nov 2025" outside the current year; "Today" for today.
pub fn format_day<Tz: TimeZone>(iso: &str, now: &DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    match parse_at(iso, now) {
        Some(at) if at.date_naive() == now.date_naive() => "Today".to_owned(),
        Some(at) if at.year() == now.year() => at.format("%-d %b").to_string(),
        Some(at) => at.format("%-d %b %Y").to_string(),
        None => iso.to_owned(),
    }
}

/// A changelog time: "16:42" today, else the day.
pub fn format_when<Tz: TimeZone>(iso: &str, now: &DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    match parse_at(iso, now) {
        Some(at) if at.date_naive() == now.date_naive() => at.format("%H:%M").to_string(),
        Some(_) => format_day(iso, now),
        None => iso.to_owned(),
    }
}

// ---- Skills

/// Yours and built-in skills matching `query`, each by name.
pub fn group_skills<'a>(
    skills: &'a [SkillRecord],
    query: &str,
) -> (Vec<&'a SkillRecord>, Vec<&'a SkillRecord>) {
    let mut shown: Vec<&SkillRecord> = skills
        .iter()
        .filter(|s| {
            matches_words(
                query,
                &format!("{}\n{}", s.name, s.description).to_lowercase(),
            )
        })
        .collect();
    shown.sort_by(|left, right| left.name.cmp(&right.name));
    shown.into_iter().partition(|s| !s.is_built_in)
}

/// Pending or acknowledged skill proposals matching `query`, newest first.
pub fn pending_skill_proposals<'a>(
    proposals: &'a [SkillProposal],
    query: &str,
) -> Vec<&'a SkillProposal> {
    let mut shown: Vec<&SkillProposal> = proposals
        .iter()
        .filter(|p| matches!(p.status.as_str(), "proposed" | "acknowledged"))
        .filter(|p| {
            matches_words(
                query,
                &format!("{}\n{}", p.skill, p.rationale).to_lowercase(),
            )
        })
        .collect();
    shown.sort_by(|left, right| right.created_at.cmp(&left.created_at));
    shown
}

pub fn sim_status_label(status: &str) -> &'static str {
    match status {
        "staged" => "Staged",
        "applied" => "Applied",
        "reverted" => "Reverted",
        "rejected" => "Rejected",
        "stale_model" => "Stale model",
        _ => "Unknown",
    }
}

pub fn proposal_status_label(status: &str) -> &'static str {
    match status {
        "proposed" => "Proposed",
        "acknowledged" => "Acknowledged",
        "dismissed" => "Dismissed",
        "applied" => "Applied",
        _ => "Unknown",
    }
}

pub fn agenda_status_label(status: &str) -> &'static str {
    match status {
        "queued" => "Queued",
        "researched" => "Researched",
        "dismissed" => "Dismissed",
        "failed" => "Failed",
        _ => "Unknown",
    }
}

pub fn agreement_label(cal: &CalibrationSummary) -> String {
    if cal.labeled == 0 {
        return "Unlabeled".to_owned();
    }
    let avg = match (cal.opportunity_agreement, cal.compliance_agreement) {
        (Some(a), Some(b)) => Some(((a + b) * 50.0).round()),
        (Some(a), None) | (None, Some(a)) => Some((a * 100.0).round()),
        (None, None) => None,
    };
    match avg {
        Some(pct) => format!("{pct:.0}% ({})", cal.labeled),
        None => format!("{} labeled", cal.labeled),
    }
}

pub fn proposal_error(status: Option<u16>, message: &str) -> String {
    let message = message.trim();
    let generic = message.starts_with("Server returned HTTP");
    match (status, message.is_empty() || generic) {
        (Some(409), true) => "The skill changed since this proposal was drafted.".to_owned(),
        (Some(409), false) => message.to_owned(),
        (Some(code), true) if generic => {
            format!("Couldn't complete action. The server returned an error (HTTP {code}).")
        }
        (_, true) => "Couldn't complete action. Try again.".to_owned(),
        (_, false) => message.to_owned(),
    }
}

pub fn scope_display(scope: &str, main_name: &str) -> String {
    if scope == "main" {
        return main_name.to_owned();
    }
    if let Some(bot) = scope.strip_prefix("agent:") {
        return format!("Bot: {bot}");
    }
    if let Some(skill) = scope.strip_prefix("skill:") {
        return format!("Skill: {skill}");
    }
    scope_label(scope)
}

/// Percent-escapes everything but `A-Z a-z 0-9 - _ . ~` for a URL path segment.
pub fn path_segment(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
#[path = "brain_tests.rs"]
mod tests;
