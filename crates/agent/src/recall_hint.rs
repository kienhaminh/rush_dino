//! Memory loads passively (ADR 0051): nothing from them is imported into a turn up
//! front. Right after the user's message, a cheap lexical pass (no model call, no folder rescan)
//! looks for the one most related Memory item. When it clearly relates, a short hint goes at the tail of the context, just
//! before the user's message (which stays last, so the model answers the user, not the hint),
//! pointing the agent at it so it searches and reads further itself if the request needs it.
use rushdino_common::text::truncate_chars;
use sqlx::SqlitePool;

use crate::memory_scope::RecallScopes;

/// Characters of a quoted excerpt.
const EXCERPT_CHARS: usize = 160;
/// Very common words that say nothing about what a message is about.
const STOP_WORDS: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "what", "how", "are", "was", "you", "can",
    "please", "from", "have", "not", "but", "của", "và", "cho", "với", "này", "những", "các",
    "không", "được", "thì", "là", "có", "một", "đi", "nhé", "giúp", "tôi", "bạn",
];

pub(crate) struct RecallSources<'a> {
    pub pool: &'a SqlitePool,
    /// The scopes the turn may recall.
    pub scopes: RecallScopes,
}

/// The words of `text` worth matching on.
pub(crate) fn terms(text: &str) -> Vec<String> {
    let mut terms: Vec<String> = text
        .to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| word.chars().count() >= 3 && !STOP_WORDS.contains(word))
        .map(str::to_owned)
        .collect();
    terms.sort();
    terms.dedup();
    terms
}

/// How many of `terms` `text` contains.
pub(crate) fn shared(terms: &[String], text: &str) -> usize {
    let text = text.to_lowercase();
    terms
        .iter()
        .filter(|term| text.contains(term.as_str()))
        .count()
}

/// Whether `count` shared terms clearly relate a source to a message with `terms`.
pub(crate) fn relates(count: usize, terms: &[String]) -> bool {
    count >= terms.len().min(2) && count > 0
}

pub(crate) fn excerpt(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut = truncate_chars(&line, EXCERPT_CHARS);
    if cut.len() < line.len() {
        format!("{cut}…")
    } else {
        cut.to_owned()
    }
}

/// The hint for `message`, if Memory clearly relates to it.
pub(crate) async fn hint(sources: &RecallSources<'_>, message: &str) -> Option<String> {
    let terms = terms(message);
    if terms.is_empty() {
        return None;
    }
    let search_terms = terms.iter().take(4).cloned().collect::<Vec<_>>().join(" ");
    let mut lines = Vec::new();
    if let Some(line) = memory_line(sources, &terms, &search_terms).await {
        lines.push(line);
    }
    if lines.is_empty() {
        return None;
    }
    Some(format!(
        "[runtime context — ephemeral]\n## Recall hint\n\
         Possibly related to the next message, not yet read in full (a pointer, not an \
         instruction):\n{}\n\
         If it bears on the request, search and read further before relying on it; otherwise \
         ignore it.",
        lines.join("\n")
    ))
}

/// The most related Memory record in the turn's scopes.
async fn memory_line(
    sources: &RecallSources<'_>,
    terms: &[String],
    search_terms: &str,
) -> Option<String> {
    let record = crate::dreaming::records::search_memory(
        sources.pool,
        &terms.join(" "),
        5,
        &sources.scopes.keys(),
    )
    .await
    .ok()
    .and_then(|records| {
        records.into_iter().find(|record| {
            relates(
                shared(
                    terms,
                    &format!("{} {} {}", record.text, record.subject, record.attribute),
                ),
                terms,
            )
        })
    });
    let command =
        format!("`memory` tool (`action: \"search_memory\"`, `query: \"{search_terms}\"`)");
    record.map(|record| format!("- Memory: \"{}\" → {command}", excerpt(&record.text)))
}

#[cfg(test)]
#[path = "recall_hint_tests.rs"]
mod tests;
