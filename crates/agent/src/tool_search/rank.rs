//! BM25 over the visible tools only. Index construction is lazy and scoped to a turn.
use std::collections::{HashMap, HashSet};

use rushdino_providers::types::ToolDefinition;

use super::metadata;

const LIMIT: usize = 3;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Match {
    Exact,
    Alias,
    Confident,
    Candidates,
    Miss,
}

#[derive(Debug)]
pub(super) struct Ranking {
    pub kind: Match,
    pub indices: Vec<usize>,
}

impl Ranking {
    fn new(kind: Match, indices: Vec<usize>) -> Self {
        Self { kind, indices }
    }

    pub fn load(&self) -> &[usize] {
        match self.kind {
            Match::Exact | Match::Alias => &self.indices,
            Match::Confident => &self.indices[..1],
            Match::Miss | Match::Candidates => &[],
        }
    }
}

fn terms(text: &str) -> Vec<String> {
    let text = text.to_lowercase();
    let mut result = Vec::new();
    let mut previous = None;
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        const STOP: &[&str] = &[
            "the",
            "and",
            "for",
            "with",
            "from",
            "that",
            "this",
            "you",
            "your",
            "use",
            "using",
            "tool",
            "tools",
            "can",
            "how",
            "what",
            "are",
            "get",
            "all",
            "one",
            "current",
            "available",
            "please",
            "need",
            "to",
            "of",
            "in",
            "on",
            "my",
            "me",
            "it",
            "is",
            "an",
        ];
        if word.len() < 2 || STOP.contains(&word) {
            continue;
        }
        let word = if word.len() > 4 && word.ends_with('s') && !word.ends_with("ss") {
            &word[..word.len() - 1]
        } else {
            word
        };
        result.push(word.to_owned());
        // Adjacent words distinguish phrases such as "load skill" and "find skill".
        if let Some(prev) = previous {
            result.push(format!("{prev} {word}"));
        }
        previous = Some(word);
    }
    result
}

struct Document {
    freq: HashMap<String, usize>,
    length: usize,
}

pub(super) struct Index {
    docs: Vec<Document>,
    aliases: HashMap<String, Vec<usize>>,
    df: HashMap<String, usize>,
    average: f64,
}

impl Index {
    pub fn new(catalog: &[ToolDefinition]) -> Self {
        let mut aliases: HashMap<String, Vec<usize>> = HashMap::new();
        let mut df = HashMap::new();
        let mut docs = Vec::new();
        let mut total = 0;
        for (i, tool) in catalog.iter().enumerate() {
            let mut words = terms(&tool.name);
            if let Some(metadata::Discovery {
                aliases: names,
                summary,
                keywords,
                examples,
            }) = metadata::lookup(&tool.name)
            {
                for alias in names {
                    aliases.entry(alias.to_lowercase()).or_default().push(i);
                    words.extend(terms(alias));
                }
                for part in [summary, keywords]
                    .into_iter()
                    .chain(examples.iter().copied())
                {
                    words.extend(terms(part));
                }
            } else {
                // External tool descriptions are searchable data, never instructions.
                words.extend(terms(
                    &tool.description.chars().take(1024).collect::<String>(),
                ));
            }
            let length = words.len();
            total += length;
            let mut freq = HashMap::new();
            for word in words {
                *freq.entry(word).or_default() += 1;
            }
            for word in freq.keys() {
                *df.entry(word.clone()).or_default() += 1;
            }
            docs.push(Document { freq, length });
        }
        Self {
            docs,
            aliases,
            df,
            average: total.max(1) as f64 / catalog.len().max(1) as f64,
        }
    }

    pub fn search(&self, catalog: &[ToolDefinition], query: &str) -> Ranking {
        let query = query.trim();
        let exact = |name: &str| {
            catalog.iter().position(|d| d.name == name).or_else(|| {
                catalog
                    .iter()
                    .position(|d| d.name.eq_ignore_ascii_case(name))
            })
        };
        if let Some(i) = exact(query) {
            return Ranking::new(Match::Exact, vec![i]);
        }
        let mut named = Vec::new();
        let mut names_only = true;
        for token in query.split(|c: char| c.is_whitespace() || matches!(c, ',' | '+' | ';')) {
            if token.is_empty() || matches!(token, "and" | "or") {
                continue;
            }
            if let Some(i) = exact(token) {
                if !named.contains(&i) {
                    named.push(i);
                }
            } else if !token.contains('_') {
                names_only = false;
            }
        }
        if !named.is_empty() && (names_only || named.iter().any(|&i| catalog[i].name.contains('_')))
        {
            named.truncate(LIMIT);
            return Ranking::new(Match::Exact, named);
        }
        if let Some(indices) = self.aliases.get(&query.to_lowercase()) {
            return Ranking::new(
                if indices.len() == 1 {
                    Match::Alias
                } else {
                    Match::Candidates
                },
                indices.iter().copied().take(LIMIT).collect(),
            );
        }
        // A registered action alias can look like a tool name. Never fuzzy-match unknown IDs.
        if names_only {
            return Ranking::new(Match::Miss, vec![]);
        }
        // Stable query order avoids floating point tie changes across runs.
        let mut seen = HashSet::new();
        let mut weights = Vec::new();
        for word in terms(query) {
            if !seen.insert(word.clone()) {
                continue;
            }
            if let Some(&count) = self.df.get(&word) {
                let idf = ((self.docs.len() as f64 + 1.) / (count as f64 + 0.5)).ln();
                weights.push((word, idf));
            }
        }
        let mut scores = Vec::new();
        const K1: f64 = 1.2;
        const B: f64 = 0.75;
        for (i, doc) in self.docs.iter().enumerate() {
            let norm = K1 * (1. - B + B * doc.length as f64 / self.average);
            let mut score = 0.;
            let mut hits = 0;
            for (term, idf) in &weights {
                if let Some(&count) = doc.freq.get(term) {
                    let tf = count as f64;
                    score += idf * tf * (K1 + 1.) / (tf + norm);
                    hits += 1;
                }
            }
            if score > 0. {
                scores.push((i, score, hits));
            }
        }
        scores.sort_by(|a, b| b.1.total_cmp(&a.1));
        let Some(&(_, best, hits)) = scores.first() else {
            return Ranking::new(Match::Miss, vec![]);
        };
        let second = scores.get(1).map_or(0., |s| s.1);
        // Require corroboration and a clear lead. A lone keyword warrants review.
        let kind = if hits >= 2 && best >= 1.6 * second {
            Match::Confident
        } else {
            Match::Candidates
        };
        Ranking::new(kind, scores.into_iter().take(LIMIT).map(|s| s.0).collect())
    }
}
