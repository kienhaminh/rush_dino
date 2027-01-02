//! Brain page rules: installed skills (`GET /api/skills`), filtering, and view state.

use serde::{Deserialize, Serialize};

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
pub struct SkillsResponse {
    pub items: Vec<SkillRecord>,
}

use crate::models::Load;

/// Everything the Brain page shows, held on `AppState` so it outlives the view.
#[derive(Debug, Clone, Default)]
pub struct BrainData {
    pub skills: Load<Vec<SkillRecord>>,
    /// Bumped by each load; an answer from an older load is dropped.
    generation: u64,
}

impl BrainData {
    pub fn needs_load(&self) -> bool {
        matches!(self.skills, Load::Idle)
    }

    /// Starts a load and returns its generation.
    pub fn begin_load(&mut self) -> u64 {
        self.generation += 1;
        self.skills.mark_loading();
        self.generation
    }

    pub fn is_current(&self, generation: u64) -> bool {
        self.generation == generation
    }
}

/// Whether every word of `query` is in `haystack` (already lowercase).
fn matches_words(query: &str, haystack: &str) -> bool {
    query
        .split_whitespace()
        .all(|word| haystack.contains(&word.to_lowercase()))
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

#[cfg(test)]
#[path = "brain_tests.rs"]
mod tests;
