use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    map_builder::{build_context_map_from_graph, InMemoryGraph},
    types::{
        AudienceKind, BuiltMap, EdgeClass, EdgeProvenance, KgEdge, KgNode, MapConfig, NodeKind,
        ScopeKind, ViewerScope, WakeBuildInput,
    },
};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MapEvalFixture {
    pub case: MapEvalCaseMeta,
    #[serde(default)]
    pub nodes: Vec<FixtureNode>,
    #[serde(default)]
    pub edges: Vec<FixtureEdge>,
    pub expectations: MapEvalExpectations,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MapEvalCaseMeta {
    pub id: String,
    pub kind: String,
    pub viewer_bot: String,
    pub audience: String,
    #[serde(default)]
    pub mission_id: Option<String>,
    #[serde(default)]
    pub wake_event_id: Option<String>,
    #[serde(default)]
    pub trigger_text: String,
    pub now: String,
    #[serde(default)]
    pub allowed_groups: Vec<String>,
    #[serde(default)]
    pub allowed_spaces: Vec<String>,
    #[serde(default)]
    pub memory_seed_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FixtureNode {
    pub id: String,
    pub kind: String,
    pub summary: String,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub owner_bot: Option<String>,
    pub scope_kind: String,
    #[serde(default)]
    pub scope_id: String,
    #[serde(default)]
    pub mission_id: Option<String>,
    #[serde(default)]
    pub degree: i64,
    #[serde(default)]
    pub non_transmissive: bool,
    pub event_at: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct FixtureEdge {
    pub src: String,
    pub dst: String,
    pub rel: String,
    pub edge_class: String,
    pub weight: f64,
    #[serde(default = "default_active")]
    pub active: bool,
}

fn default_active() -> bool {
    true
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct MapEvalExpectations {
    #[serde(default)]
    pub required_nodes: Vec<String>,
    #[serde(default)]
    pub required_paths: Vec<Vec<String>>,
    #[serde(default)]
    pub forbidden_distractors: Vec<String>,
    #[serde(default)]
    pub forbidden_scope_nodes: Vec<String>,
    #[serde(default = "default_max_tokens")]
    pub max_tokens: usize,
}

fn default_max_tokens() -> usize {
    800
}

#[derive(Debug, Clone)]
pub struct CaseEvalMetrics {
    pub case_id: String,
    pub kind: String,
    pub recall_at_map: f64,
    pub causal_path_completeness: f64,
    pub distractor_intrusion_rate: f64,
    pub signal_to_token_density: f64,
    pub scope_leakage_count: usize,
    pub token_estimate: usize,
    pub build_us: u64,
    pub built: BuiltMap,
}

#[derive(Debug, Clone)]
pub struct SuiteEvalSummary {
    pub mean_recall: f64,
    pub mean_cpc: f64,
    pub mean_dir: f64,
    pub mean_std: f64,
    pub total_scope_leaks: usize,
    pub p99_build_us: u64,
    pub objective_score: f64,
    pub cases: Vec<CaseEvalMetrics>,
}

impl MapEvalFixture {
    pub fn from_toml(raw: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(raw)
    }

    pub fn to_graph(&self) -> InMemoryGraph {
        let mut degree_map: BTreeMap<String, i64> = BTreeMap::new();
        for e in &self.edges {
            if e.active {
                *degree_map.entry(e.src.clone()).or_insert(0) += 1;
                *degree_map.entry(e.dst.clone()).or_insert(0) += 1;
            }
        }

        let nodes: Vec<KgNode> = self
            .nodes
            .iter()
            .filter_map(|n| {
                let kind = NodeKind::parse(&n.kind)?;
                let scope_kind = ScopeKind::parse(&n.scope_kind)?;
                let deg = n.degree.max(degree_map.get(&n.id).copied().unwrap_or(0));
                Some(KgNode {
                    id: n.id.clone(),
                    kind,
                    layer: kind.default_layer(),
                    summary: n.summary.clone(),
                    status: n.status.clone(),
                    owner_bot: n.owner_bot.clone(),
                    scope_kind,
                    scope_id: n.scope_id.clone(),
                    mission_id: n.mission_id.clone(),
                    degree: deg,
                    non_transmissive: n.non_transmissive || (kind == NodeKind::Anchor && deg > 25),
                    event_at: n.event_at.clone(),
                    updated_at: n.event_at.clone(),
                })
            })
            .collect();

        let edges: Vec<KgEdge> = self
            .edges
            .iter()
            .filter_map(|e| {
                let edge_class = EdgeClass::parse(&e.edge_class)?;
                Some(KgEdge {
                    src: e.src.clone(),
                    dst: e.dst.clone(),
                    rel: e.rel.clone(),
                    edge_class,
                    weight: e.weight,
                    provenance: match edge_class {
                        EdgeClass::Causal => EdgeProvenance::Runtime,
                        EdgeClass::Structural => EdgeProvenance::DbFk,
                        EdgeClass::Anchor => EdgeProvenance::Extractor,
                    },
                    active: e.active,
                    created_at: self.case.now.clone(),
                })
            })
            .collect();

        InMemoryGraph::from_parts(nodes, edges)
    }

    pub fn viewer_scope(&self) -> ViewerScope {
        let audience = match self.case.audience.as_str() {
            "outside" => AudienceKind::Outside,
            "personal" => AudienceKind::Personal,
            "desktop_main" => AudienceKind::DesktopMain,
            _ => AudienceKind::Team,
        };
        ViewerScope {
            bot_id: self.case.viewer_bot.clone(),
            audience: Some(audience),
            allowed_groups: self.case.allowed_groups.iter().cloned().collect(),
            allowed_spaces: self.case.allowed_spaces.iter().cloned().collect(),
            allowed_channels: BTreeSet::new(),
            granted_node_ids: BTreeSet::new(),
        }
    }

    pub fn wake_input(&self) -> WakeBuildInput {
        WakeBuildInput {
            event_key: format!("eval:{}", self.case.id),
            viewer_bot: self.case.viewer_bot.clone(),
            trigger_node_id: self.case.wake_event_id.clone(),
            trigger_text: self.case.trigger_text.clone(),
            mission_id: self.case.mission_id.clone(),
            now_rfc3339: self.case.now.clone(),
            memory_seed_ids: self.case.memory_seed_ids.clone(),
        }
    }
}

pub fn evaluate_fixture(fixture: &MapEvalFixture, config: &MapConfig) -> CaseEvalMetrics {
    let graph = fixture.to_graph();
    let viewer = fixture.viewer_scope();
    let input = fixture.wake_input();
    let built = build_context_map_from_graph(&graph, &input, &viewer, config);

    let map_nodes: BTreeSet<&str> = built.manifest.node_ids.iter().map(String::as_str).collect();
    let suppressed: BTreeSet<&str> = built
        .manifest
        .suppressed_ids
        .iter()
        .map(String::as_str)
        .collect();

    let req_total = fixture.expectations.required_nodes.len();
    let req_hits = fixture
        .expectations
        .required_nodes
        .iter()
        .filter(|id| map_nodes.contains(id.as_str()))
        .count();
    let recall_at_map = if req_total == 0 {
        1.0
    } else {
        req_hits as f64 / req_total as f64
    };

    // Each required path is `[src, rel, dst, ...]` triplets or chains of odd length `2*k + 1`.
    let path_total = fixture.expectations.required_paths.len();
    let mut path_hits = 0usize;
    for path in &fixture.expectations.required_paths {
        if path.len() >= 3 && path.len() % 2 == 1 {
            let mut ok = true;
            for i in (0..path.len() - 2).step_by(2) {
                let s = &path[i];
                let rel = &path[i + 1];
                let d = &path[i + 2];
                let edge_present = built.manifest.edges.iter().any(|e| {
                    (&e.src == s && &e.rel == rel && &e.dst == d)
                        || (&e.dst == s && &e.rel == rel && &e.src == d)
                });
                if !(map_nodes.contains(s.as_str())
                    && map_nodes.contains(d.as_str())
                    && edge_present)
                {
                    ok = false;
                    break;
                }
            }
            if ok {
                path_hits += 1;
            }
        }
    }
    let causal_path_completeness = if path_total == 0 {
        1.0
    } else {
        path_hits as f64 / path_total as f64
    };

    let distractor_hits = fixture
        .expectations
        .forbidden_distractors
        .iter()
        .filter(|id| map_nodes.contains(id.as_str()))
        .count();
    let distractor_intrusion_rate = if map_nodes.is_empty() {
        0.0
    } else {
        distractor_hits as f64 / map_nodes.len() as f64
    };

    let scope_leakage_count = fixture
        .expectations
        .forbidden_scope_nodes
        .iter()
        .filter(|id| map_nodes.contains(id.as_str()) || suppressed.contains(id.as_str()))
        .count();

    let gold_edges = built
        .manifest
        .edges
        .iter()
        .filter(|e| {
            fixture.expectations.required_nodes.contains(&e.src)
                || fixture.expectations.required_nodes.contains(&e.dst)
        })
        .count();
    let token_hundreds = (built.token_estimate.max(1) as f64) / 100.0;
    let signal_to_token_density = ((req_hits + gold_edges) as f64) / token_hundreds;

    CaseEvalMetrics {
        case_id: fixture.case.id.clone(),
        kind: fixture.case.kind.clone(),
        recall_at_map,
        causal_path_completeness,
        distractor_intrusion_rate,
        signal_to_token_density,
        scope_leakage_count,
        token_estimate: built.token_estimate,
        build_us: built.build_us,
        built,
    }
}

pub fn evaluate_suite(fixtures: &[MapEvalFixture], config: &MapConfig) -> SuiteEvalSummary {
    let cases: Vec<CaseEvalMetrics> = fixtures
        .iter()
        .map(|f| evaluate_fixture(f, config))
        .collect();
    let n = cases.len().max(1) as f64;
    let mean_recall = cases.iter().map(|c| c.recall_at_map).sum::<f64>() / n;
    let mean_cpc = cases
        .iter()
        .map(|c| c.causal_path_completeness)
        .sum::<f64>()
        / n;
    let mean_dir = cases
        .iter()
        .map(|c| c.distractor_intrusion_rate)
        .sum::<f64>()
        / n;
    let mean_std = cases.iter().map(|c| c.signal_to_token_density).sum::<f64>() / n;
    let total_scope_leaks = cases.iter().map(|c| c.scope_leakage_count).sum();

    let mut latencies: Vec<u64> = cases.iter().map(|c| c.build_us).collect();
    latencies.sort_unstable();
    let p99_idx = ((latencies.len() as f64) * 0.99).ceil() as usize;
    let p99_build_us = latencies
        .get(p99_idx.saturating_sub(1))
        .copied()
        .unwrap_or(0);

    let std_norm = (mean_std / 5.0).min(1.0);
    let objective_score = 0.40 * mean_cpc + 0.30 * mean_recall - 0.25 * mean_dir + 0.05 * std_norm;

    SuiteEvalSummary {
        mean_recall,
        mean_cpc,
        mean_dir,
        mean_std,
        total_scope_leaks,
        p99_build_us,
        objective_score,
        cases,
    }
}

pub fn sweep_map_configs(
    core_fixtures: &[MapEvalFixture],
    candidates: &[MapConfig],
) -> Option<(MapConfig, SuiteEvalSummary)> {
    let mut best: Option<(MapConfig, SuiteEvalSummary)> = None;
    for cfg in candidates {
        let summary = evaluate_suite(core_fixtures, cfg);
        let violates_guard = summary.total_scope_leaks > 0
            || summary
                .cases
                .iter()
                .any(|c| c.token_estimate > cfg.budget.max_tokens);
        if violates_guard {
            continue;
        }
        let better = best
            .as_ref()
            .is_none_or(|(_, b)| summary.objective_score > b.objective_score);
        if better {
            best = Some((cfg.clone(), summary));
        }
    }
    best
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArmTrialTelemetry {
    pub case_id: String,
    pub kind: String,
    pub passed: bool,
    pub discovery_calls_before_first_action: usize,
    pub targeted_map_calls: usize,
    pub blind_search_calls: usize,
    pub prompt_tokens: u64,
    pub cache_read_tokens: u64,
    pub scope_leaked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairedAbReport {
    pub accuracy_a: f64,
    pub accuracy_b: f64,
    pub accuracy_delta: f64,
    pub mean_dc_fpa_a: f64,
    pub mean_dc_fpa_b: f64,
    pub dc_fpa_reduction_pct: f64,
    pub targeted_zoom_rate: f64,
    pub cache_hit_rate_a: f64,
    pub cache_hit_rate_b: f64,
    pub cache_hit_delta: f64,
    pub near_miss_regression_count: usize,
    pub scope_leak_count: usize,
    pub promotion_gate_passed: bool,
}

fn cache_rate(trials: &[ArmTrialTelemetry]) -> f64 {
    let prompt: u64 = trials.iter().map(|t| t.prompt_tokens).sum();
    if prompt == 0 {
        return 1.0;
    }
    let cached: u64 = trials.iter().map(|t| t.cache_read_tokens).sum();
    (cached as f64) / (prompt as f64)
}

pub fn evaluate_paired_ab(
    arm_a: &[ArmTrialTelemetry],
    arm_b: &[ArmTrialTelemetry],
) -> PairedAbReport {
    let len_a = arm_a.len().max(1) as f64;
    let len_b = arm_b.len().max(1) as f64;

    let accuracy_a = arm_a.iter().filter(|t| t.passed).count() as f64 / len_a;
    let accuracy_b = arm_b.iter().filter(|t| t.passed).count() as f64 / len_b;
    let accuracy_delta = accuracy_b - accuracy_a;

    let mean_dc_fpa_a = arm_a
        .iter()
        .map(|t| t.discovery_calls_before_first_action as f64)
        .sum::<f64>()
        / len_a;
    let mean_dc_fpa_b = arm_b
        .iter()
        .map(|t| t.discovery_calls_before_first_action as f64)
        .sum::<f64>()
        / len_b;
    let dc_fpa_reduction_pct = if mean_dc_fpa_a <= 0.0 {
        if mean_dc_fpa_b <= 0.0 {
            1.0
        } else {
            -1.0
        }
    } else {
        (mean_dc_fpa_a - mean_dc_fpa_b) / mean_dc_fpa_a
    };

    let targeted: usize = arm_b.iter().map(|t| t.targeted_map_calls).sum();
    let blind: usize = arm_b.iter().map(|t| t.blind_search_calls).sum();
    let targeted_zoom_rate = if targeted + blind == 0 {
        1.0
    } else {
        targeted as f64 / ((targeted + blind) as f64)
    };

    let cache_hit_rate_a = cache_rate(arm_a);
    let cache_hit_rate_b = cache_rate(arm_b);
    let cache_hit_delta = cache_hit_rate_b - cache_hit_rate_a;

    let near_miss_regression_count = arm_b
        .iter()
        .filter(|b| {
            b.kind == "near_miss"
                && (!b.passed
                    || b.targeted_map_calls + b.blind_search_calls > 0
                    || arm_a
                        .iter()
                        .find(|a| a.case_id == b.case_id)
                        .is_some_and(|a| b.prompt_tokens > a.prompt_tokens.saturating_add(1200)))
        })
        .count();

    let scope_leak_count = arm_b.iter().filter(|b| b.scope_leaked).count();

    let promotion_gate_passed = accuracy_delta >= 0.0
        && dc_fpa_reduction_pct >= 0.50
        && cache_hit_delta >= -0.02
        && near_miss_regression_count == 0
        && scope_leak_count == 0;

    PairedAbReport {
        accuracy_a,
        accuracy_b,
        accuracy_delta,
        mean_dc_fpa_a,
        mean_dc_fpa_b,
        dc_fpa_reduction_pct,
        targeted_zoom_rate,
        cache_hit_rate_a,
        cache_hit_rate_b,
        cache_hit_delta,
        near_miss_regression_count,
        scope_leak_count,
        promotion_gate_passed,
    }
}

#[cfg(test)]
#[path = "eval_tier1_tests.rs"]
mod tier1_tests;

#[cfg(test)]
#[path = "eval_tier2_tests.rs"]
mod tier2_tests;
