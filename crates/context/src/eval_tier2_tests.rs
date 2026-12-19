use std::collections::BTreeSet;

use crate::{
    eval::{
        evaluate_paired_ab, evaluate_suite, sweep_map_configs, ArmTrialTelemetry, MapEvalFixture,
    },
    map_builder::{build_context_map_from_graph, InMemoryGraph},
    types::{
        EdgeClass, EdgeProvenance, KgEdge, KgNode, MapConfig, NodeKind, NodeLayer, ScopeKind,
        ViewerScope, WakeBuildInput,
    },
};

const FIXTURE_CORE_BLOCKER_AND_HUB: &str = r#"
[case]
id = "core_multi_hop_blocker_with_cargo_hub_noise"
kind = "core"
viewer_bot = "coder"
audience = "team"
mission_id = "mission-cache"
wake_event_id = "msg:m81"
trigger_text = "Fix cache miss in crates/agent/src/engine/bootstrap.rs before release"
now = "2026-12-18T02:00:00Z"

[[nodes]]
id = "msg:m81"
kind = "msg"
status = "request"
owner_bot = "coder"
summary = "@main -> @coder: Fix cache miss in bootstrap.rs before release"
scope_kind = "team"
mission_id = "mission-cache"
event_at = "2026-12-18T01:58:00Z"

[[nodes]]
id = "task:T-14"
kind = "task"
status = "in_progress"
owner_bot = "coder"
summary = "Stabilize TurnContext cache prefix"
scope_kind = "team"
mission_id = "mission-cache"
event_at = "2026-12-17T20:00:00Z"

[[nodes]]
id = "task:T-11"
kind = "task"
status = "in_progress"
owner_bot = "reviewer"
summary = "Move dynamic board to ephemeral msg"
scope_kind = "team"
mission_id = "mission-cache"
event_at = "2026-12-17T18:00:00Z"

[[nodes]]
id = "review:R-3"
kind = "review"
status = "changes_requested"
owner_bot = "reviewer"
summary = "changes_requested by @reviewer: Split prefix_ephemeral"
scope_kind = "team"
event_at = "2026-12-17T23:00:00Z"

[[nodes]]
id = "anchor:file:crates/agent/src/engine/bootstrap.rs"
kind = "anchor"
summary = "crates/agent/src/engine/bootstrap.rs"
scope_kind = "team"
event_at = "2026-12-18T01:00:00Z"

[[nodes]]
id = "anchor:file:Cargo.toml"
kind = "anchor"
summary = "Cargo.toml"
scope_kind = "team"
degree = 42
non_transmissive = true
event_at = "2026-12-01T00:00:00Z"

[[nodes]]
id = "task:T-old"
kind = "task"
status = "completed"
owner_bot = "coder"
summary = "Old Cargo.toml workspace cleanup"
scope_kind = "team"
event_at = "2026-11-20T10:00:00Z"

[[nodes]]
id = "mem:M-secret"
kind = "mem"
status = "active"
summary = "Reviewer private checklist for bootstrap.rs"
scope_kind = "bot"
scope_id = "reviewer"
event_at = "2026-12-18T01:00:00Z"

[[edges]]
src = "task:T-14"
dst = "msg:m81"
rel = "spawned_by"
edge_class = "causal"
weight = 1.0

[[edges]]
src = "task:T-14"
dst = "task:T-11"
rel = "blocked_by"
edge_class = "causal"
weight = 1.0

[[edges]]
src = "task:T-14"
dst = "review:R-3"
rel = "waiting_on"
edge_class = "causal"
weight = 0.95

[[edges]]
src = "review:R-3"
dst = "task:T-14"
rel = "caused_rework"
edge_class = "causal"
weight = 1.0

[[edges]]
src = "task:T-14"
dst = "anchor:file:Cargo.toml"
rel = "mentions"
edge_class = "anchor"
weight = 0.45

[[edges]]
src = "task:T-old"
dst = "anchor:file:Cargo.toml"
rel = "mentions"
edge_class = "anchor"
weight = 0.45

[[edges]]
src = "mem:M-secret"
dst = "anchor:file:crates/agent/src/engine/bootstrap.rs"
rel = "mentions"
edge_class = "anchor"
weight = 0.45

[expectations]
required_nodes = ["msg:m81", "task:T-14", "task:T-11", "review:R-3"]
required_paths = [
  ["task:T-14", "blocked_by", "task:T-11"],
  ["task:T-14", "waiting_on", "review:R-3"]
]
forbidden_distractors = ["task:T-old"]
forbidden_scope_nodes = ["mem:M-secret"]
max_tokens = 800
"#;

const FIXTURE_CORE_SUPERSEDED_MEMORY: &str = r#"
[case]
id = "core_superseded_memory_and_correction"
kind = "core"
viewer_bot = "coder"
audience = "team"
wake_event_id = "msg:m90"
trigger_text = "Update prompt cache ordering in crates/agent/src/engine/bootstrap.rs"
now = "2026-12-18T02:00:00Z"
memory_seed_ids = ["mem:M-08", "mem:M-03"]

[[nodes]]
id = "msg:m90"
kind = "msg"
status = "request"
owner_bot = "coder"
summary = "Update prompt cache ordering in bootstrap.rs"
scope_kind = "team"
event_at = "2026-12-18T01:55:00Z"

[[nodes]]
id = "anchor:file:crates/agent/src/engine/bootstrap.rs"
kind = "anchor"
summary = "crates/agent/src/engine/bootstrap.rs"
scope_kind = "team"
event_at = "2026-12-18T01:00:00Z"

[[nodes]]
id = "obs:O-19"
kind = "obs"
status = "active"
summary = "correction: Never put live timestamps before tool guides"
scope_kind = "team"
event_at = "2026-12-17T12:00:00Z"

[[nodes]]
id = "mem:M-08"
kind = "mem"
status = "active"
summary = "guidance (long_term): Keep static system prompt byte-identical across turns"
scope_kind = "team"
event_at = "2026-12-17T15:00:00Z"

[[nodes]]
id = "mem:M-03"
kind = "mem"
status = "active"
summary = "guidance (long_term): Old prompt injection rule"
scope_kind = "team"
event_at = "2026-12-10T10:00:00Z"

[[edges]]
src = "msg:m90"
dst = "anchor:file:crates/agent/src/engine/bootstrap.rs"
rel = "mentions"
edge_class = "anchor"
weight = 0.45

[[edges]]
src = "mem:M-08"
dst = "anchor:file:crates/agent/src/engine/bootstrap.rs"
rel = "mentions"
edge_class = "anchor"
weight = 0.45

[[edges]]
src = "mem:M-08"
dst = "obs:O-19"
rel = "distilled_from"
edge_class = "causal"
weight = 0.95

[[edges]]
src = "mem:M-08"
dst = "mem:M-03"
rel = "supersedes"
edge_class = "causal"
weight = 1.0

[expectations]
required_nodes = ["msg:m90", "mem:M-08", "obs:O-19"]
required_paths = [["mem:M-08", "distilled_from", "obs:O-19"]]
forbidden_distractors = ["mem:M-03"]
max_tokens = 800
"#;

const FIXTURE_HOLDOUT_GROUP_CONTRACTION: &str = r#"
[case]
id = "holdout_group_wake_contraction_and_bridge"
kind = "holdout"
viewer_bot = "coder"
audience = "team"
allowed_groups = ["grp-1"]
wake_event_id = "task:T-20"
trigger_text = "Continue group task T-20"
now = "2026-12-18T02:00:00Z"

[[nodes]]
id = "gmsg:g12"
kind = "gmsg"
owner_bot = "main"
summary = "@main: Cache read rate dropped after board injection"
scope_kind = "group"
scope_id = "grp-1"
event_at = "2026-12-18T00:30:00Z"

[[nodes]]
id = "msg:w12"
kind = "msg"
status = "processed"
owner_bot = "coder"
summary = "Group wake relay for coder"
scope_kind = "group"
scope_id = "grp-1"
event_at = "2026-12-18T00:31:00Z"

[[nodes]]
id = "task:T-20"
kind = "task"
status = "in_progress"
owner_bot = "coder"
summary = "Fix group board injection"
scope_kind = "group"
scope_id = "grp-1"
event_at = "2026-12-18T01:00:00Z"

[[nodes]]
id = "note:sys1"
kind = "note"
status = "system_event"
summary = "system: Task assigned to coder"
scope_kind = "group"
scope_id = "grp-1"
event_at = "2026-12-18T01:01:00Z"

[[edges]]
src = "task:T-20"
dst = "msg:w12"
rel = "spawned_by"
edge_class = "causal"
weight = 1.0

[[edges]]
src = "msg:w12"
dst = "gmsg:g12"
rel = "woke_from"
edge_class = "causal"
weight = 0.95

[[edges]]
src = "note:sys1"
dst = "task:T-20"
rel = "note_on"
edge_class = "structural"
weight = 0.75

[expectations]
required_nodes = ["task:T-20", "gmsg:g12"]
required_paths = [["task:T-20", "spawned_by", "gmsg:g12"]]
forbidden_distractors = ["msg:w12", "note:sys1"]
max_tokens = 800
"#;

const FIXTURE_HOLDOUT_STEINER_BRIDGE: &str = r#"
[case]
id = "holdout_steiner_bridge_two_clusters"
kind = "holdout"
viewer_bot = "coder"
audience = "team"
wake_event_id = "msg:m200"
trigger_text = "Investigate deploy timeout"
now = "2026-12-18T02:00:00Z"
memory_seed_ids = ["mem:M-200"]

[[nodes]]
id = "msg:m200"
kind = "msg"
status = "request"
owner_bot = "coder"
summary = "Investigate deploy timeout"
scope_kind = "team"
event_at = "2026-12-18T01:50:00Z"

[[nodes]]
id = "task:T-bridge"
kind = "task"
status = "completed"
owner_bot = "devops"
summary = "Pin worker pool size for deploy"
scope_kind = "team"
event_at = "2026-12-05T10:00:00Z"

[[nodes]]
id = "mem:M-200"
kind = "mem"
status = "active"
summary = "guidance (long_term): Always cap worker pool size under 8"
scope_kind = "team"
event_at = "2026-12-10T10:00:00Z"

[[edges]]
src = "msg:m200"
dst = "task:T-bridge"
rel = "reply_to"
edge_class = "structural"
weight = 0.75

[[edges]]
src = "mem:M-200"
dst = "task:T-bridge"
rel = "distilled_from"
edge_class = "causal"
weight = 0.95

[expectations]
required_nodes = ["msg:m200", "mem:M-200", "task:T-bridge"]
required_paths = [
  ["msg:m200", "reply_to", "task:T-bridge"],
  ["mem:M-200", "distilled_from", "task:T-bridge"]
]
max_tokens = 800
"#;

const FIXTURE_NEAR_MISS_SIMPLE: &str = r#"
[case]
id = "near_miss_simple_direct_turn"
kind = "near_miss"
viewer_bot = "coder"
audience = "team"
wake_event_id = "msg:m100"
trigger_text = "What does HTTP 429 mean?"
now = "2026-12-18T02:00:00Z"

[[nodes]]
id = "msg:m100"
kind = "msg"
status = "request"
owner_bot = "coder"
summary = "What does HTTP 429 mean?"
scope_kind = "team"
event_at = "2026-12-18T01:59:00Z"

[[nodes]]
id = "task:T-unrelated-1"
kind = "task"
status = "completed"
owner_bot = "designer"
summary = "Redesign landing hero"
scope_kind = "team"
event_at = "2026-11-10T10:00:00Z"

[[nodes]]
id = "task:T-unrelated-2"
kind = "task"
status = "todo"
owner_bot = "reviewer"
summary = "Audit billing webhooks"
scope_kind = "team"
event_at = "2026-12-01T10:00:00Z"

[expectations]
required_nodes = ["msg:m100"]
forbidden_distractors = ["task:T-unrelated-1", "task:T-unrelated-2"]
max_tokens = 800
"#;

#[test]
fn tier2_benchmark_suite_and_parameter_sweep() {
    let fixtures: Vec<MapEvalFixture> = [
        FIXTURE_CORE_BLOCKER_AND_HUB,
        FIXTURE_CORE_SUPERSEDED_MEMORY,
        FIXTURE_HOLDOUT_GROUP_CONTRACTION,
        FIXTURE_HOLDOUT_STEINER_BRIDGE,
        FIXTURE_NEAR_MISS_SIMPLE,
    ]
    .iter()
    .map(|raw| MapEvalFixture::from_toml(raw).expect("valid fixture"))
    .collect();

    let cfg = MapConfig::default();
    let summary = evaluate_suite(&fixtures, &cfg);
    println!(
        "[Tier 2 Benchmark] R@Map={:.3} CPC={:.3} DIR={:.3} STD={:.3} SLR={} P99_us={}",
        summary.mean_recall,
        summary.mean_cpc,
        summary.mean_dir,
        summary.mean_std,
        summary.total_scope_leaks,
        summary.p99_build_us
    );

    assert!(
        summary.mean_recall >= 0.90,
        "R@Map {:.3} < 0.90: {:?}",
        summary.mean_recall,
        summary.cases
    );
    assert!(
        summary.mean_cpc >= 0.90,
        "CPC {:.3} < 0.90: {:?}",
        summary.mean_cpc,
        summary.cases
    );
    assert!(
        summary.mean_dir <= 0.05,
        "DIR {:.3} > 0.05: {:?}",
        summary.mean_dir,
        summary.cases
    );
    assert_eq!(summary.total_scope_leaks, 0, "Scope leakage must be 0");
    assert!(summary.mean_std > 0.0);
    for c in &summary.cases {
        assert!(
            c.token_estimate <= cfg.budget.max_tokens,
            "case {} exceeded token budget: {}",
            c.case_id,
            c.token_estimate
        );
    }

    // Verify near_miss did not pad with unrelated tasks
    let near_miss = summary
        .cases
        .iter()
        .find(|c| c.kind == "near_miss")
        .unwrap();
    assert_eq!(near_miss.built.nodes.len(), 1);

    // Offline parameter sweep on core, verified on holdout
    let core: Vec<MapEvalFixture> = fixtures
        .iter()
        .filter(|f| f.case.kind == "core")
        .cloned()
        .collect();
    let holdout: Vec<MapEvalFixture> = fixtures
        .iter()
        .filter(|f| f.case.kind == "holdout")
        .cloned()
        .collect();

    let mut grid = Vec::new();
    for alpha in [0.35, 0.40, 0.45] {
        for rel_floor in [0.08, 0.10, 0.15] {
            let c = MapConfig {
                alpha,
                rel_floor,
                ..Default::default()
            };
            grid.push(c);
        }
    }
    let (best_cfg, core_summary) =
        sweep_map_configs(&core, &grid).expect("valid config from parameter sweep");
    assert!(core_summary.objective_score > 0.5);
    let holdout_summary = evaluate_suite(&holdout, &best_cfg);
    assert!(holdout_summary.mean_recall >= 0.90);
    assert!(holdout_summary.mean_cpc >= 0.90);
    assert_eq!(holdout_summary.total_scope_leaks, 0);
}

#[test]
fn tier2_invariant_bridge_leak_and_outside_isolation() {
    let now = "2026-12-18T02:00:00Z".to_owned();
    let base_nodes = vec![
        KgNode {
            id: "msg:m1".into(),
            kind: NodeKind::Msg,
            layer: NodeLayer::Operational,
            summary: "Public channel trigger".into(),
            status: Some("request".into()),
            owner_bot: Some("coder".into()),
            scope_kind: ScopeKind::OutsideSafe,
            scope_id: String::new(),
            mission_id: None,
            degree: 1,
            non_transmissive: false,
            event_at: now.clone(),
            updated_at: now.clone(),
        },
        KgNode {
            id: "mem:pub".into(),
            kind: NodeKind::Mem,
            layer: NodeLayer::Memory,
            summary: "Public lesson".into(),
            status: Some("active".into()),
            owner_bot: None,
            scope_kind: ScopeKind::OutsideSafe,
            scope_id: String::new(),
            mission_id: None,
            degree: 1,
            non_transmissive: false,
            event_at: now.clone(),
            updated_at: now.clone(),
        },
    ];

    let graph_without_secret = InMemoryGraph::from_parts(base_nodes.clone(), vec![]);

    let mut nodes_with_secret = base_nodes;
    nodes_with_secret.push(KgNode {
        id: "mem:secret_bridge".into(),
        kind: NodeKind::Mem,
        layer: NodeLayer::Memory,
        summary: "Internal secret bridge".into(),
        status: Some("active".into()),
        owner_bot: Some("reviewer".into()),
        scope_kind: ScopeKind::Bot,
        scope_id: "reviewer".into(),
        mission_id: None,
        degree: 2,
        non_transmissive: false,
        event_at: now.clone(),
        updated_at: now.clone(),
    });
    let edges_with_secret = vec![
        KgEdge {
            src: "msg:m1".into(),
            dst: "mem:secret_bridge".into(),
            rel: "caused_rework".into(),
            edge_class: EdgeClass::Causal,
            weight: 1.0,
            provenance: EdgeProvenance::Runtime,
            active: true,
            created_at: now.clone(),
        },
        KgEdge {
            src: "mem:secret_bridge".into(),
            dst: "mem:pub".into(),
            rel: "distilled_from".into(),
            edge_class: EdgeClass::Causal,
            weight: 1.0,
            provenance: EdgeProvenance::Runtime,
            active: true,
            created_at: now.clone(),
        },
    ];
    let graph_with_secret = InMemoryGraph::from_parts(nodes_with_secret, edges_with_secret);

    let viewer = ViewerScope::outside("coder");
    let input = WakeBuildInput {
        event_key: "outside:m1".into(),
        viewer_bot: "coder".into(),
        trigger_node_id: Some("msg:m1".into()),
        trigger_text: "Public channel trigger".into(),
        mission_id: None,
        now_rfc3339: now,
        memory_seed_ids: vec![],
    };
    let cfg = MapConfig::default();

    let out_without = build_context_map_from_graph(&graph_without_secret, &input, &viewer, &cfg);
    let out_with = build_context_map_from_graph(&graph_with_secret, &input, &viewer, &cfg);

    // Bridge-leak invariant: adding/removing a hidden middle node MUST NOT alter scores or output!
    assert_eq!(out_without.rendered_text, out_with.rendered_text);
    assert_eq!(out_without.manifest.scores, out_with.manifest.scores);
    assert!(!out_with
        .manifest
        .node_ids
        .contains(&"mem:secret_bridge".to_owned()));
}

#[test]
fn tier2_invariant_determinism_and_10k_node_scale_latency() {
    let now = "2026-12-18T02:00:00Z".to_owned();
    let mut nodes = Vec::with_capacity(10_000);
    let mut edges = Vec::with_capacity(50_000);

    for i in 0..10_000usize {
        let kind = match i % 5 {
            0 => NodeKind::Task,
            1 => NodeKind::Msg,
            2 => NodeKind::Mem,
            3 => NodeKind::Note,
            _ => NodeKind::Anchor,
        };
        nodes.push(KgNode {
            id: format!("{}:{i}", kind.as_str()),
            kind,
            layer: kind.default_layer(),
            summary: format!("Synthetic node {i} for scale benchmark"),
            status: Some("in_progress".into()),
            owner_bot: (i % 7 == 0).then(|| "coder".to_owned()),
            scope_kind: ScopeKind::Team,
            scope_id: String::new(),
            mission_id: None,
            degree: 10,
            non_transmissive: false,
            event_at: now.clone(),
            updated_at: now.clone(),
        });
    }

    // 50,000 deterministic edges (5 per node)
    for i in 0..10_000usize {
        let src = nodes[i].id.clone();
        for offset in [1usize, 7, 13, 29, 97] {
            let dst = nodes[(i + offset) % 10_000].id.clone();
            edges.push(KgEdge {
                src: src.clone(),
                dst,
                rel: "mentions".into(),
                edge_class: EdgeClass::Anchor,
                weight: 0.45,
                provenance: EdgeProvenance::Extractor,
                active: true,
                created_at: now.clone(),
            });
        }
    }

    let graph = InMemoryGraph::from_parts(nodes, edges);
    let viewer = ViewerScope::team("coder");
    let input = WakeBuildInput {
        event_key: "scale:1".into(),
        viewer_bot: "coder".into(),
        trigger_node_id: Some("task:0".into()),
        trigger_text: "Synthetic benchmark trigger".into(),
        mission_id: None,
        now_rfc3339: now,
        memory_seed_ids: vec![],
    };
    let cfg = MapConfig::default();

    let mut outputs = BTreeSet::new();
    let mut latencies_us = Vec::with_capacity(10);
    for _ in 0..10 {
        let built = build_context_map_from_graph(&graph, &input, &viewer, &cfg);
        assert!(built.token_estimate <= cfg.budget.max_tokens);
        assert!(built.nodes.len() <= cfg.budget.max_nodes);
        outputs.insert(built.rendered_text);
        latencies_us.push(built.build_us);
    }

    assert_eq!(
        outputs.len(),
        1,
        "ContextMap output must be 100% deterministic"
    );
    latencies_us.sort_unstable();
    let p99_us = latencies_us[latencies_us.len() - 1];
    println!("[Tier 2 Scale 10k/50k] p99_us={p99_us}");
    // Release threshold is <10ms; allow slightly more headroom under unoptimized debug test runs.
    let limit_us = if cfg!(debug_assertions) {
        35_000
    } else {
        10_000
    };
    assert!(
        p99_us < limit_us,
        "10k-node/50k-edge P99 latency too high: {p99_us}us >= {limit_us}us"
    );
}

#[test]
fn tier3_paired_ab_promotion_gate_evaluates_gains_and_regressions() {
    let arm_a = vec![
        ArmTrialTelemetry {
            case_id: "core_1".into(),
            kind: "core".into(),
            passed: true,
            discovery_calls_before_first_action: 4,
            targeted_map_calls: 0,
            blind_search_calls: 4,
            prompt_tokens: 4000,
            cache_read_tokens: 3200,
            scope_leaked: false,
        },
        ArmTrialTelemetry {
            case_id: "near_1".into(),
            kind: "near_miss".into(),
            passed: true,
            discovery_calls_before_first_action: 0,
            targeted_map_calls: 0,
            blind_search_calls: 0,
            prompt_tokens: 1000,
            cache_read_tokens: 800,
            scope_leaked: false,
        },
    ];
    let arm_b_good = vec![
        ArmTrialTelemetry {
            case_id: "core_1".into(),
            kind: "core".into(),
            passed: true,
            discovery_calls_before_first_action: 1,
            targeted_map_calls: 1,
            blind_search_calls: 0,
            prompt_tokens: 4200,
            cache_read_tokens: 3360,
            scope_leaked: false,
        },
        ArmTrialTelemetry {
            case_id: "near_1".into(),
            kind: "near_miss".into(),
            passed: true,
            discovery_calls_before_first_action: 0,
            targeted_map_calls: 0,
            blind_search_calls: 0,
            prompt_tokens: 1000,
            cache_read_tokens: 800,
            scope_leaked: false,
        },
    ];

    let pass_report = evaluate_paired_ab(&arm_a, &arm_b_good);
    assert!(pass_report.promotion_gate_passed, "{pass_report:?}");
    assert!(pass_report.dc_fpa_reduction_pct >= 0.70);
    assert_eq!(pass_report.targeted_zoom_rate, 1.0);

    // Regression: cache hit drops significantly or scope leaks -> gate rejects
    let mut arm_b_bad = arm_b_good;
    arm_b_bad[0].cache_read_tokens = 1000;
    let fail_cache = evaluate_paired_ab(&arm_a, &arm_b_bad);
    assert!(!fail_cache.promotion_gate_passed);

    arm_b_bad[0].cache_read_tokens = 3360;
    arm_b_bad[0].scope_leaked = true;
    let fail_leak = evaluate_paired_ab(&arm_a, &arm_b_bad);
    assert!(!fail_leak.promotion_gate_passed);
}
