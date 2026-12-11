use rushdino_common::models::{Message, Role};
use rushdino_providers::types::{ChatRequest, ToolDefinition};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const TOP_TOOLS: usize = 5;
const MESSAGE_OVERHEAD_TOKENS: u64 = 4;

/// Estimated prompt tokens per part of a request as sent; relative sizes only.
#[derive(Debug, Clone, Default)]
pub struct PromptEstimate {
    l1_static: u64,
    l2_slow: u64,
    l3_fast: u64,
    skill_index: u64,
    agent_index: u64,
    skill_entries: Vec<(String, u64)>,
    tools: Vec<(String, u64)>,
    history: u64,
    ephemeral_context: u64,
    tool_results: u64,
    unattributed: u64,
}

fn tokens(text: &str) -> u64 {
    if text.is_empty() {
        0
    } else {
        rushdino_providers::estimate_tokens(text) as u64
    }
}

fn section_slice<'a>(text: &'a str, heading: &str) -> &'a str {
    let Some(start) = text.find(heading) else {
        return "";
    };
    let body = &text[start..];
    let end = body[heading.len()..]
        .find("\n#")
        .map_or(body.len(), |i| i + heading.len());
    &body[..end]
}

fn section(text: &str, heading: &str) -> u64 {
    tokens(section_slice(text, heading))
}

fn parse_skill_entries(text: &str) -> Vec<(String, u64)> {
    section_slice(text, "## Skills")
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("- ")?;
            let (name, _) = rest.split_once(": ")?;
            let trimmed = name.trim();
            (!trimmed.is_empty()).then(|| (trimmed.to_owned(), tokens(line)))
        })
        .collect()
}

impl PromptEstimate {
    pub fn of(request: &ChatRequest) -> Self {
        let mut estimate = match &request.system_layers {
            Some(layers) => Self::of_prefix(layers, request.tools.as_deref().unwrap_or_default()),
            None => {
                let mut estimate =
                    Self::of_prefix(&[], request.tools.as_deref().unwrap_or_default());
                for message in request.messages.iter().filter(|m| m.role == Role::System) {
                    estimate.l1_static += tokens(&message.content);
                    estimate.skill_index += section(&message.content, "## Skills");
                    estimate.agent_index += section(&message.content, "## Peer Bots");
                    estimate
                        .skill_entries
                        .extend(parse_skill_entries(&message.content));
                }
                estimate
            }
        };
        for message in request.messages.iter().filter(|m| m.role != Role::System) {
            estimate.add_message(message);
        }
        estimate.unattributed = MESSAGE_OVERHEAD_TOKENS * request.messages.len() as u64;
        estimate
    }

    /// The system layers (as `PromptLayers::as_vec`) and tool definitions alone.
    pub fn of_prefix(layers: &[String], tools: &[ToolDefinition]) -> Self {
        let mut estimate = Self::default();
        for (index, layer) in layers.iter().enumerate() {
            estimate.add_layer(index, layer);
        }
        estimate.tools = tools
            .iter()
            .map(|tool| {
                let rendered = format!("{} {} {}", tool.name, tool.description, tool.parameters);
                (tool.name.clone(), tokens(&rendered))
            })
            .collect();
        estimate
            .tools
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        estimate
    }

    /// Unscaled prefix parts.
    pub fn prefix(&self) -> PrefixTokens {
        let tool_definitions: u64 = self.tools.iter().map(|(_, size)| size).sum();
        let signed = |value: u64| value as i64;
        PrefixTokens {
            l1_static: signed(self.l1_static),
            l2_slow: signed(self.l2_slow),
            l3_fast: signed(self.l3_fast),
            skill_index: signed(self.skill_index),
            agent_index: signed(self.agent_index),
            tool_definitions: signed(tool_definitions),
            total: signed(self.l1_static + self.l2_slow + self.l3_fast + tool_definitions),
        }
    }

    fn add_layer(&mut self, index: usize, layer: &str) {
        if index == 0 {
            self.l1_static += tokens(layer);
        } else if layer.starts_with("## User Preferences") {
            self.l3_fast += tokens(layer);
        } else {
            self.l2_slow += tokens(layer);
            self.skill_index += section(layer, "## Skills");
            self.agent_index += section(layer, "## Peer Bots");
            self.skill_entries.extend(parse_skill_entries(layer));
        }
    }

    pub fn offered_skills(&self) -> Vec<Value> {
        self.skill_entries
            .iter()
            .map(|(name, size)| json!({ "name": name, "tokens": size }))
            .collect()
    }

    fn add_message(&mut self, message: &Message) {
        let size = tokens(&message.content)
            + message
                .tool_calls
                .iter()
                .flatten()
                .map(|call| tokens(&format!("{} {}", call.name, call.arguments)))
                .sum::<u64>();
        if message.is_ephemeral == Some(true) {
            self.ephemeral_context += size;
        } else if message.role == Role::Tool {
            self.tool_results += size;
        } else {
            self.history += size;
        }
    }

    fn parts(&self) -> [u64; 8] {
        [
            self.l1_static,
            self.l2_slow,
            self.l3_fast,
            self.tools.iter().map(|(_, size)| size).sum(),
            self.history,
            self.ephemeral_context,
            self.tool_results,
            self.unattributed,
        ]
    }

    /// Scales parts to sum to `reported_prompt_tokens`; unscaled when the provider reported none.
    pub fn render(&self, reported_prompt_tokens: Option<u64>) -> (Value, bool) {
        let parts = self.parts();
        let estimated: u64 = parts.iter().sum();
        let (parts, factor, scaled) = match reported_prompt_tokens {
            Some(reported) if estimated > 0 => (
                apportion(&parts, reported),
                reported as f64 / estimated as f64,
                true,
            ),
            Some(reported) => {
                let mut parts = parts;
                parts[7] = reported;
                (parts, 0.0, true)
            }
            None => (parts, 1.0, false),
        };
        let scale = |value: u64| (value as f64 * factor).round() as u64;
        let loaded: Vec<Value> = self
            .tools
            .iter()
            .map(|(name, size)| json!({"name": name, "tokens": scale(*size)}))
            .collect();
        let top: Vec<Value> = loaded.iter().take(TOP_TOOLS).cloned().collect();
        let breakdown = json!({
            "l1Static": parts[0],
            "l2Slow": parts[1],
            "l3Fast": parts[2],
            "skillIndex": scale(self.skill_index).min(parts[0] + parts[1]),
            "agentIndex": scale(self.agent_index).min(parts[0] + parts[1]),
            "toolDefinitions": {"total": parts[3], "top": top, "loaded": loaded},
            "history": parts[4],
            "ephemeralContext": parts[5],
            "toolResults": parts[6],
            "unattributed": parts[7],
        });
        (breakdown, scaled)
    }
}

/// Estimated tokens of a prompt prefix.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefixTokens {
    pub l1_static: i64,
    pub l2_slow: i64,
    pub l3_fast: i64,
    pub skill_index: i64,
    pub agent_index: i64,
    pub tool_definitions: i64,
    pub total: i64,
}

/// Largest-remainder rounding, so the scaled parts sum to exactly `total`.
fn apportion<const N: usize>(parts: &[u64; N], total: u64) -> [u64; N] {
    let estimated: u64 = parts.iter().sum();
    let mut out = [0u64; N];
    let mut remainders: Vec<(u128, usize)> = Vec::with_capacity(N);
    for (index, part) in parts.iter().enumerate() {
        let exact = u128::from(*part) * u128::from(total);
        out[index] = (exact / u128::from(estimated)) as u64;
        remainders.push((exact % u128::from(estimated), index));
    }
    let short = total - out.iter().sum::<u64>();
    remainders.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    for (_, index) in remainders.into_iter().take(short as usize) {
        out[index] += 1;
    }
    out
}
