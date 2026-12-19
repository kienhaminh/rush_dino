//! Deterministic checks a dream runs before any write (ADR 0035): claim-key relations,
//! qualifier survival and the fixed form of Guidance.

/// Words that negate a claim; one found in a record's text becomes a qualifier at `add`, so
/// a later edit that drops it fails even when the model did not list it.
const NEGATIONS: &[&str] = &[
    "never",
    "not",
    "no",
    "don't",
    "doesn't",
    "didn't",
    "won't",
    "can't",
    "cannot",
    "isn't",
    "aren't",
    "shouldn't",
    "mustn't",
    "without",
    "avoid",
    "none",
    "nothing",
    "nor",
];

/// The most characters a Guidance item may have.
pub(crate) const GUIDANCE_CHARS: usize = 200;

/// A claim's key (subject, attribute, structured scope) and what must match for two claims to
/// be the same: polarity and conditions.
#[derive(Debug, Clone)]
pub(crate) struct Claim {
    pub subject: String,
    pub attribute: String,
    pub scope: String,
    pub polarity: String,
    pub conditions: String,
}

/// How a new claim relates to a recorded one.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Relation {
    /// Same key, polarity, conditions and scope: the evidence attaches.
    Same,
    /// Same subject and attribute, but these parts differ: kept apart and logged.
    NearCollision(Vec<&'static str>),
    Different,
}

pub(crate) fn relation(new: &Claim, recorded: &Claim) -> Relation {
    if normalize(&new.subject) != normalize(&recorded.subject)
        || normalize(&new.attribute) != normalize(&recorded.attribute)
    {
        return Relation::Different;
    }
    let differs: Vec<&'static str> = [
        ("scope", &new.scope, &recorded.scope),
        ("polarity", &new.polarity, &recorded.polarity),
        ("conditions", &new.conditions, &recorded.conditions),
    ]
    .into_iter()
    .filter(|(_, new, recorded)| normalize(new) != normalize(recorded))
    .map(|(part, _, _)| part)
    .collect();
    if differs.is_empty() {
        Relation::Same
    } else {
        Relation::NearCollision(differs)
    }
}

/// Lowercase, single-spaced and without a trailing period.
pub(crate) fn normalize(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches('.')
        .to_lowercase()
}

/// The qualifiers stored at `add`: the model's that the text keeps, and every negation in it.
pub(crate) fn qualifiers_at_add(text: &str, proposed: &[String]) -> Vec<String> {
    let mut qualifiers: Vec<String> = proposed
        .iter()
        .map(|qualifier| qualifier.trim().to_owned())
        .filter(|qualifier| !qualifier.is_empty() && keeps(text, qualifier))
        .collect();
    for word in words(text) {
        if NEGATIONS.contains(&word.as_str()) && !qualifiers.contains(&word) {
            qualifiers.push(word);
        }
    }
    qualifiers
}

/// The first of `qualifiers` that `text` no longer keeps.
pub(crate) fn lost_qualifier<'a>(qualifiers: &'a [String], text: &str) -> Option<&'a str> {
    qualifiers
        .iter()
        .find(|qualifier| !keeps(text, qualifier))
        .map(String::as_str)
}

/// Whether `text` keeps `qualifier`: a single word as a whole word, a phrase as a substring,
/// both ignoring case.
fn keeps(text: &str, qualifier: &str) -> bool {
    let qualifier = qualifier.to_lowercase();
    if qualifier.split_whitespace().count() == 1 {
        words(text).contains(&qualifier)
    } else {
        normalize(text).contains(&normalize(&qualifier))
    }
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '\'' || ch == '’'))
        .filter(|word| !word.is_empty())
        .map(|word| word.replace('’', "'"))
        .collect()
}

/// Why `text` is not a Guidance item: "When ‹condition›, ‹action›.", at most 200 characters.
pub(crate) fn guidance_form(text: &str) -> Option<String> {
    let text = text.trim();
    if text.chars().count() > GUIDANCE_CHARS {
        return Some(format!(
            "Guidance is longer than {GUIDANCE_CHARS} characters"
        ));
    }
    let condition_then_action = text
        .strip_prefix("When ")
        .and_then(|rest| rest.split_once(", "))
        .is_some_and(|(condition, action)| {
            !condition.trim().is_empty() && !action.trim().is_empty()
        });
    (!condition_then_action)
        .then(|| "Guidance must read \"When <condition>, <action>.\"".to_owned())
}

/// Whether `scope` is a structured claim scope: `global` or `target:<name>`.
pub(crate) fn valid_claim_scope(scope: &str) -> bool {
    scope == "global"
        || scope.strip_prefix("target:").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | ':' | '.'))
        })
}

/// Extracts `<bot_id>` from `agent:<bot_id>` when valid (non-empty ASCII alnum/`-`/`_`, not `main`).
pub(crate) fn guidance_agent_id(target: Option<&str>) -> Option<&str> {
    let id = target?.strip_prefix("agent:")?;
    (!id.is_empty()
        && id != rushdino_agent::agent_manager::MAIN_BOT_SLUG
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_')))
    .then_some(id)
}

/// Whether the current prompt delivery paths can carry this target in its scope.
pub(crate) fn guidance_target_supported(target: Option<&str>) -> bool {
    matches!(target, Some("main" | "team")) || guidance_agent_id(target).is_some()
}

#[cfg(test)]
#[path = "checks_tests.rs"]
mod tests;
