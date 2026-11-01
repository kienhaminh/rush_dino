//! Where tokens are spent: prompt parts, tools, skills, cache breaks and long
//! loops, ranked from detailed spans so every item links to a trace.
use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use crate::system_prompt::PromptLayers;

use super::rollup::RollupFilter;

const TOP_ITEMS: usize = 20;
const TOP_TRACES: usize = 3;
const SUB_PARTS: [&str; 2] = ["skillIndex", "agentIndex"];
const SIDE_PURPOSES: [&str; 4] = ["compaction", "kg_extraction", "web_fetch", "dreaming"];

pub const SKILLS_NOTE: &str = "Correlation, not cause: turns that read a skill may differ from \
     turns that did not for reasons other than the skill.";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptPartItem {
    pub part: String,
    pub tokens: i64,
    /// Share of the prompt tokens of calls that recorded a breakdown.
    pub share: Option<f64>,
    /// The part this one is counted inside of, e.g. `l2Slow` for `skillIndex`.
    pub within: Option<String>,
    pub trace_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolItem {
    pub name: String,
    pub calls: i64,
    pub result_tokens: i64,
    pub mean_result_tokens: f64,
    /// Result tokens re-sent by later calls of the same turn.
    pub carried_tokens: i64,
    pub trace_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillItem {
    pub name: String,
    /// Estimated tokens of the skill's index entry in the Epoch.
    pub index_entry_tokens: i64,
    /// Entry tokens summed over the calls that carried the index.
    pub index_tokens: i64,
    pub reads: i64,
    /// Result tokens of the reads, plus what later calls of the turn re-sent.
    pub read_tokens: i64,
    pub turns_with_read: i64,
    pub turns_without_read: i64,
    pub mean_turn_tokens_with_read: Option<f64>,
    pub mean_turn_tokens_without_read: Option<f64>,
    pub trace_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSection {
    pub note: &'static str,
    pub items: Vec<SkillItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheBreakItem {
    pub conversation_id: String,
    pub agent_id: Option<String>,
    pub breaks: i64,
    /// Cache-write tokens of each break call and the later calls of its turn.
    pub cache_write_tokens_after: i64,
    pub trace_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoopItem {
    pub trace_id: String,
    pub conversation_id: Option<String>,
    pub agent_id: Option<String>,
    pub llm_calls: i64,
    pub tool_calls: i64,
    pub prompt_tokens: i64,
    pub completion_tokens: i64,
    pub total_tokens: i64,
    pub started_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bottlenecks {
    pub prompt_parts: Vec<PromptPartItem>,
    pub tools: Vec<ToolItem>,
    pub skills: SkillSection,
    pub cache_breaks: Vec<CacheBreakItem>,
    pub loops: Vec<LoopItem>,
}

struct Span {
    trace_id: String,
    kind: String,
    name: String,
    conversation_id: Option<String>,
    agent_id: Option<String>,
    epoch_id: Option<String>,
    attributes: serde_json::Value,
    input_excerpt: Option<String>,
    prompt_tokens: i64,
    completion_tokens: i64,
    cache_write_tokens: i64,
    started_at: String,
}

impl Span {
    fn purpose(&self) -> &str {
        self.attributes["purpose"].as_str().unwrap_or_default()
    }

    fn resends_history(&self) -> bool {
        self.kind == "llm_call" && !SIDE_PURPOSES.contains(&self.purpose())
    }

    fn result_tokens(&self) -> i64 {
        self.attributes["resultTokens"].as_i64().unwrap_or(0)
    }

    fn breakdown_part(&self, part: &str) -> Option<i64> {
        let value = &self.attributes["promptBreakdown"][part];
        value.as_i64().or_else(|| value["total"].as_i64())
    }

    /// The skill whose `SKILL.md` a `read` call opened.
    fn skill_read(&self) -> Option<String> {
        if self.kind != "tool_call" || self.name != "read" {
            return None;
        }
        let excerpt = self.input_excerpt.as_deref()?;
        let path = serde_json::from_str::<serde_json::Value>(excerpt)
            .ok()
            .and_then(|args| args["path"].as_str().map(str::to_owned))
            .unwrap_or_else(|| excerpt.to_owned());
        let before = &path[..path.find("/SKILL.md")?];
        let name = before.rsplit(['/', '\\']).next()?;
        (!name.is_empty()).then(|| name.to_owned())
    }
}

async fn load_spans(pool: &SqlitePool, filter: &RollupFilter) -> Result<Vec<Span>> {
    let rows = sqlx::query(
        "SELECT trace_id, kind, name, conversation_id, agent_id, epoch_id, attributes_json, \
         input_excerpt, prompt_tokens, completion_tokens, cache_write_tokens, started_at \
         FROM trace_spans WHERE kind IN ('llm_call', 'tool_call') \
         AND (?1 IS NULL OR started_at >= ?1) AND (?2 IS NULL OR started_at < ?2) \
         AND (?3 IS NULL OR project_id = ?3) AND (?4 IS NULL OR agent_id = ?4) \
         AND (?5 IS NULL OR provider = ?5) AND (?6 IS NULL OR model = ?6) \
         AND (?7 IS NULL OR epoch_id = ?7) AND (?8 IS NULL OR conversation_id = ?8) \
         ORDER BY started_at, rowid",
    )
    .bind(&filter.from)
    .bind(&filter.to)
    .bind(&filter.project_id)
    .bind(&filter.agent_id)
    .bind(&filter.provider)
    .bind(&filter.model)
    .bind(&filter.epoch_id)
    .bind(&filter.conversation_id)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .iter()
        .map(|row| Span {
            trace_id: row.get("trace_id"),
            kind: row.get("kind"),
            name: row.get("name"),
            conversation_id: row.get("conversation_id"),
            agent_id: row.get("agent_id"),
            epoch_id: row.get("epoch_id"),
            attributes: row
                .get::<Option<String>, _>("attributes_json")
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default(),
            input_excerpt: row.get("input_excerpt"),
            prompt_tokens: row.get::<Option<i64>, _>("prompt_tokens").unwrap_or(0),
            completion_tokens: row.get::<Option<i64>, _>("completion_tokens").unwrap_or(0),
            cache_write_tokens: row.get::<Option<i64>, _>("cache_write_tokens").unwrap_or(0),
            started_at: row.get("started_at"),
        })
        .filter(|span| {
            span.kind == "tool_call"
                || filter.purposes.is_empty()
                || filter.purposes.iter().any(|p| p == span.purpose())
        })
        .collect())
}

/// Trace ids ordered by their weight, heaviest first.
fn top_traces(weights: &HashMap<&str, i64>) -> Vec<String> {
    let mut ranked: Vec<(&str, i64)> = weights.iter().map(|(t, w)| (*t, *w)).collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    ranked
        .into_iter()
        .take(TOP_TRACES)
        .map(|(trace, _)| trace.to_owned())
        .collect()
}

struct Turns<'a> {
    by_trace: BTreeMap<&'a str, Vec<&'a Span>>,
}

impl<'a> Turns<'a> {
    fn new(spans: &'a [Span]) -> Self {
        let mut by_trace: BTreeMap<&str, Vec<&Span>> = BTreeMap::new();
        for span in spans {
            by_trace.entry(&span.trace_id).or_default().push(span);
        }
        Self { by_trace }
    }

    /// Calls after `span` in its turn that re-send the history.
    fn later_calls(&self, span: &Span) -> i64 {
        self.by_trace[span.trace_id.as_str()]
            .iter()
            .filter(|other| other.resends_history() && other.started_at > span.started_at)
            .count() as i64
    }

    fn tokens(&self, trace: &str) -> i64 {
        self.by_trace[trace]
            .iter()
            .map(|span| span.prompt_tokens + span.completion_tokens)
            .sum()
    }
}

fn prompt_parts(spans: &[Span]) -> Vec<PromptPartItem> {
    let mut totals: BTreeMap<String, i64> = BTreeMap::new();
    let mut weights: BTreeMap<String, HashMap<&str, i64>> = BTreeMap::new();
    let mut prompt_tokens = 0;
    for span in spans.iter().filter(|s| s.kind == "llm_call") {
        let Some(parts) = span.attributes["promptBreakdown"].as_object() else {
            continue;
        };
        prompt_tokens += span.prompt_tokens;
        for part in parts.keys() {
            let tokens = span.breakdown_part(part).unwrap_or(0);
            *totals.entry(part.clone()).or_default() += tokens;
            *weights
                .entry(part.clone())
                .or_default()
                .entry(&span.trace_id)
                .or_default() += tokens;
        }
    }
    let mut items: Vec<PromptPartItem> = totals
        .into_iter()
        .map(|(part, tokens)| PromptPartItem {
            share: (prompt_tokens > 0).then(|| tokens as f64 / prompt_tokens as f64),
            within: SUB_PARTS
                .contains(&part.as_str())
                .then(|| "l2Slow".to_owned()),
            trace_ids: top_traces(&weights[&part]),
            part,
            tokens,
        })
        .filter(|item| !item.trace_ids.is_empty())
        .collect();
    items.sort_by(|a, b| b.tokens.cmp(&a.tokens).then(a.part.cmp(&b.part)));
    items
}

fn tools(spans: &[Span], turns: &Turns) -> Vec<ToolItem> {
    struct Acc<'a> {
        calls: i64,
        result: i64,
        carried: i64,
        weights: HashMap<&'a str, i64>,
    }
    let mut by_tool: BTreeMap<&str, Acc> = BTreeMap::new();
    for span in spans.iter().filter(|s| s.kind == "tool_call") {
        let acc = by_tool.entry(&span.name).or_insert_with(|| Acc {
            calls: 0,
            result: 0,
            carried: 0,
            weights: HashMap::new(),
        });
        let result = span.result_tokens();
        let carried = result * turns.later_calls(span);
        acc.calls += 1;
        acc.result += result;
        acc.carried += carried;
        *acc.weights.entry(&span.trace_id).or_default() += result + carried;
    }
    let mut items: Vec<ToolItem> = by_tool
        .into_iter()
        .map(|(name, acc)| ToolItem {
            name: name.to_owned(),
            calls: acc.calls,
            result_tokens: acc.result,
            mean_result_tokens: acc.result as f64 / acc.calls as f64,
            carried_tokens: acc.carried,
            trace_ids: top_traces(&acc.weights),
        })
        .collect();
    items.sort_by(|a, b| {
        (b.result_tokens + b.carried_tokens)
            .cmp(&(a.result_tokens + a.carried_tokens))
            .then(a.name.cmp(&b.name))
    });
    items.truncate(TOP_ITEMS);
    items
}

async fn epoch_skill_entries(
    pool: &SqlitePool,
    spans: &[Span],
) -> Result<HashMap<String, Vec<(String, i64)>>> {
    let ids: BTreeSet<&str> = spans.iter().filter_map(|s| s.epoch_id.as_deref()).collect();
    let mut out = HashMap::new();
    for id in ids {
        let layers: Option<String> =
            sqlx::query_scalar("SELECT layers_json FROM prompt_epochs WHERE id = ?1")
                .bind(id)
                .fetch_optional(pool)
                .await?;
        let Some(layers) = layers.and_then(|raw| serde_json::from_str::<PromptLayers>(&raw).ok())
        else {
            continue;
        };
        let entries = layers
            .skill_index()
            .into_iter()
            .map(|(name, line)| (name, rushdino_providers::estimate_tokens(&line) as i64))
            .collect();
        out.insert(id.to_owned(), entries);
    }
    Ok(out)
}

async fn skills(pool: &SqlitePool, spans: &[Span], turns: &Turns<'_>) -> Result<Vec<SkillItem>> {
    let entries = epoch_skill_entries(pool, spans).await?;
    #[derive(Default)]
    struct Acc<'a> {
        entry_tokens: i64,
        index_tokens: i64,
        reads: i64,
        read_tokens: i64,
        offered: BTreeSet<&'a str>,
        read_in: HashMap<&'a str, i64>,
    }
    let mut by_skill: BTreeMap<String, Acc> = BTreeMap::new();
    for span in spans {
        if span.kind == "llm_call" && span.breakdown_part("skillIndex").unwrap_or(0) > 0 {
            let listed = span.epoch_id.as_ref().and_then(|id| entries.get(id));
            for (name, tokens) in listed.into_iter().flatten() {
                let acc = by_skill.entry(name.clone()).or_default();
                acc.entry_tokens = *tokens;
                acc.index_tokens += tokens;
                acc.offered.insert(&span.trace_id);
            }
        }
        if let Some(name) = span.skill_read() {
            let acc = by_skill.entry(name).or_default();
            let tokens = span.result_tokens() * (1 + turns.later_calls(span));
            acc.reads += 1;
            acc.read_tokens += tokens;
            *acc.read_in.entry(&span.trace_id).or_default() += tokens;
        }
    }
    let mean = |traces: &[&str]| {
        (!traces.is_empty()).then(|| {
            traces.iter().map(|t| turns.tokens(t)).sum::<i64>() as f64 / traces.len() as f64
        })
    };
    let mut items: Vec<SkillItem> = by_skill
        .into_iter()
        .map(|(name, acc)| {
            let with: Vec<&str> = acc.read_in.keys().copied().collect();
            let without: Vec<&str> = acc
                .offered
                .iter()
                .copied()
                .filter(|trace| !acc.read_in.contains_key(trace))
                .collect();
            let mut weights = acc.read_in.clone();
            for trace in &acc.offered {
                *weights.entry(trace).or_default() += acc.entry_tokens;
            }
            SkillItem {
                name,
                index_entry_tokens: acc.entry_tokens,
                index_tokens: acc.index_tokens,
                reads: acc.reads,
                read_tokens: acc.read_tokens,
                turns_with_read: with.len() as i64,
                turns_without_read: without.len() as i64,
                mean_turn_tokens_with_read: mean(&with),
                mean_turn_tokens_without_read: mean(&without),
                trace_ids: top_traces(&weights),
            }
        })
        .collect();
    items.sort_by(|a, b| {
        (b.index_tokens + b.read_tokens)
            .cmp(&(a.index_tokens + a.read_tokens))
            .then(a.name.cmp(&b.name))
    });
    items.truncate(TOP_ITEMS);
    Ok(items)
}

fn cache_breaks(spans: &[Span], turns: &Turns) -> Vec<CacheBreakItem> {
    let mut by_owner: BTreeMap<(String, Option<String>), CacheBreakItem> = BTreeMap::new();
    for span in spans {
        if span.attributes["cache_prefix_changed"] != serde_json::Value::Bool(true) {
            continue;
        }
        let conversation = span.conversation_id.clone().unwrap_or_default();
        let written: i64 = turns.by_trace[span.trace_id.as_str()]
            .iter()
            .filter(|other| other.kind == "llm_call" && other.started_at >= span.started_at)
            .map(|other| other.cache_write_tokens)
            .sum();
        let item = by_owner
            .entry((conversation.clone(), span.agent_id.clone()))
            .or_insert_with(|| CacheBreakItem {
                conversation_id: conversation,
                agent_id: span.agent_id.clone(),
                breaks: 0,
                cache_write_tokens_after: 0,
                trace_ids: Vec::new(),
            });
        item.breaks += 1;
        item.cache_write_tokens_after += written;
        if !item.trace_ids.contains(&span.trace_id) {
            item.trace_ids.push(span.trace_id.clone());
        }
    }
    let mut items: Vec<CacheBreakItem> = by_owner.into_values().collect();
    items.sort_by(|a, b| {
        b.breaks
            .cmp(&a.breaks)
            .then(b.cache_write_tokens_after.cmp(&a.cache_write_tokens_after))
    });
    items.truncate(TOP_ITEMS);
    items
}

fn loops(turns: &Turns) -> Vec<LoopItem> {
    let mut items: Vec<LoopItem> = turns
        .by_trace
        .iter()
        .filter_map(|(trace, spans)| {
            let calls: Vec<&&Span> = spans.iter().filter(|s| s.kind == "llm_call").collect();
            let first = calls.first()?;
            let prompt: i64 = calls.iter().map(|s| s.prompt_tokens).sum();
            let completion: i64 = calls.iter().map(|s| s.completion_tokens).sum();
            Some(LoopItem {
                trace_id: (*trace).to_owned(),
                conversation_id: first.conversation_id.clone(),
                agent_id: first.agent_id.clone(),
                llm_calls: calls.len() as i64,
                tool_calls: spans.iter().filter(|s| s.kind == "tool_call").count() as i64,
                prompt_tokens: prompt,
                completion_tokens: completion,
                total_tokens: prompt + completion,
                started_at: first.started_at.clone(),
            })
        })
        .collect();
    items.sort_by(|a, b| {
        b.llm_calls
            .cmp(&a.llm_calls)
            .then(b.total_tokens.cmp(&a.total_tokens))
            .then(a.trace_id.cmp(&b.trace_id))
    });
    items.truncate(TOP_ITEMS);
    items
}

/// Rankings over the detailed spans matching `filter`.
pub async fn rank(pool: &SqlitePool, filter: &RollupFilter) -> Result<Bottlenecks> {
    let spans = load_spans(pool, filter).await?;
    let turns = Turns::new(&spans);
    Ok(Bottlenecks {
        prompt_parts: prompt_parts(&spans),
        tools: tools(&spans, &turns),
        skills: SkillSection {
            note: SKILLS_NOTE,
            items: skills(pool, &spans, &turns).await?,
        },
        cache_breaks: cache_breaks(&spans, &turns),
        loops: loops(&turns),
    })
}
