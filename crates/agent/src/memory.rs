use std::{collections::HashSet, fs, path::PathBuf};

use rushdino_common::jev::JevClient;
use rushdino_common::Result;
use walkdir::WalkDir;

#[derive(Clone)]
pub struct MemoryManager {
    root: PathBuf,
}

#[derive(Debug, Clone)]
pub struct MemorySnippet {
    pub path: String,
    pub line: usize,
    pub content: String,
    pub relevance: f64,
}

impl MemoryManager {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn root(&self) -> &PathBuf {
        &self.root
    }

    pub async fn select_relevant(
        &self,
        jev: &JevClient,
        query: &str,
        limit: usize,
    ) -> Result<Vec<MemorySnippet>> {
        let mut paths = vec![self.root.join("MEMORY.md")];
        let mut notes: Vec<_> = WalkDir::new(self.root.join("memory"))
            .into_iter()
            .flatten()
            .filter(|entry| entry.file_type().is_file())
            .map(|entry| entry.into_path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("md"))
            .collect();
        notes.sort_by(|left, right| right.cmp(left));
        paths.extend(notes);

        let mut snippets = Vec::new();
        for path in paths {
            let Ok(contents) = fs::read_to_string(&path) else {
                continue;
            };
            let relative = path.strip_prefix(&self.root).unwrap_or(&path);
            let mut line = 1;
            for paragraph in contents.split("\n\n") {
                let trimmed = paragraph.trim();
                if !trimmed.is_empty() {
                    let chars: Vec<char> = trimmed.chars().collect();
                    let mut chunk_line = line;
                    for chunk in chars.chunks(800) {
                        let content: String = chunk.iter().collect();
                        snippets.push(MemorySnippet {
                            path: relative.display().to_string(),
                            line: chunk_line,
                            content: content.clone(),
                            relevance: 0.0,
                        });
                        chunk_line += content.matches('\n').count();
                    }
                }
                line += paragraph.matches('\n').count() + 2;
            }
        }
        if snippets.is_empty() {
            return Ok(Vec::new());
        }

        let terms = query_terms(query);
        let lexical_scores: Vec<usize> = snippets
            .iter()
            .map(|snippet| {
                let content = snippet.content.to_lowercase();
                terms
                    .iter()
                    .filter(|term| content.contains(term.as_str()))
                    .count()
            })
            .collect();
        let mut lexical_indices: Vec<usize> = (0..snippets.len())
            .filter(|index| lexical_scores[*index] > 0)
            .collect();
        lexical_indices.sort_by(|left, right| {
            lexical_scores[*right]
                .cmp(&lexical_scores[*left])
                .then_with(|| left.cmp(right))
        });

        let mut selected_indices = Vec::new();
        let mut seen = HashSet::new();
        for index in lexical_indices.into_iter().take(32) {
            if seen.insert(index) {
                selected_indices.push(index);
            }
        }
        for index in (0..snippets.len())
            .filter(|index| snippets[*index].path == "MEMORY.md")
            .take(16)
        {
            if seen.insert(index) {
                selected_indices.push(index);
            }
        }
        for index in (0..snippets.len())
            .filter(|index| snippets[*index].path != "MEMORY.md")
            .take(16)
        {
            if seen.insert(index) {
                selected_indices.push(index);
            }
        }
        let mut snippets: Vec<_> = selected_indices
            .into_iter()
            .map(|index| snippets[index].clone())
            .collect();
        let candidates: Vec<String> = snippets.iter().map(|item| item.content.clone()).collect();
        let scores = jev.rank(query, &candidates).await?;
        for (snippet, score) in snippets.iter_mut().zip(scores) {
            snippet.relevance = score;
        }
        snippets.retain(|snippet| snippet.relevance >= 0.5);
        snippets.sort_by(|left, right| right.relevance.total_cmp(&left.relevance));
        snippets.truncate(limit);
        Ok(snippets)
    }
}

/// The lowercase words of a recall query that are long enough to match on, in query order.
pub(crate) fn query_terms(query: &str) -> Vec<String> {
    query
        .to_lowercase()
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|term| term.chars().count() >= 3)
        .map(str::to_owned)
        .collect()
}
