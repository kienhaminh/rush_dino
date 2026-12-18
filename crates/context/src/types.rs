use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

pub const SUMMARY_MAX_CHARS: usize = 140;
pub const ALGO_VERSION: &str = "ppr-steiner-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeKind {
    Task,
    Msg,
    Gmsg,
    Note,
    Wait,
    Review,
    Mem,
    Obs,
    Handoff,
    Bot,
    Anchor,
}

impl NodeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Msg => "msg",
            Self::Gmsg => "gmsg",
            Self::Note => "note",
            Self::Wait => "wait",
            Self::Review => "review",
            Self::Mem => "mem",
            Self::Obs => "obs",
            Self::Handoff => "handoff",
            Self::Bot => "bot",
            Self::Anchor => "anchor",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "task" => Some(Self::Task),
            "msg" => Some(Self::Msg),
            "gmsg" => Some(Self::Gmsg),
            "note" => Some(Self::Note),
            "wait" => Some(Self::Wait),
            "review" => Some(Self::Review),
            "mem" => Some(Self::Mem),
            "obs" => Some(Self::Obs),
            "handoff" => Some(Self::Handoff),
            "bot" => Some(Self::Bot),
            "anchor" => Some(Self::Anchor),
            _ => None,
        }
    }

    pub fn default_layer(self) -> NodeLayer {
        match self {
            Self::Mem | Self::Obs => NodeLayer::Memory,
            Self::Bot | Self::Anchor => NodeLayer::Entity,
            _ => NodeLayer::Operational,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NodeLayer {
    Operational,
    Memory,
    Entity,
}

impl NodeLayer {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Operational => "operational",
            Self::Memory => "memory",
            Self::Entity => "entity",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "operational" => Some(Self::Operational),
            "memory" => Some(Self::Memory),
            "entity" => Some(Self::Entity),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    Global,
    Team,
    Bot,
    Group,
    Channel,
    Space,
    OutsideSafe,
}

impl ScopeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Team => "team",
            Self::Bot => "bot",
            Self::Group => "group",
            Self::Channel => "channel",
            Self::Space => "space",
            Self::OutsideSafe => "outside_safe",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "global" => Some(Self::Global),
            "team" => Some(Self::Team),
            "bot" => Some(Self::Bot),
            "group" => Some(Self::Group),
            "channel" => Some(Self::Channel),
            "space" => Some(Self::Space),
            "outside_safe" => Some(Self::OutsideSafe),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeClass {
    Causal,
    Structural,
    Anchor,
}

impl EdgeClass {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Causal => "causal",
            Self::Structural => "structural",
            Self::Anchor => "anchor",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "causal" => Some(Self::Causal),
            "structural" => Some(Self::Structural),
            "anchor" => Some(Self::Anchor),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeProvenance {
    Runtime,
    DbFk,
    Extractor,
    Dreaming,
}

impl EdgeProvenance {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Runtime => "runtime",
            Self::DbFk => "db_fk",
            Self::Extractor => "extractor",
            Self::Dreaming => "dreaming",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "runtime" => Some(Self::Runtime),
            "db_fk" => Some(Self::DbFk),
            "extractor" => Some(Self::Extractor),
            "dreaming" => Some(Self::Dreaming),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudienceKind {
    Outside,
    Team,
    Personal,
    DesktopMain,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TelemetrySignal {
    MapHit,
    MapMiss,
    Inspect,
    Expand,
    Find,
}

impl TelemetrySignal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MapHit => "map_hit",
            Self::MapMiss => "map_miss",
            Self::Inspect => "inspect",
            Self::Expand => "expand",
            Self::Find => "find",
        }
    }
}

pub fn task_node_id(id: &str) -> String {
    format!("task:{id}")
}

pub fn msg_node_id(id: &str) -> String {
    format!("msg:{id}")
}

pub fn gmsg_node_id(id: &str) -> String {
    format!("gmsg:{id}")
}

pub fn note_node_id(id: &str) -> String {
    format!("note:{id}")
}

pub fn wait_node_id(task_id: &str) -> String {
    format!("wait:{task_id}")
}

pub fn review_node_id(id: &str) -> String {
    format!("review:{id}")
}

pub fn mem_node_id(id: &str) -> String {
    format!("mem:{id}")
}

pub fn obs_node_id(id: &str) -> String {
    format!("obs:{id}")
}

pub fn handoff_node_id(id: &str) -> String {
    format!("handoff:{id}")
}

pub fn bot_node_id(id: &str) -> String {
    format!("bot:{id}")
}

pub fn anchor_file_id(norm_path: &str) -> String {
    format!("anchor:file:{norm_path}")
}

pub fn anchor_pr_id(canonical_pr: &str) -> String {
    format!("anchor:pr:{canonical_pr}")
}

pub fn anchor_sym_id(symbol: &str) -> String {
    format!("anchor:sym:{symbol}")
}

pub fn anchor_subject_id(slug: &str) -> String {
    format!("anchor:subject:{slug}")
}

pub fn anchor_area_id(slug: &str) -> String {
    format!("anchor:area:{slug}")
}

/// Normalize whitespace and truncate UTF-8 text cleanly at a character boundary.
pub fn truncate_summary(raw: &str, max_chars: usize) -> String {
    let normalized = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if max_chars == 0 {
        return String::new();
    }
    let count = normalized.chars().count();
    if count <= max_chars {
        return normalized;
    }
    let clipped: String = normalized
        .chars()
        .take(max_chars.saturating_sub(1))
        .collect();
    format!("{clipped}…")
}

/// Build an FTS5 prefix-match query string from free text, deduplicating tokens
/// shorter than `min_chars` and capping at 16 terms.
pub(crate) fn build_fts5_match(query: &str, min_chars: usize) -> Option<String> {
    let mut seen = BTreeSet::new();
    let mut terms = Vec::new();
    for term in query
        .to_ascii_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= min_chars)
    {
        if seen.insert(term.to_owned()) {
            terms.push(format!("\"{term}\"*"));
            if terms.len() >= 16 {
                break;
            }
        }
    }
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KgNode {
    pub id: String,
    pub kind: NodeKind,
    pub layer: NodeLayer,
    pub summary: String,
    pub status: Option<String>,
    pub owner_bot: Option<String>,
    pub scope_kind: ScopeKind,
    pub scope_id: String,
    pub mission_id: Option<String>,
    pub degree: i64,
    pub non_transmissive: bool,
    pub event_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KgEdge {
    pub src: String,
    pub dst: String,
    pub rel: String,
    pub edge_class: EdgeClass,
    pub weight: f64,
    pub provenance: EdgeProvenance,
    pub active: bool,
    pub created_at: String,
}

#[derive(Debug, Clone)]
pub struct UpsertNode {
    pub id: String,
    pub kind: NodeKind,
    pub layer: NodeLayer,
    pub summary: String,
    pub status: Option<String>,
    pub owner_bot: Option<String>,
    pub scope_kind: ScopeKind,
    pub scope_id: String,
    pub mission_id: Option<String>,
    pub event_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct UpsertEdge {
    pub src: String,
    pub dst: String,
    pub rel: String,
    pub edge_class: EdgeClass,
    pub weight: f64,
    pub provenance: EdgeProvenance,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapBudget {
    pub max_nodes: usize,
    pub max_tokens: usize,
}

impl Default for MapBudget {
    fn default() -> Self {
        Self {
            max_nodes: 14,
            max_tokens: 800,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapConfig {
    pub alpha: f64,
    pub eps: f64,
    pub max_hops: u8,
    pub hub_degree_cap: i64,
    pub theta_abs: f64,
    pub rel_floor: f64,
    pub max_bridge_nodes: usize,
    pub budget: MapBudget,
}

impl Default for MapConfig {
    fn default() -> Self {
        Self {
            alpha: 0.40,
            eps: 1e-3,
            max_hops: 3,
            hub_degree_cap: 25,
            theta_abs: 0.015,
            rel_floor: 0.10,
            max_bridge_nodes: 2,
            budget: MapBudget::default(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ViewerScope {
    pub bot_id: String,
    pub audience: Option<AudienceKind>,
    pub allowed_groups: BTreeSet<String>,
    pub allowed_spaces: BTreeSet<String>,
    pub allowed_channels: BTreeSet<String>,
    pub granted_node_ids: BTreeSet<String>,
}

impl ViewerScope {
    pub fn team(bot_id: impl Into<String>) -> Self {
        Self {
            bot_id: bot_id.into(),
            audience: Some(AudienceKind::Team),
            ..Default::default()
        }
    }

    pub fn personal(bot_id: impl Into<String>) -> Self {
        Self {
            bot_id: bot_id.into(),
            audience: Some(AudienceKind::Personal),
            ..Default::default()
        }
    }

    pub fn outside(bot_id: impl Into<String>) -> Self {
        Self {
            bot_id: bot_id.into(),
            audience: Some(AudienceKind::Outside),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone)]
pub struct WakeBuildInput {
    pub event_key: String,
    pub viewer_bot: String,
    pub trigger_node_id: Option<String>,
    pub trigger_text: String,
    pub mission_id: Option<String>,
    pub now_rfc3339: String,
    pub memory_seed_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MapSelectedNode {
    pub id: String,
    pub kind: NodeKind,
    pub summary: String,
    pub status: Option<String>,
    pub owner_bot: Option<String>,
    pub score: f64,
    pub is_bridge: bool,
    pub supersedes_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapSelectedEdge {
    pub src: String,
    pub rel: String,
    pub dst: String,
    pub edge_class: EdgeClass,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MapManifest {
    pub algo_version: String,
    pub seed_ids: Vec<String>,
    pub node_ids: Vec<String>,
    pub edges: Vec<MapSelectedEdge>,
    pub scores: Vec<(String, f64)>,
    pub suppressed_ids: Vec<String>,
    pub unexpanded_counts: Vec<(String, usize)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BuiltMap {
    pub event_key: String,
    pub bot_id: String,
    pub rendered_text: String,
    pub manifest: MapManifest,
    pub nodes: Vec<MapSelectedNode>,
    pub token_estimate: usize,
    pub build_us: u64,
}
