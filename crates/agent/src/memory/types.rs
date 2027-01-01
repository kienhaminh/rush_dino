//! Data model and prompt formatting helpers for long-term memory.
use std::{fmt, str::FromStr};

use chrono::{DateTime, Utc};
use rushdino_common::{AppError, Result};
use serde::{Deserialize, Serialize};

use crate::constants::{MEMORY_DEFAULT_AUTHOR, MEMORY_DEFAULT_SEARCH_LIMIT, MEMORY_SHARED_OWNER};

/// Two-tier lifecycle separating raw observations from distilled rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryTier {
    Episode,
    Rule,
}

impl MemoryTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Episode => "episode",
            Self::Rule => "rule",
        }
    }
}

impl fmt::Display for MemoryTier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MemoryTier {
    type Err = AppError;

    fn from_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "episode" => Ok(Self::Episode),
            "rule" => Ok(Self::Rule),
            other => Err(AppError::Validation(format!(
                "unknown memory tier '{other}' (expected 'episode' or 'rule')"
            ))),
        }
    }
}

/// Semantic category of a memory record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryKind {
    Profile,
    Fact,
    Strategy,
}

impl MemoryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Profile => "profile",
            Self::Fact => "fact",
            Self::Strategy => "strategy",
        }
    }
}

impl fmt::Display for MemoryKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for MemoryKind {
    type Err = AppError;

    fn from_str(raw: &str) -> Result<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "profile" => Ok(Self::Profile),
            "fact" => Ok(Self::Fact),
            "strategy" => Ok(Self::Strategy),
            other => Err(AppError::Validation(format!(
                "unknown memory kind '{other}' (expected 'profile', 'fact', or 'strategy')"
            ))),
        }
    }
}

/// One persisted memory record in the shared `memories` table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemoryItem {
    pub id: String,
    pub owner: String,
    pub author: String,
    pub tier: MemoryTier,
    pub kind: MemoryKind,
    pub title: String,
    pub content: String,
    pub session_id: Option<String>,
    pub source_seq: Option<i64>,
    pub evidence_count: i64,
    pub use_count: i64,
    pub last_used_at: Option<DateTime<Utc>>,
    pub superseded_by: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Input payload for creating a new memory record.
#[derive(Debug, Clone)]
pub struct NewMemory {
    pub owner: String,
    pub author: String,
    pub tier: MemoryTier,
    pub kind: MemoryKind,
    pub title: String,
    pub content: String,
    pub session_id: Option<String>,
    pub source_seq: Option<i64>,
    pub evidence_count: i64,
}

impl NewMemory {
    pub fn episode(kind: MemoryKind, title: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            owner: MEMORY_SHARED_OWNER.to_owned(),
            author: MEMORY_DEFAULT_AUTHOR.to_owned(),
            tier: MemoryTier::Episode,
            kind,
            title: title.into(),
            content: content.into(),
            session_id: None,
            source_seq: None,
            evidence_count: 1,
        }
    }

    pub fn rule(kind: MemoryKind, title: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            tier: MemoryTier::Rule,
            ..Self::episode(kind, title, content)
        }
    }

    pub fn with_owner(mut self, owner: impl Into<String>) -> Self {
        self.owner = owner.into();
        self
    }

    pub fn with_author(mut self, author: impl Into<String>) -> Self {
        self.author = author.into();
        self
    }

    pub fn with_session_id(mut self, session_id: impl Into<String>) -> Self {
        let trimmed = session_id.into().trim().to_owned();
        self.session_id = (!trimmed.is_empty()).then_some(trimmed);
        self
    }

    pub fn with_source_seq(mut self, seq: i64) -> Self {
        self.source_seq = Some(seq);
        self
    }

    pub fn with_evidence(mut self, count: i64) -> Self {
        self.evidence_count = count.max(1);
        self
    }
}

/// Patch payload for updating an existing active memory record.
#[derive(Debug, Clone)]
pub struct MemoryUpdate {
    pub author: String,
    pub title: Option<String>,
    pub content: Option<String>,
    pub kind: Option<MemoryKind>,
    pub tier: Option<MemoryTier>,
    pub owner: Option<String>,
    pub bump_evidence: bool,
}

/// Search parameters for querying active memories.
#[derive(Debug, Clone)]
pub struct MemoryQuery {
    pub query: Option<String>,
    pub owner: Option<String>,
    pub tier: Option<MemoryTier>,
    pub kind: Option<MemoryKind>,
    pub limit: usize,
}

impl Default for MemoryQuery {
    fn default() -> Self {
        Self {
            query: None,
            owner: None,
            tier: None,
            kind: None,
            limit: MEMORY_DEFAULT_SEARCH_LIMIT,
        }
    }
}

impl MemoryQuery {
    pub fn with_query(mut self, query: impl Into<String>) -> Self {
        self.query = Some(query.into());
        self
    }

    pub fn with_owner(mut self, owner: impl Into<String>) -> Self {
        self.owner = Some(owner.into());
        self
    }

    pub fn with_tier(mut self, tier: MemoryTier) -> Self {
        self.tier = Some(tier);
        self
    }

    pub fn with_kind(mut self, kind: MemoryKind) -> Self {
        self.kind = Some(kind);
        self
    }

    pub fn with_limit(mut self, limit: usize) -> Self {
        self.limit = limit;
        self
    }
}

/// Counts of memories archived during a stale-decay pruning pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneReport {
    pub episodes_pruned: usize,
    pub rules_pruned: usize,
}

/// Formats active rules into a compact `[Long-term memory]` block injected after `Role::System`.
pub fn format_memory_block(items: &[MemoryItem]) -> Option<String> {
    if items.is_empty() {
        return None;
    }
    let mut out = String::from("[Long-term memory]\n");
    for item in items {
        out.push_str(&format!(
            "- [{}] ({} · by {}) {}: {}\n",
            item.id, item.kind, item.author, item.title, item.content
        ));
    }
    if out.ends_with('\n') {
        out.pop();
    }
    Some(out)
}
