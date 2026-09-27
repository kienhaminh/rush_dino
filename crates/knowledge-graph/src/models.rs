use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphFact {
    pub id: String,
    pub subject: String,
    pub predicate: String,
    pub object: String,
    pub confidence: f32,
    pub support_count: i64,
    pub last_seen_at: String,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IngestStats {
    pub scanned: u32,
    pub ingested: u32,
    pub skipped: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractedTriple {
    pub subject: String,
    pub predicate: String,
    pub object: String,
    pub subject_type: Option<String>,
    pub object_type: Option<String>,
    pub confidence: Option<f32>,
    pub evidence_snippet: Option<String>,
}

/// Which facts a query may see, by the Projects of their sources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FactScope {
    All,
    Global,
    Project(String),
}

impl FactScope {
    pub(crate) fn binds(&self) -> (bool, Option<&str>) {
        match self {
            Self::All => (true, None),
            Self::Global => (false, None),
            Self::Project(id) => (false, Some(id)),
        }
    }
}
