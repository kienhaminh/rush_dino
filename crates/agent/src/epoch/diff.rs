//! What changed between two Epochs and its static token cost.
use std::collections::BTreeMap;

use serde::Serialize;

use rushdino_providers::estimate_tokens;

use super::Epoch;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerDiff {
    pub layer: &'static str,
    pub changed: bool,
    pub tokens_a: i64,
    pub tokens_b: i64,
    /// Lines only in B, in B's order.
    pub added_lines: Vec<String>,
    /// Lines only in A, in A's order.
    pub removed_lines: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedTokens {
    pub name: String,
    pub tokens: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedChange {
    pub name: String,
    pub tokens_a: i64,
    pub tokens_b: i64,
    pub delta: i64,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedDiff {
    pub added: Vec<NamedTokens>,
    pub removed: Vec<NamedTokens>,
    pub changed: Vec<NamedChange>,
}

impl NamedDiff {
    fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenPair {
    pub a: i64,
    pub b: i64,
    pub delta: i64,
}

impl TokenPair {
    fn new(a: i64, b: i64) -> Self {
        Self { a, b, delta: b - a }
    }
}

/// Token counts are the engine's chars/4 estimate of the snapshot.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochDiff {
    pub epoch_a: String,
    pub epoch_b: String,
    /// True when nothing differs.
    pub empty: bool,
    pub layers: Vec<LayerDiff>,
    /// Entries of the L2 skill index.
    pub skills: NamedDiff,
    /// Agent system prompts.
    pub agents: NamedDiff,
    pub tool_digest_changed: bool,
    /// System prompt layers sent with every call.
    pub static_tokens: TokenPair,
    pub agent_prompt_tokens: TokenPair,
}

fn tokens(text: &str) -> i64 {
    if text.trim().is_empty() {
        0
    } else {
        estimate_tokens(text) as i64
    }
}

/// Lines of `from` not matched by a line of `other`, counting repeats.
fn unmatched(from: &str, other: &str) -> Vec<String> {
    let mut available: BTreeMap<&str, usize> = BTreeMap::new();
    for line in other.lines() {
        *available.entry(line).or_default() += 1;
    }
    from.lines()
        .filter(|line| match available.get_mut(line) {
            Some(count) if *count > 0 => {
                *count -= 1;
                false
            }
            _ => true,
        })
        .map(str::to_owned)
        .collect()
}

fn layer(name: &'static str, a: &str, b: &str) -> LayerDiff {
    LayerDiff {
        layer: name,
        changed: a != b,
        tokens_a: tokens(a),
        tokens_b: tokens(b),
        added_lines: unmatched(b, a),
        removed_lines: unmatched(a, b),
    }
}

fn named(a: BTreeMap<String, String>, b: BTreeMap<String, String>) -> NamedDiff {
    let mut diff = NamedDiff::default();
    for (name, text) in &a {
        match b.get(name) {
            None => diff.removed.push(NamedTokens {
                name: name.clone(),
                tokens: tokens(text),
            }),
            Some(other) if other != text => diff.changed.push(NamedChange {
                name: name.clone(),
                tokens_a: tokens(text),
                tokens_b: tokens(other),
                delta: tokens(other) - tokens(text),
            }),
            Some(_) => {}
        }
    }
    for (name, text) in &b {
        if !a.contains_key(name) {
            diff.added.push(NamedTokens {
                name: name.clone(),
                tokens: tokens(text),
            });
        }
    }
    diff
}

pub fn diff(a: &Epoch, b: &Epoch) -> EpochDiff {
    let (la, lb) = (&a.snapshot.layers, &b.snapshot.layers);
    let layers = vec![
        layer("l1Static", &la.l1_static, &lb.l1_static),
        layer("l2Slow", &la.l2_slow, &lb.l2_slow),
        layer("l3Fast", &la.l3_fast, &lb.l3_fast),
        layer("project_context", &la.project_context, &lb.project_context),
        layer("guidance", &la.guidance, &lb.guidance),
    ];
    let skills = named(
        la.skill_index().into_iter().collect(),
        lb.skill_index().into_iter().collect(),
    );
    let agent_prompts = |epoch: &Epoch| -> BTreeMap<String, String> {
        epoch
            .snapshot
            .agents
            .iter()
            .map(|agent| (agent.name.clone(), agent.system_prompt.clone()))
            .collect()
    };
    let agents = named(agent_prompts(a), agent_prompts(b));
    let tool_digest_changed = a.snapshot.tool_digest != b.snapshot.tool_digest;
    let agent_tokens = |epoch: &Epoch| -> i64 {
        epoch
            .snapshot
            .agents
            .iter()
            .map(|agent| tokens(&agent.system_prompt))
            .sum()
    };
    EpochDiff {
        epoch_a: a.id.clone(),
        epoch_b: b.id.clone(),
        empty: layers.iter().all(|layer| !layer.changed)
            && skills.is_empty()
            && agents.is_empty()
            && !tool_digest_changed,
        static_tokens: TokenPair::new(
            layers.iter().map(|layer| layer.tokens_a).sum(),
            layers.iter().map(|layer| layer.tokens_b).sum(),
        ),
        agent_prompt_tokens: TokenPair::new(agent_tokens(a), agent_tokens(b)),
        layers,
        skills,
        agents,
        tool_digest_changed,
    }
}
