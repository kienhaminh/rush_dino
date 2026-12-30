//! Rank short catalog records. Only enabled, readable skills contribute document
//! frequencies. Repeating terms in tags or a query cannot inflate their weight.
use super::{AppError, Result, MAX_SEARCH_QUERY_CHARS};
use rust_stemmers::{Algorithm, Stemmer};
use std::{collections::BTreeMap, sync::LazyLock};

static ENGLISH: LazyLock<Stemmer> = LazyLock::new(|| Stemmer::create(Algorithm::English));

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !ch.is_alphanumeric())
        .filter(|s| !s.is_empty())
}

fn stem(word: &str) -> std::borrow::Cow<'_, str> {
    if word.is_ascii() && word.len() > 3 && word.bytes().all(|b| b.is_ascii_alphabetic()) {
        ENGLISH.stem(word)
    } else {
        word.into()
    }
}

pub(crate) struct SkillQuery {
    normalized: String,
    terms: BTreeMap<String, usize>,
    phrase: Vec<String>,
}

impl SkillQuery {
    pub(crate) fn parse(query: &str) -> Result<Self> {
        let normalized = query.trim().to_lowercase();
        if normalized.is_empty() {
            return Err(AppError::Validation(
                "query must be a nonempty string".into(),
            ));
        }
        if normalized.chars().count() > MAX_SEARCH_QUERY_CHARS {
            return Err(AppError::Validation(format!(
                "query must be at most {MAX_SEARCH_QUERY_CHARS} characters"
            )));
        }
        let mut terms = BTreeMap::new();
        let mut phrase = vec![];
        // Function words should not reward long English descriptions. Preserve
        // literal identifiers and single-term queries in any language.
        let functional = |word: &str| {
            matches!(
                word,
                "a" | "an"
                    | "the"
                    | "to"
                    | "of"
                    | "and"
                    | "for"
                    | "in"
                    | "on"
                    | "with"
                    | "from"
                    | "my"
                    | "this"
                    | "is"
                    | "or"
            )
        };
        let has_content = tokens(&normalized).any(|word| !functional(word));
        for word in tokens(&normalized) {
            if has_content && functional(word) {
                continue;
            }
            let key = stem(word).into_owned();
            let index = terms.len();
            if let std::collections::btree_map::Entry::Vacant(slot) = terms.entry(key) {
                slot.insert(index);
                phrase.push(word.to_owned());
            }
        }
        if terms.is_empty() {
            return Err(AppError::Validation(
                "query must contain at least one letter or digit".into(),
            ));
        }
        Ok(Self {
            normalized,
            terms,
            phrase,
        })
    }

    pub(crate) fn ranker<T>(&self) -> Ranker<'_, T> {
        Ranker {
            query: self,
            counts: vec![0; self.terms.len()],
            size: 0,
            rows: Vec::new(),
        }
    }
}
struct Row<T> {
    name: String,
    exact: bool,
    phrase: bool,
    hits: Vec<u8>,
    value: T,
}
pub(crate) struct Ranker<'a, T> {
    query: &'a SkillQuery,
    counts: Vec<usize>,
    size: usize,
    rows: Vec<Row<T>>,
}
impl<T> Ranker<'_, T> {
    pub(crate) fn add(&mut self, name: &str, description: &str, tags: Option<&str>, value: T) {
        self.size += 1;
        let mut hits = vec![0; self.counts.len()];
        let mut phrase = false;
        for (field, weight) in [(name, 3), (description, 2), (tags.unwrap_or_default(), 2)] {
            let lower = field.to_lowercase();
            let mut sequence = 0;
            for word in tokens(&lower) {
                let Some(&i) = self.query.terms.get(stem(word).as_ref()) else {
                    sequence = 0;
                    continue;
                };
                let exact = word == self.query.phrase[i];
                hits[i] = hits[i].max(weight + u8::from(exact));
                sequence = if sequence == i {
                    sequence + 1
                } else {
                    usize::from(i == 0)
                };
                phrase |= sequence > 1 && sequence == hits.len();
            }
        }
        if hits.iter().all(|&n| n == 0) {
            return;
        }
        for (count, weight) in self.counts.iter_mut().zip(&hits) {
            *count += usize::from(*weight > 0);
        }
        self.rows.push(Row {
            name: name.to_owned(),
            exact: name.eq_ignore_ascii_case(&self.query.normalized),
            phrase,
            hits,
            value,
        });
    }

    pub(crate) fn finish(self, limit: usize) -> Vec<T> {
        // BM25 inverse document frequency with saturated field weights. Short
        // summaries are deliberately not penalized for additional languages.
        let idf: Vec<_> = self
            .counts
            .iter()
            .map(|&df| ((self.size as f64 + 1.) / (df as f64 + 0.5)).ln())
            .collect();
        let mut scored: Vec<_> = self
            .rows
            .into_iter()
            .map(|row| {
                let score: f64 = row
                    .hits
                    .iter()
                    .zip(&idf)
                    .map(|(&w, f)| {
                        let weight = f64::from(w);
                        f * weight / (weight + 2.)
                    })
                    .sum();
                let covered = row.hits.iter().filter(|&&n| n > 0).count();
                (
                    row.exact,
                    covered,
                    score * if row.phrase { 1.25 } else { 1. },
                    row.name,
                    row.value,
                )
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| b.2.total_cmp(&a.2))
                .then_with(|| a.3.cmp(&b.3))
        });
        scored.into_iter().take(limit).map(|r| r.4).collect()
    }
}
