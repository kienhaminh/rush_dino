use std::collections::{BTreeMap, HashSet};

use rushdino_common::{AppError, Result};
use uuid::Uuid;

use crate::{
    learning_review_sources::LearningReviewCorpus,
    learning_reviews::{LearningFinding, ModelReply},
    tracing::TraceStore,
};

pub(crate) fn validate(
    tracer: &TraceStore,
    corpus: &LearningReviewCorpus,
    content: &str,
) -> Result<(Vec<LearningFinding>, usize)> {
    if content.len() > 96_000 {
        return Err(AppError::Agent(
            "learning response exceeds size limit".into(),
        ));
    }
    let reply: ModelReply = serde_json::from_str(content)
        .map_err(|_| AppError::Agent("learning analysis returned invalid JSON or schema".into()))?;
    if reply.findings.len() > 8 {
        return Err(AppError::Agent(
            "learning response exceeds finding limit".into(),
        ));
    }
    let mut accepted = Vec::new();
    let mut rejected = 0;
    for finding in reply.findings {
        if finding
            .target_name
            .as_ref()
            .is_some_and(|name| !bounded(name, 160))
            || !bounded(&finding.title, 160)
            || !bounded(&finding.explanation, 1600)
            || !bounded(&finding.suggestion, 1600)
            || finding.evidence.is_empty()
            || finding.evidence.len() > 8
        {
            rejected += 1;
            continue;
        }
        let mut evidence = BTreeMap::new();
        let mut invalid = false;
        for citation in finding.evidence {
            let Some(source) = corpus.sources.get(&citation.source_id) else {
                invalid = true;
                break;
            };
            let quote = tracer.redact(&citation.quote);
            if !bounded(&quote, 1200) || !source.source_text.contains(&quote) {
                invalid = true;
                break;
            }
            let mut item = source.clone();
            item.quote = quote.clone();
            evidence.insert((citation.source_id, quote), item);
        }
        if invalid || evidence.is_empty() {
            rejected += 1;
            continue;
        }
        let evidence: Vec<_> = evidence.into_values().collect();
        let occurrences = evidence
            .iter()
            .map(|item| &item.run_id)
            .collect::<HashSet<_>>()
            .len();
        accepted.push(LearningFinding {
            id: format!("lf_{}", Uuid::new_v4().simple()),
            target: finding.target,
            target_name: finding.target_name.map(|name| tracer.redact(name.trim())),
            category: finding.category,
            title: tracer.redact(finding.title.trim()),
            explanation: tracer.redact(finding.explanation.trim()),
            suggestion: tracer.redact(finding.suggestion.trim()),
            occurrences,
            eligible: occurrences >= 2,
            evidence,
        });
    }
    Ok((accepted, rejected))
}

fn bounded(text: &str, limit: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= limit
}
