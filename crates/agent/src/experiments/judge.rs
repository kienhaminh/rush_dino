//! The blind model comparison of one input's Trial outputs (ADR 0007 decision 5).
use rand::seq::SliceRandom;
use serde::Deserialize;

pub const FLAG_SHARED_MODEL: &str = "judge_shares_variant_model";

pub const JUDGE_SYSTEM: &str = "You compare candidate answers to the same task. \
The candidates are anonymous and listed in random order. Judge only how well each answer does the task. \
Reply with JSON only: {\"preferred\": <candidate number, or 0 for a tie>, \"reason\": \"<one or two sentences>\"}.";

const REDACTED: &str = "[redacted]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JudgeChoice {
    pub profile_id: String,
    pub model: String,
    pub flag: Option<&'static str>,
}

/// The requested judge, else the first candidate whose model no compared
/// Variant uses, else the first candidate; a shared model is flagged.
pub fn pick_judge(
    requested: Option<(String, String)>,
    candidates: &[(String, String)],
    variant_models: &[String],
) -> Option<JudgeChoice> {
    let shared = |model: &str| variant_models.iter().any(|used| used == model);
    let (profile_id, model) = requested
        .or_else(|| candidates.iter().find(|(_, model)| !shared(model)).cloned())
        .or_else(|| candidates.first().cloned())?;
    Some(JudgeChoice {
        flag: shared(&model).then_some(FLAG_SHARED_MODEL),
        profile_id,
        model,
    })
}

/// A candidate output with the Trial it came from.
pub struct Candidate<'a> {
    pub trial_id: &'a str,
    pub output: &'a str,
}

/// Shuffles the candidates and writes the judge's user message; `hidden`
/// strings (Variant models) are redacted from every output. Returns the Trial
/// ids in presented order.
pub fn blind_request(
    task: &str,
    mut candidates: Vec<Candidate<'_>>,
    hidden: &[String],
) -> (Vec<String>, String) {
    candidates.shuffle(&mut rand::rng());
    let mut request = format!("Task:\n{task}\n");
    for (index, candidate) in candidates.iter().enumerate() {
        let mut output = candidate.output.to_owned();
        for secret in hidden.iter().filter(|s| !s.is_empty()) {
            output = output.replace(secret.as_str(), REDACTED);
        }
        request.push_str(&format!("\nCandidate {}:\n{output}\n", index + 1));
    }
    let order = candidates.iter().map(|c| c.trial_id.to_owned()).collect();
    (order, request)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Ruling {
    Preferred(usize),
    Tie,
}

#[derive(Deserialize)]
struct Reply {
    preferred: u64,
    #[serde(default)]
    reason: String,
}

/// The ruling over `count` candidates and its reason, from the first JSON
/// object in `reply`.
pub fn parse_ruling(reply: &str, count: usize) -> Option<(Ruling, String)> {
    let start = reply.find('{')?;
    let end = reply.rfind('}')?;
    let parsed: Reply = serde_json::from_str(reply.get(start..=end)?).ok()?;
    let ruling = match usize::try_from(parsed.preferred).ok()? {
        0 => Ruling::Tie,
        n if n <= count => Ruling::Preferred(n - 1),
        _ => return None,
    };
    Some((ruling, parsed.reason))
}
