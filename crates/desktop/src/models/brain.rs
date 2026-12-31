//! Brain page rules (docs/features/memory.md, "The desktop Brain screen"): the server's Memory
//! records, Pinned instructions, changelog and skills, joined into what the page lists. The
//! view in `crate::views::brain` only renders these.

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Datelike as _, TimeZone};
use serde::{Deserialize, Serialize};

// ---- Server payloads (decoded leniently: unknown fields ignored, missing ones defaulted)

/// A derived Memory record or Guidance item (`GET /api/dreams/records`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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
}

/// A Pinned instruction (`GET /api/pinned-instructions`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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
    /// Missing on older servers that only had standing instructions.
    pub always_apply: Option<bool>,
    /// Whether it fits the standing instruction budget.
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
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SkillRecord {
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub path: String,
    pub tools: Vec<String>,
    pub is_built_in: bool,
    pub enabled: bool,
    pub plugin_id: Option<String>,
    pub used_by: Vec<SkillUser>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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
    pub undo: HashMap<String, UndoState>,
    pub collision_action: HashMap<String, UndoState>,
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
    /// What changed in Memory, newest first, with Undo.
    History,
    Skills,
}

impl BrainTab {
    pub const ALL: [Self; 3] = [Self::Memory, Self::History, Self::Skills];

    pub fn label(self) -> &'static str {
        match self {
            Self::Memory => "Memory",
            Self::History => "History",
            Self::Skills => "Skills",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EntryStatus {
    #[default]
    InUse,
    Retired,
}

impl EntryStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::InUse => "In Use",
            Self::Retired => "Retired",
        }
    }
}

// ---- Memory entries

/// A record or pin as the Memory list shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryEntry {
    /// The record id or pin id.
    pub id: String,
    /// The user's own words, rather than a note a bot took.
    pub pinned: bool,
    /// `general`, or the server's scope (`space:<id>`, `bot:<id>`).
    pub scope: String,
    /// What the note is about, as a heading, when its bot named a topic.
    pub topic: Option<String>,
    /// The bot that took the note.
    pub noted_by: Option<String>,
    pub text: String,
    pub status: EntryStatus,
    pub updated_at: String,
    /// Waiting silently in `staged` until the target bot sleeps past cooldown.
    pub staged: bool,
    search: String,
}

/// What a record's status means on Brain; dropped, rejected and proposed records are not shown.
pub fn record_state(status: &str) -> Option<EntryStatus> {
    match status {
        "active" | "waiting" | "staged" => Some(EntryStatus::InUse),
        "retired" | "superseded" => Some(EntryStatus::Retired),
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

/// "Whole Team", or a project's or bot's id.
fn scope_label(key: &str) -> String {
    match key {
        "" | "global" | "general" => "Whole Team".to_owned(),
        s if s.starts_with("conversation:group:") => "Group chat".to_owned(),
        s if s.starts_with("conversation:") => "Conversation".to_owned(),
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

    /// "Whole Team", a project's or bot's name, else its id.
    pub fn label(&self, key: &str) -> String {
        let named = match key.split_once(':') {
            Some(("space", id)) => self.projects.get(id),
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
        Some(("conversation", _)) => Audience {
            bots: Vec::new(),
            label: "This conversation only".to_owned(),
        },
        Some(("space", _)) => Audience {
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

/// Whom a record is for: the bot a Guidance item names, else its scope.
fn entry_scope(record: &DerivedRecord) -> String {
    let scope = scope_key(record_scope_key(record));
    match record.target.as_deref().and_then(target_bot) {
        Some(bot) if record.kind == "guidance" && scope == "general" => format!("bot:{bot}"),
        _ => scope,
    }
}

/// A note's topic as a heading; the catch-all topics say nothing about it.
fn topic(attribute: &str) -> Option<String> {
    let topic = sentence_case(attribute);
    (!matches!(topic.as_str(), "" | "Notes" | "Rules")).then_some(topic)
}

pub fn memory_entries(records: &[DerivedRecord], pins: &[PinnedInstruction]) -> Vec<MemoryEntry> {
    let from_records = records.iter().filter_map(|record| {
        let status = record_state(&record.status)?;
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
            pinned: false,
            scope: entry_scope(record),
            topic: topic(&record.attribute),
            noted_by: record.target.as_deref().and_then(target_bot),
            text: record.text.clone(),
            status,
            updated_at: record.updated_at.clone(),
            staged: record.status == "staged",
            search: search.join("\n").to_lowercase(),
        })
    });
    let from_pins = pins.iter().map(|pin| MemoryEntry {
        id: pin.id.clone(),
        pinned: true,
        scope: pin.scope_key(),
        topic: None,
        noted_by: None,
        text: pin.text.clone(),
        status: if pin.superseded_by.is_some() {
            EntryStatus::Retired
        } else {
            EntryStatus::InUse
        },
        updated_at: pin.updated_at.clone(),
        staged: false,
        search: [pin.text.as_str(), &pin.subject, &pin.attribute]
            .join("\n")
            .to_lowercase(),
    });
    from_records.chain(from_pins).collect()
}

/// Whether every word of `query` is in `haystack` (already lowercase).
fn matches_words(query: &str, haystack: &str) -> bool {
    query
        .split_whitespace()
        .all(|word| haystack.contains(&word.to_lowercase()))
}

/// Memory in one look: the user's instructions, the bots' notes under whom they are for, and
/// what is no longer used.
#[derive(Debug, Default)]
pub struct Overview<'a> {
    pub instructions: Vec<&'a MemoryEntry>,
    /// By scope key, General first and then by name.
    pub notes: Vec<(String, Vec<&'a MemoryEntry>)>,
    pub retired: Vec<&'a MemoryEntry>,
}

impl Overview<'_> {
    pub fn is_empty(&self) -> bool {
        self.instructions.is_empty() && self.notes.is_empty() && self.retired.is_empty()
    }
}

/// Sorts the entries `query` matches into an [`Overview`], the latest change first in each part.
pub fn overview<'a>(entries: &'a [MemoryEntry], query: &str, names: &ScopeNames) -> Overview<'a> {
    let mut shown: Vec<&MemoryEntry> = entries
        .iter()
        .filter(|e| matches_words(query, &e.search))
        .collect();
    shown.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    let (used, retired): (Vec<_>, Vec<_>) = shown
        .into_iter()
        .partition(|e| e.status == EntryStatus::InUse);
    let (instructions, notes) = used.into_iter().partition(|e| e.pinned);
    Overview {
        instructions,
        notes: group_by_scope(notes, names),
        retired,
    }
}

/// General first, then by the name on screen; the key breaks ties between equal names.
fn scope_order(key: &str, names: &ScopeNames) -> (bool, String, String) {
    (
        key != "general",
        names.label(key).to_lowercase(),
        key.to_owned(),
    )
}

/// Groups already-filtered entries by scope key, General first, keeping their order.
fn group_by_scope<'a>(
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
        .map(|items| (items[0].scope.clone(), items))
        .collect()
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

/// The changelog for History, newest first.
pub fn filter_changes<'a>(changes: &'a [BrainChange], query: &str) -> Vec<&'a BrainChange> {
    let mut shown: Vec<&BrainChange> = changes
        .iter()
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
        .collect();
    // Times from different zones do not sort as text.
    shown.sort_by_key(|change| std::cmp::Reverse(DateTime::parse_from_rfc3339(&change.at).ok()));
    shown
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
}

/// Esc closes the inspector, then clears search, then hides it.
pub fn escape_step(inspector_open: bool, search_shown: bool, query: &str) -> Option<EscapeStep> {
    if inspector_open {
        Some(EscapeStep::CloseInspector)
    } else if !query.is_empty() {
        Some(EscapeStep::ClearSearch)
    } else {
        search_shown.then_some(EscapeStep::HideSearch)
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

/// A server key or name as a heading: "package_manager" and "package-manager" are "Package manager".
pub fn sentence_case(text: &str) -> String {
    let text = text.replace(['_', '-'], " ");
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
        "main" => "Dino".to_owned(),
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
