//! BM25 over the visible tools only. Index construction is lazy and scoped to a turn.
use std::collections::{HashMap, HashSet};

use rushdino_providers::types::ToolDefinition;
use serde_json::Value;

use super::tool_catalog;

const LIMIT: usize = 3;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Match {
    Exact,
    Action,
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
            Match::Exact | Match::Action => &self.indices,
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

// Read the projected schema, never the full declaration: worker, coordinator
// and channel turns can have different sets of actions on the same tool.
fn actions(tool: &ToolDefinition) -> impl Iterator<Item = &str> {
    let action = &tool.parameters["properties"]["action"];
    action["enum"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(
            action["oneOf"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|option| {
                    option
                        .get("const")
                        .into_iter()
                        .chain(option["enum"].as_array().into_iter().flatten())
                }),
        )
        .filter_map(Value::as_str)
}

// Only index the projected call contract. Never traverse defaults, examples or $refs.
fn schema_terms(schema: &Value, words: &mut Vec<String>, budget: &mut usize) {
    if *budget == 0 {
        return;
    }
    *budget -= 1;
    let add = |s: &str, words: &mut Vec<String>, budget: &mut usize| {
        let text = &s[..s.floor_char_boundary((*budget).min(s.len()))];
        *budget -= text.len();
        words.extend(terms(text));
    };
    for key in ["description", "const"] {
        if let Some(text) = schema[key].as_str() {
            add(text, words, budget);
        }
    }
    if let Some(values) = schema["enum"].as_array() {
        for value in values.iter().take(128).filter_map(Value::as_str) {
            add(value, words, budget);
        }
    }
    if let Some(properties) = schema["properties"].as_object() {
        for (key, child) in properties {
            if *budget == 0 {
                break;
            }
            add(key, words, budget);
            schema_terms(child, words, budget);
        }
    }
    for key in ["oneOf", "anyOf", "allOf"] {
        if let Some(options) = schema[key].as_array() {
            for child in options {
                if *budget == 0 {
                    break;
                }
                schema_terms(child, words, budget);
            }
        }
    }
    if let Some(items) = schema.get("items") {
        schema_terms(items, words, budget);
    }
}

struct Document {
    purpose: HashSet<String>,
    freq: HashMap<String, usize>,
    length: usize,
}

pub(super) struct Index {
    docs: Vec<Document>,
    action_ids: HashMap<String, Vec<usize>>,
    df: HashMap<String, usize>,
    average: f64,
}

impl Index {
    pub fn new(catalog: &[ToolDefinition]) -> Self {
        let mut action_ids: HashMap<String, Vec<usize>> = HashMap::new();
        let mut df = HashMap::new();
        let mut docs = Vec::new();
        let mut total = 0;
        for (i, tool) in catalog.iter().enumerate() {
            let mut words = terms(&tool.name);
            if tool_catalog::lookup(&tool.name).is_some() {
                for action in actions(tool) {
                    action_ids
                        .entry(format!("{}.{action}", tool.name).to_lowercase())
                        .or_default()
                        .push(i);
                    if action.contains('_') {
                        action_ids.entry(action.to_lowercase()).or_default().push(i);
                    }
                }
            }
            let description = tool.description.chars().take(2048).collect::<String>();
            // Prefer the advertised capability over incidental mentions in argument guidance.
            let mut purpose: HashSet<_> = words.iter().cloned().collect();
            purpose.extend(terms(super::purpose(&description)));
            words.extend(terms(&description));
            let mut budget = 8192;
            schema_terms(&tool.parameters, &mut words, &mut budget);
            let length = words.len();
            total += length;
            let mut freq = HashMap::new();
            for word in words {
                *freq.entry(word).or_default() += 1;
            }
            for word in freq.keys() {
                *df.entry(word.clone()).or_default() += 1;
            }
            docs.push(Document {
                purpose,
                freq,
                length,
            });
        }
        Self {
            docs,
            action_ids,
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
        let lower = query.to_lowercase();
        if let Some(group) = query.strip_suffix("__*") {
            let members: Vec<_> = catalog
                .iter()
                .enumerate()
                .filter_map(|(index, tool)| {
                    let (prefix, _) = tool.name.split_once("__")?;
                    prefix.eq_ignore_ascii_case(group).then_some(index)
                })
                .take(LIMIT)
                .collect();
            return Ranking::new(
                if members.is_empty() {
                    Match::Miss
                } else {
                    Match::Candidates
                },
                members,
            );
        }
        if let Some(indices) = self.action_ids.get(&lower) {
            return Ranking::new(
                if indices.len() == 1 {
                    Match::Action
                } else {
                    Match::Candidates
                },
                indices.iter().copied().take(LIMIT).collect(),
            );
        }
        let mut named = Vec::new();
        let mut names_only = true;
        for token in query.split(|c: char| c.is_whitespace() || matches!(c, ',' | '+' | ';')) {
            if token.is_empty() || matches!(token, "and" | "or") {
                continue;
            }
            let qualified = || {
                if !token.contains('.') {
                    return None;
                }
                let indices = self.action_ids.get(&token.to_lowercase())?;
                match indices.as_slice() {
                    [index] => Some(*index),
                    _ => None,
                }
            };
            if let Some(i) = exact(token).or_else(qualified) {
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
        // Unlisted connector and qualified IDs must never resolve to a different tool.
        if (names_only && query.contains("__"))
            || tool_catalog::lookup(&lower).is_some()
            || (query.contains('.') && !query.contains(char::is_whitespace))
        {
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
        const B: f64 = 0.25;
        for (i, doc) in self.docs.iter().enumerate() {
            let norm = K1 * (1. - B + B * doc.length as f64 / self.average);
            let mut score = 0.;
            let mut hits = 0;
            for (term, idf) in &weights {
                if let Some(&count) = doc.freq.get(term) {
                    let tf = count as f64;
                    let weight = if doc.purpose.contains(term) { 3.0 } else { 1.0 };
                    score += weight * idf * tf * (K1 + 1.) / (tf + norm);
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
        let kind = if !names_only && hits >= 2 && best >= 1.6 * second {
            Match::Confident
        } else {
            Match::Candidates
        };
        Ranking::new(kind, scores.into_iter().take(LIMIT).map(|s| s.0).collect())
    }
}
