//! Memory and Knowledge load passively (ADR 0051): nothing from them is imported into a turn up
//! front. Right after the user's message, a cheap lexical pass (no model call, no folder rescan)
//! looks for the one most related Memory item and the one most related piece of Knowledge (a
//! Document, else a knowledge-graph fact) in the turn's scope. When either clearly relates, a short hint goes at the tail of the context, just
//! before the user's message (which stays last, so the model answers the user, not the hint),
//! pointing the agent at it so it searches and reads further itself if the request needs it.
use std::{fs, path::Path};

use rushdino_common::text::truncate_chars;
use sqlx::SqlitePool;

use crate::{library::Library, memory::MemoryManager, project_scope::ProjectScope};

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
    pub memory: &'a MemoryManager,
    pub library: &'a Library,
    pub graph: Option<&'a dyn crate::knowledge_graph::KnowledgeGraphAccess>,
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

/// The hint for `message` in `scope`, if Memory or a Library clearly relates to it.
pub(crate) async fn hint(
    sources: &RecallSources<'_>,
    message: &str,
    scope: &ProjectScope,
) -> Option<String> {
    let terms = terms(message);
    if terms.is_empty() {
        return None;
    }
    let search_terms = terms.iter().take(4).cloned().collect::<Vec<_>>().join(" ");
    let mut lines = Vec::new();
    if let Some(line) = memory_line(sources, &terms, scope, &search_terms).await {
        lines.push(line);
    }
    if let Some(line) = knowledge_line(sources, &terms, scope, &search_terms).await {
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

/// The most related Memory item: a distilled record of the scope, else a memory-file line.
async fn memory_line(
    sources: &RecallSources<'_>,
    terms: &[String],
    scope: &ProjectScope,
    search_terms: &str,
) -> Option<String> {
    let scopes: Option<Vec<&str>> = match scope {
        ProjectScope::Project(id) => Some(vec![id.as_str(), "global"]),
        ProjectScope::Main => None,
    };
    let record = crate::dreaming::records::search_memory_in(
        sources.pool,
        scopes.as_deref(),
        &terms.join(" "),
        1,
    )
    .await
    .ok()
    .and_then(|records| records.into_iter().next())
    .filter(|record| {
        relates(
            shared(
                terms,
                &format!("{} {} {}", record.text, record.subject, record.attribute),
            ),
            terms,
        )
    });
    let command = format!("`rushdino memory search \"{search_terms}\"`");
    if let Some(record) = record {
        let layer = if record.scope == "global" {
            "global".to_owned()
        } else {
            let name: Option<String> = sqlx::query_scalar("SELECT name FROM projects WHERE id=?")
                .bind(&record.scope)
                .fetch_optional(sources.pool)
                .await
                .ok()
                .flatten();
            format!("Project {}", name.unwrap_or(record.scope.clone()))
        };
        return Some(format!(
            "- Memory [{layer}]: \"{}\" → {command}",
            excerpt(&record.text)
        ));
    }
    let root = sources.memory.root().to_path_buf();
    let terms_owned = terms.to_vec();
    let (path, line) = tokio::task::spawn_blocking(move || best_file_line(&root, &terms_owned))
        .await
        .ok()??;
    Some(format!(
        "- Memory [global, {path}]: \"{}\" → {command}",
        excerpt(&line)
    ))
}

/// The memory-file line sharing the most terms, if it clearly relates.
fn best_file_line(root: &Path, terms: &[String]) -> Option<(String, String)> {
    let mut files = vec![root.join("MEMORY.md")];
    collect_md(&root.join("memory"), &mut files);
    let mut best: Option<(usize, String, String)> = None;
    for file in files {
        let Ok(content) = fs::read_to_string(&file) else {
            continue;
        };
        let display = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .display()
            .to_string();
        for line in content.lines().filter(|line| !line.trim().is_empty()) {
            let count = shared(terms, line);
            if relates(count, terms) && best.as_ref().is_none_or(|(top, ..)| count > *top) {
                best = Some((count, display.clone(), line.trim().to_owned()));
            }
        }
    }
    best.map(|(_, path, line)| (path, line))
}

fn collect_md(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_md(&path, files);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("md") {
            files.push(path);
        }
    }
}

/// The most related Knowledge of the scope: a Document from the index as it stands, else a
/// knowledge-graph fact.
async fn knowledge_line(
    sources: &RecallSources<'_>,
    terms: &[String],
    scope: &ProjectScope,
    search_terms: &str,
) -> Option<String> {
    let command = format!("`rushdino knowledge search \"{search_terms}\"`");
    let hits = sources
        .library
        .search_indexed(scope, &terms.join(" "), 5)
        .await
        .unwrap_or_default();
    let Some(hit) = hits.into_iter().find(|hit| {
        relates(
            shared(terms, &format!("{} {}", hit.path, hit.snippet)),
            terms,
        )
    }) else {
        return fact_line(sources, terms, scope, &command).await;
    };
    let project = sources
        .library
        .project_name(&hit.project_id)
        .await
        .ok()
        .flatten()
        .unwrap_or_else(|| hit.project_id.clone());
    Some(format!(
        "- Knowledge [Project {project}, document]: {} — \"{}\" → `read` it, or {command}",
        hit.path,
        excerpt(&hit.snippet)
    ))
}

/// The most related knowledge-graph fact the scope sees, if it clearly relates.
async fn fact_line(
    sources: &RecallSources<'_>,
    terms: &[String],
    scope: &ProjectScope,
    command: &str,
) -> Option<String> {
    let graph = sources.graph?;
    let facts = graph
        .facts_as_json(&terms.join(" "), Some(scope), 5)
        .await
        .ok()?;
    let fact = facts["facts"].as_array()?.iter().find_map(|fact| {
        let text = format!(
            "{} {} {}",
            fact["subject"].as_str()?,
            fact["predicate"].as_str()?,
            fact["object"].as_str()?
        );
        relates(shared(terms, &text), terms).then_some(text)
    })?;
    Some(format!(
        "- Knowledge [fact, derived]: \"{}\" → {command}",
        excerpt(&fact)
    ))
}

#[cfg(test)]
#[path = "recall_hint_tests.rs"]
mod tests;
