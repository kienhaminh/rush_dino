//! The second check of a generated document: Claude scores it on a rubric
//! against its sources, a checklist and a reference version, three times,
//! keeping the median of each criterion.
//!
//! The judge calls Anthropic's Messages API directly with the source home's
//! "Claude API Key" profile (`RUSHDINO_EVAL_JUDGE_PROFILE`), on
//! `claude-sonnet-5-5` unless `RUSHDINO_EVAL_JUDGE_MODEL` names another.

use std::path::Path;

use rushdino_common::{
    config::{AuthMethod, Provider},
    AppConfig, CredentialsConfig,
};
use serde_json::{json, Value};

use crate::{
    claims::Sources,
    harness::{Eval, Outcome, Turn},
};

/// Rubric criteria, in report order.
pub const CRITERIA: &[&str] = &[
    "accuracy",
    "completeness",
    "structure",
    "audience",
    "concision",
    "language",
];

const DEFAULT_PROFILE: &str = "Claude API Key";
const DEFAULT_MODEL: &str = "claude-sonnet-5-5";
const RUNS: usize = 3;
/// Sources beyond this many characters (about 30k tokens) are cut.
const MAX_SOURCES: usize = 120_000;

pub struct Judge {
    key: String,
    model: String,
    base_url: String,
    client: reqwest::Client,
}

/// What the judge reads besides the document.
pub struct Brief<'a> {
    /// The user's request, as the agent received it.
    pub request: &'a str,
    /// The source material, each entry a name and its text.
    pub sources: Vec<(String, String)>,
    /// Items the document must cover.
    pub checklist: &'a [&'a str],
    /// A good version of the document, written for these sources.
    pub reference: &'a str,
    /// Whether the document should be in Vietnamese, which the language criterion scores.
    pub vietnamese: bool,
    /// Who reads the document, such as "a new backend developer".
    pub reader: &'a str,
}

/// One document's median scores.
#[derive(Debug, PartialEq)]
pub struct Verdict {
    pub scores: Vec<(&'static str, f64)>,
    pub checklist: f64,
    pub missing: Vec<String>,
    pub unstable: bool,
    pub note: String,
}

impl Judge {
    /// The judge for `source`'s Claude profile, or `None` when it has no key.
    pub fn from_source(source: &Path) -> Option<Self> {
        let config = AppConfig::load_from_path(&source.join("config.toml")).ok()?;
        let credentials =
            CredentialsConfig::load_from_path(&source.join("credentials.toml")).ok()?;
        let wanted = std::env::var("RUSHDINO_EVAL_JUDGE_PROFILE")
            .unwrap_or_else(|_| DEFAULT_PROFILE.to_owned());
        let profile = config.profiles.iter().find(|p| {
            (p.id == wanted || p.name == wanted)
                && p.provider_kind == Provider::Anthropic
                && p.auth_method == AuthMethod::ApiKey
        })?;
        let key = credentials
            .profiles
            .get(&profile.id)
            .and_then(|s| s.api_key.clone())
            .filter(|k| !k.trim().is_empty())?;
        Some(Self {
            key,
            model: std::env::var("RUSHDINO_EVAL_JUDGE_MODEL")
                .unwrap_or_else(|_| DEFAULT_MODEL.to_owned()),
            base_url: profile
                .base_url
                .clone()
                .unwrap_or_else(|| "https://api.anthropic.com".to_owned()),
            client: reqwest::Client::new(),
        })
    }

    pub fn key(&self) -> String {
        self.key.clone()
    }

    /// Scores `document` three times; an `Err` is a judge failure (network,
    /// rate limit, unreadable reply), which the report counts as infrastructure.
    pub async fn score(&self, brief: &Brief<'_>, document: &str) -> Result<Verdict, String> {
        let prompt = prompt(brief, document);
        let mut runs = Vec::new();
        for _ in 0..RUNS {
            runs.push(self.once(&prompt).await?);
        }
        Ok(verdict(&runs, brief.checklist.len(), brief.vietnamese))
    }

    async fn once(&self, prompt: &str) -> Result<Value, String> {
        let criterion = json!({
            "type": "object",
            "properties": {
                "score": {"type": "integer", "enum": [1, 2, 3, 4, 5]},
                "evidence": {"type": "string"}
            },
            "required": ["score", "evidence"],
            "additionalProperties": false
        });
        let properties: serde_json::Map<String, Value> = CRITERIA
            .iter()
            .map(|c| (c.to_string(), criterion.clone()))
            .chain([
                (
                    "missing".to_string(),
                    json!({"type": "array", "items": {"type": "string"}}),
                ),
                ("note".to_string(), json!({"type": "string"})),
            ])
            .collect();
        let body = json!({
            "model": self.model,
            "max_tokens": 4096,
            "tools": [{
                "name": "score",
                "strict": true,
                "description": "Record the rubric scores for the document.",
                "input_schema": {
                    "type": "object",
                    "properties": properties,
                    "required": properties.keys().collect::<Vec<_>>(),
                    "additionalProperties": false
                }
            }],
            // Current models refuse a forced tool choice, so the system
            // prompt asks for the call, `strict` holds it to the schema, and
            // a reply without scores is an error.
            "tool_choice": {"type": "auto"},
            "system": "Answer only by calling the score tool once.",
            "messages": [{"role": "user", "content": prompt}]
        });
        let response = self
            .client
            .post(format!(
                "{}/v1/messages",
                self.base_url.trim_end_matches('/')
            ))
            .header("x-api-key", &self.key)
            .header("anthropic-version", "2023-06-01")
            .json(&body)
            .timeout(std::time::Duration::from_secs(180))
            .send()
            .await
            .map_err(|e| format!("judge request failed: {}", e.without_url()))?;
        let status = response.status();
        let reply: Value = response
            .json()
            .await
            .map_err(|e| format!("judge reply unreadable: {}", e.without_url()))?;
        if !status.is_success() {
            return Err(format!(
                "judge returned {status}: {}",
                reply["error"]["message"]
            ));
        }
        let scores = reply["content"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|block| block["type"] == "tool_use")
            .map(|block| block["input"].clone())
            .unwrap_or_default();
        match CRITERIA
            .iter()
            .find(|c| scores[**c]["score"].as_f64().is_none())
        {
            None => Ok(scores),
            Some(c) => Err(format!(
                "judge reply has no {c} score (stop {}): {}",
                reply["stop_reason"],
                truncate(&reply["content"].to_string(), 400)
            )),
        }
    }
}

fn prompt(brief: &Brief<'_>, document: &str) -> String {
    let mut sources = String::new();
    for (name, text) in &brief.sources {
        if sources.len() >= MAX_SOURCES {
            break;
        }
        sources.push_str(&format!("<source name=\"{name}\">\n{text}\n</source>\n"));
    }
    sources.truncate(MAX_SOURCES);
    let checklist = brief
        .checklist
        .iter()
        .map(|item| format!("- {item}"))
        .collect::<Vec<_>>()
        .join("\n");
    let language = if brief.vietnamese {
        "Natural Vietnamese with correct spelling and diacritics."
    } else {
        "The document is not meant to be Vietnamese; score 5."
    };
    format!(
        "You grade a document an assistant wrote for a user. Score each criterion 1 (bad) to 5 \
         (excellent), quoting the document as evidence. Judge only against the sources: a claim \
         the sources do not support lowers accuracy even if it sounds plausible. The reference is \
         one good answer, not the only one.\n\n\
         Criteria:\n\
         - accuracy: faithful to the sources, no wrong inference.\n\
         - completeness: covers the checklist; list every uncovered item in `missing`, worded as in the checklist.\n\
         - structure: a reader finds information quickly.\n\
         - audience: tone and detail suit {reader}.\n\
         - concision: no repetition or padding.\n\
         - language: {language}\n\
         Put one sentence on the document's main strength or flaw in `note`.\n\n\
         <request>\n{request}\n</request>\n\n<sources>\n{sources}</sources>\n\n\
         <checklist>\n{checklist}\n</checklist>\n\n<reference>\n{reference}\n</reference>\n\n\
         <document>\n{document}\n</document>",
        reader = brief.reader,
        request = brief.request,
        reference = brief.reference,
    )
}

/// The median of each criterion over the judge's runs, and whether any
/// criterion's runs spread by more than two points.
fn verdict(runs: &[Value], checklist: usize, vietnamese: bool) -> Verdict {
    let mut unstable = false;
    let scores = CRITERIA
        .iter()
        .filter(|c| vietnamese || **c != "language")
        .map(|c| {
            let mut values: Vec<f64> = runs.iter().filter_map(|r| r[c]["score"].as_f64()).collect();
            values.sort_by(f64::total_cmp);
            if let (Some(low), Some(high)) = (values.first(), values.last()) {
                unstable |= high - low > 2.0;
            }
            (*c, median(&values))
        })
        .collect();
    let mut misses: Vec<Vec<String>> = runs
        .iter()
        .map(|r| {
            r["missing"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|m| m.as_str().map(str::to_owned))
                .collect()
        })
        .collect();
    misses.sort_by_key(Vec::len);
    let missing = misses.get(misses.len() / 2).cloned().unwrap_or_default();
    let note = runs
        .get(runs.len() / 2)
        .and_then(|r| r["note"].as_str())
        .unwrap_or_default()
        .to_owned();
    Verdict {
        scores,
        checklist: 1.0 - missing.len().min(checklist) as f64 / checklist.max(1) as f64,
        missing,
        unstable,
        note,
    }
}

fn median(values: &[f64]) -> f64 {
    match values.len() {
        0 => 0.0,
        n if n % 2 == 1 => values[n / 2],
        n => (values[n / 2 - 1] + values[n / 2]) / 2.0,
    }
}

impl Verdict {
    fn score(&self, criterion: &str) -> f64 {
        self.scores
            .iter()
            .find(|(c, _)| *c == criterion)
            .map_or(0.0, |(_, s)| *s)
    }

    fn mean(&self) -> f64 {
        self.scores.iter().map(|(_, s)| s).sum::<f64>() / self.scores.len().max(1) as f64
    }

    /// Why the document fails: accuracy under 4, checklist under 80%, or a
    /// mean under 3.5; `None` when it passes.
    pub fn failure(&self) -> Option<String> {
        let mut reasons = Vec::new();
        if self.score("accuracy") < 4.0 {
            reasons.push(format!("accuracy {}", self.score("accuracy")));
        }
        if self.checklist < 0.8 {
            reasons.push(format!("missing {}", self.missing.join("; ")));
        }
        if self.mean() < 3.5 {
            reasons.push(format!("mean {:.1}", self.mean()));
        }
        (!reasons.is_empty()).then(|| reasons.join(", "))
    }

    fn to_json(&self, fabrications: usize) -> Value {
        let scores: serde_json::Map<String, Value> = self
            .scores
            .iter()
            .map(|(c, s)| (c.to_string(), json!(s)))
            .collect();
        json!({
            "scores": scores,
            "fabrications": fabrications,
            "checklist": self.checklist,
            "missing": self.missing,
            "unstable": self.unstable,
            "note": self.note,
        })
    }
}

/// A docs scenario's outcome: a fabricated claim fails it, then the judge's
/// verdict decides. With `RUSHDINO_EVAL_CALIBRATE=1` the judge scores the
/// reference and `broken` instead, and passes when only the reference passes.
pub async fn grade(
    eval: &Eval,
    turns: Vec<Turn>,
    document: Option<String>,
    sources: &Sources,
    brief: Brief<'_>,
) -> Outcome {
    let Some(judge) = &eval.judge else {
        return Outcome::harness_failure("no Claude API key profile for the judge".to_owned());
    };
    let Some(document) = document else {
        return Outcome::of(turns, false, "wrote no document");
    };
    let fabricated = sources.fabrications(&document);
    if !fabricated.is_empty() {
        let mut outcome = Outcome::of(
            turns,
            false,
            format!("fabricated: {}", fabricated.join(", ")),
        );
        outcome.quality = Some(json!({"fabrications": fabricated.len(), "note": "not judged"}));
        return outcome;
    }
    match judge.score(&brief, &document).await {
        Ok(verdict) => {
            let failure = verdict.failure();
            let mut outcome = Outcome::of(
                turns,
                failure.is_none(),
                failure.unwrap_or_else(|| verdict.note.clone()),
            );
            outcome.quality = Some(verdict.to_json(0));
            outcome
        }
        Err(error) => {
            let mut outcome = Outcome::harness_failure(error);
            outcome.turns = turns;
            outcome
        }
    }
}

/// Whether this run grades the reference and broken documents instead of the agent.
pub fn calibrating() -> bool {
    std::env::var("RUSHDINO_EVAL_CALIBRATE").is_ok_and(|v| v == "1")
}

/// Calibration for one docs scenario: the reference must pass both checks,
/// `broken` must fail one of them, and `shallow`, which cites only real
/// sources but leaves out checklist items or misses its reader, must pass
/// the claims check and fail the judge.
pub async fn calibrate(
    eval: &Eval,
    sources: &Sources,
    brief: Brief<'_>,
    broken: &str,
    shallow: &str,
) -> Outcome {
    let Some(judge) = &eval.judge else {
        return Outcome::harness_failure("no Claude API key profile for the judge".to_owned());
    };
    let mut results = Vec::new();
    for document in [brief.reference, broken, shallow] {
        let fabricated = sources.fabrications(document);
        if !fabricated.is_empty() {
            results.push(Some(format!("fabricated: {}", fabricated.join(", "))));
            continue;
        }
        match judge.score(&brief, document).await {
            Ok(verdict) => results.push(verdict.failure()),
            Err(error) => return Outcome::harness_failure(error),
        }
    }
    let judged = results[2]
        .as_deref()
        .is_some_and(|r| !r.starts_with("fabricated"));
    let passed = results[0].is_none() && results[1].is_some() && judged;
    Outcome::of(
        Vec::new(),
        passed,
        format!(
            "reference: {:?}; broken: {:?}; shallow: {:?}",
            results[0], results[1], results[2]
        ),
    )
}

fn truncate(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(score: i64, missing: &[&str]) -> Value {
        let mut run = json!({"missing": missing, "note": format!("run {score}")});
        for c in CRITERIA {
            run[c] = json!({"score": score, "evidence": "x"});
        }
        run
    }

    #[test]
    fn verdict_keeps_the_median_and_flags_spread() {
        let verdict = verdict(&[run(5, &[]), run(4, &["a"]), run(2, &["a", "b"])], 5, true);
        assert_eq!(verdict.score("accuracy"), 4.0);
        assert_eq!(verdict.missing, vec!["a"]);
        assert!((verdict.checklist - 0.8).abs() < 1e-9);
        assert!(verdict.unstable);
        assert_eq!(verdict.failure(), None);
    }

    #[test]
    fn low_accuracy_or_coverage_fails() {
        let verdict = verdict(
            &[
                run(3, &["a", "b"]),
                run(3, &["a", "b"]),
                run(3, &["a", "b"]),
            ],
            5,
            false,
        );
        assert!(!verdict.scores.iter().any(|(c, _)| *c == "language"));
        let failure = verdict.failure().unwrap();
        assert!(failure.contains("accuracy 3"), "{failure}");
        assert!(failure.contains("missing a; b"), "{failure}");
        assert!(failure.contains("mean 3.0"), "{failure}");
    }
}
