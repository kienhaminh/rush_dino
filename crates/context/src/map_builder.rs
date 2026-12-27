use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    fmt::Write as _,
    sync::{Arc, Mutex, OnceLock},
    time::Instant,
};

use chrono::{DateTime, Utc};
use sqlx::{Row, SqlitePool};

use rushdino_common::Result;

use crate::{
    extractor::AnchorExtractor,
    types::{
        mem_node_id, wait_node_id, BuiltMap, EdgeClass, EdgeProvenance, KgEdge, KgNode, MapConfig,
        MapManifest, MapSelectedEdge, MapSelectedNode, NodeKind, NodeLayer, ScopeKind, ViewerScope,
        WakeBuildInput, ALGO_VERSION,
    },
};

#[derive(Debug, Clone)]
pub(crate) struct DirectedTransition {
    pub(crate) neighbor_id: String,
    pub(crate) rel: String,
    pub(crate) edge_class: EdgeClass,
    pub(crate) weight: f64,
    pub(crate) is_forward: bool,
}

#[derive(Debug, Clone, Default)]
pub struct InMemoryGraph {
    nodes: BTreeMap<String, KgNode>,
    raw_edges: Vec<KgEdge>,
    adj: BTreeMap<String, Vec<DirectedTransition>>,
}

impl InMemoryGraph {
    pub fn from_parts(nodes: Vec<KgNode>, edges: Vec<KgEdge>) -> Self {
        let mut node_map = BTreeMap::new();
        for n in nodes {
            node_map.insert(n.id.clone(), n);
        }

        let mut adj: BTreeMap<String, Vec<DirectedTransition>> = BTreeMap::new();
        let mut active_edges = Vec::new();
        for e in edges {
            if !e.active || !node_map.contains_key(&e.src) || !node_map.contains_key(&e.dst) {
                continue;
            }
            adj.entry(e.src.clone())
                .or_default()
                .push(DirectedTransition {
                    neighbor_id: e.dst.clone(),
                    rel: e.rel.clone(),
                    edge_class: e.edge_class,
                    weight: e.weight,
                    is_forward: true,
                });
            adj.entry(e.dst.clone())
                .or_default()
                .push(DirectedTransition {
                    neighbor_id: e.src.clone(),
                    rel: e.rel.clone(),
                    edge_class: e.edge_class,
                    weight: e.weight * 0.90,
                    is_forward: false,
                });
            active_edges.push(e);
        }

        for list in adj.values_mut() {
            list.sort_by(|a, b| {
                a.neighbor_id
                    .cmp(&b.neighbor_id)
                    .then_with(|| a.rel.cmp(&b.rel))
                    .then_with(|| b.is_forward.cmp(&a.is_forward))
            });
        }

        Self {
            nodes: node_map,
            raw_edges: active_edges,
            adj,
        }
    }

    pub async fn load_from_pool(pool: &SqlitePool) -> Result<Self> {
        let node_rows = sqlx::query(
            "SELECT id, kind, layer, summary, status, owner_bot, scope_kind, scope_id,
                    mission_id, degree, non_transmissive, event_at, updated_at
             FROM kg_nodes",
        )
        .fetch_all(pool)
        .await?;

        let mut nodes = Vec::with_capacity(node_rows.len());
        for row in node_rows {
            let kind_raw: String = row.try_get("kind")?;
            let layer_raw: String = row.try_get("layer")?;
            let scope_raw: String = row.try_get("scope_kind")?;
            let Some(kind) = NodeKind::parse(&kind_raw) else {
                continue;
            };
            let Some(layer) = NodeLayer::parse(&layer_raw) else {
                continue;
            };
            let Some(scope_kind) = ScopeKind::parse(&scope_raw) else {
                continue;
            };
            nodes.push(KgNode {
                id: row.try_get("id")?,
                kind,
                layer,
                summary: row.try_get("summary")?,
                status: row.try_get("status")?,
                owner_bot: row.try_get("owner_bot")?,
                scope_kind,
                scope_id: row.try_get("scope_id")?,
                mission_id: row.try_get("mission_id")?,
                degree: row.try_get("degree")?,
                non_transmissive: row.try_get::<i64, _>("non_transmissive")? == 1,
                event_at: row.try_get("event_at")?,
                updated_at: row.try_get("updated_at")?,
            });
        }

        let edge_rows = sqlx::query(
            "SELECT src, dst, rel, edge_class, weight, provenance, active, created_at
             FROM kg_edges
             WHERE active = 1",
        )
        .fetch_all(pool)
        .await?;

        let mut edges = Vec::with_capacity(edge_rows.len());
        for row in edge_rows {
            let class_raw: String = row.try_get("edge_class")?;
            let prov_raw: String = row.try_get("provenance")?;
            let Some(edge_class) = EdgeClass::parse(&class_raw) else {
                continue;
            };
            let Some(provenance) = EdgeProvenance::parse(&prov_raw) else {
                continue;
            };
            edges.push(KgEdge {
                src: row.try_get("src")?,
                dst: row.try_get("dst")?,
                rel: row.try_get("rel")?,
                edge_class,
                weight: row.try_get("weight")?,
                provenance,
                active: row.try_get::<i64, _>("active")? == 1,
                created_at: row.try_get("created_at")?,
            });
        }

        Ok(Self::from_parts(nodes, edges))
    }

    pub async fn load_cached(pool: &SqlitePool) -> Result<Arc<Self>> {
        type GraphCache = Mutex<HashMap<String, (i64, Arc<InMemoryGraph>)>>;
        static CACHE: OnceLock<GraphCache> = OnceLock::new();

        let db_file: Option<String> = sqlx::query("PRAGMA database_list")
            .fetch_all(pool)
            .await?
            .into_iter()
            .find_map(|row| {
                let name: String = row.try_get("name").ok()?;
                (name == "main")
                    .then(|| row.try_get::<String, _>("file").ok())
                    .flatten()
            });
        let Some(db_file) = db_file.filter(|f| !f.is_empty()) else {
            return Ok(Arc::new(Self::load_from_pool(pool).await?));
        };
        let version: Option<i64> = sqlx::query_scalar("SELECT version FROM kg_meta WHERE id = 1")
            .fetch_optional(pool)
            .await
            .ok()
            .flatten();
        let Some(version) = version else {
            return Ok(Arc::new(Self::load_from_pool(pool).await?));
        };

        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        if let Ok(guard) = cache.lock() {
            if let Some((cached_version, graph)) = guard.get(&db_file) {
                if *cached_version == version {
                    return Ok(Arc::clone(graph));
                }
            }
        }

        let loaded = Arc::new(Self::load_from_pool(pool).await?);
        if let Ok(mut guard) = cache.lock() {
            if guard.len() > 16 {
                guard.clear();
            }
            guard.insert(db_file, (version, Arc::clone(&loaded)));
        }
        Ok(loaded)
    }

    pub fn node(&self, id: &str) -> Option<&KgNode> {
        self.nodes.get(id)
    }

    pub fn nodes(&self) -> impl Iterator<Item = &KgNode> {
        self.nodes.values()
    }

    pub fn active_edges(&self) -> &[KgEdge] {
        &self.raw_edges
    }

    pub(crate) fn neighbors(&self, id: &str) -> &[DirectedTransition] {
        self.adj.get(id).map(Vec::as_slice).unwrap_or(&[])
    }
}

pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let words = text.split_whitespace().count();
    let char_est = text.chars().count().div_ceil(4);
    words.max(char_est)
}

fn parse_time(ts: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(ts)
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

fn age_hours(node: &KgNode, now: DateTime<Utc>) -> f64 {
    let Some(ev) = parse_time(&node.event_at) else {
        return 0.0;
    };
    let secs = (now - ev).num_seconds().max(0) as f64;
    secs / 3600.0
}

fn is_active_status(status: Option<&str>) -> bool {
    matches!(
        status,
        Some(
            "in_progress"
                | "needs_you"
                | "waiting"
                | "overdue"
                | "changes_requested"
                | "active"
                | "ready"
        )
    )
}

fn lifecycle_multiplier(node: &KgNode, direct_causal_to_seed: bool, now: DateTime<Utc>) -> f64 {
    match node.status.as_deref() {
        None => 1.0,
        Some(
            "in_progress" | "needs_you" | "waiting" | "overdue" | "changes_requested" | "active"
            | "ready" | "request" | "handoff" | "question" | "blocker" | "deliverable"
            | "review_request" | "comment",
        ) => 1.0,
        Some("todo" | "backlog" | "pending") => 0.70,
        Some("completed" | "approved" | "processed" | "resumed") => {
            let hours = age_hours(node, now);
            if hours <= 48.0 {
                if direct_causal_to_seed {
                    0.85
                } else {
                    0.45
                }
            } else if direct_causal_to_seed {
                0.40
            } else {
                0.05
            }
        }
        Some("cancelled" | "superseded" | "retired" | "deleted" | "failed" | "system_event") => 0.0,
        Some(_) => 0.75,
    }
}

fn time_decay(node: &KgNode, now: DateTime<Utc>) -> f64 {
    let half_life_hours = match node.kind {
        NodeKind::Msg | NodeKind::Gmsg | NodeKind::Note => Some(18.0),
        NodeKind::Task => {
            if is_active_status(node.status.as_deref()) {
                None
            } else {
                Some(72.0)
            }
        }
        NodeKind::Review | NodeKind::Wait | NodeKind::Handoff => {
            if is_active_status(node.status.as_deref()) {
                None
            } else {
                Some(72.0)
            }
        }
        NodeKind::Obs => Some(14.0 * 24.0),
        NodeKind::Mem => {
            if node.summary.contains("(long_term)") || node.summary.starts_with("guidance") {
                Some(60.0 * 24.0)
            } else {
                Some(14.0 * 24.0)
            }
        }
        NodeKind::Bot | NodeKind::Anchor => None,
    };
    let Some(h) = half_life_hours else {
        return 1.0;
    };
    let age = age_hours(node, now);
    (-(std::f64::consts::LN_2 / h) * age).exp()
}

fn idf_weight(node: &KgNode) -> f64 {
    if node.kind == NodeKind::Anchor {
        let deg = node.degree.max(0) as f64;
        1.0 / (std::f64::consts::E + deg).ln()
    } else {
        1.0
    }
}

fn metapath_allowed(
    curr: &KgNode,
    incoming_rel: Option<&str>,
    edge: &DirectedTransition,
    next: &KgNode,
    anchor_hops: u8,
    hub_degree_cap: i64,
) -> bool {
    if curr.kind == NodeKind::Anchor && (curr.non_transmissive || curr.degree > hub_degree_cap) {
        return false;
    }
    if next.kind == NodeKind::Anchor && anchor_hops >= 1 {
        // Allow entering at most 1 anchor bridge hop along a path (node -> anchor -> node).
        return false;
    }
    if curr.kind == NodeKind::Bot {
        // Block `task -> bot -> unrelated_task` traversal.
        if edge.rel == "assigned_to" && !edge.is_forward {
            let causal_entry = matches!(incoming_rel, Some("waiting_on" | "blocked_by"));
            if !causal_entry {
                return false;
            }
        }
        if incoming_rel == Some("assigned_to") && edge.rel != "waiting_on" {
            return false;
        }
    }
    edge.rel != "in_context"
}

fn tokenize_query(text: &str) -> BTreeSet<String> {
    let lower = if text.is_ascii() {
        text.to_ascii_lowercase()
    } else {
        text.to_lowercase()
    };
    lower
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|w| w.chars().count() >= 3)
        .map(str::to_owned)
        .collect()
}

fn fallback_memory_seeds(
    graph: &InMemoryGraph,
    trigger_text: &str,
    viewer: &ViewerScope,
) -> Vec<String> {
    let query_terms = tokenize_query(trigger_text);
    if query_terms.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(usize, String)> = Vec::new();
    for node in graph.nodes() {
        if node.kind != NodeKind::Mem || !viewer.is_visible(node) {
            continue;
        }
        if !matches!(node.status.as_deref(), None | Some("active")) {
            continue;
        }
        let doc_terms = tokenize_query(&node.summary);
        let hits = query_terms.intersection(&doc_terms).count();
        if hits > 0 {
            scored.push((hits, node.id.clone()));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    scored.into_iter().take(3).map(|(_, id)| id).collect()
}

fn build_seed_vector(
    graph: &InMemoryGraph,
    input: &WakeBuildInput,
    viewer: &ViewerScope,
) -> BTreeMap<String, f64> {
    let mut raw: BTreeMap<String, f64> = BTreeMap::new();

    // 1. Trigger (0.45): trigger node (0.30) + hard anchors extracted from trigger text (0.15)
    let extractor = AnchorExtractor::default();
    let trigger_anchors: Vec<String> = extractor
        .extract(&input.trigger_text, &[])
        .into_iter()
        .filter_map(|a| {
            graph
                .node(&a.id)
                .filter(|n| viewer.is_visible(n))
                .map(|_| a.id)
        })
        .collect();

    if let Some(trigger_id) = input
        .trigger_node_id
        .as_deref()
        .filter(|id| graph.node(id).is_some_and(|n| viewer.is_visible(n)))
    {
        if trigger_anchors.is_empty() {
            *raw.entry(trigger_id.to_owned()).or_insert(0.0) += 0.45;
        } else {
            *raw.entry(trigger_id.to_owned()).or_insert(0.0) += 0.30;
            let share = 0.15 / (trigger_anchors.len() as f64);
            for aid in trigger_anchors {
                *raw.entry(aid).or_insert(0.0) += share;
            }
        }
    } else if !trigger_anchors.is_empty() {
        let share = 0.45 / (trigger_anchors.len() as f64);
        for aid in trigger_anchors {
            *raw.entry(aid).or_insert(0.0) += share;
        }
    }

    // 2. Active board work and recent teammate messages for viewer_bot (0.35)
    let mut active_seeds: Vec<&KgNode> = graph
        .nodes()
        .filter(|n| {
            n.owner_bot.as_deref() == Some(input.viewer_bot.as_str())
                && viewer.is_visible(n)
                && ((n.kind == NodeKind::Task
                    && matches!(n.status.as_deref(), Some("in_progress" | "needs_you")))
                    || (n.kind == NodeKind::Msg
                        && n.scope_kind == ScopeKind::Team
                        && !n.summary.starts_with("@operator -> ")
                        && matches!(
                            n.status.as_deref(),
                            None | Some(
                                "request"
                                    | "handoff"
                                    | "question"
                                    | "blocker"
                                    | "deliverable"
                                    | "review_request"
                                    | "comment"
                                    | "pending"
                            )
                        )))
        })
        .collect();
    active_seeds.sort_by(|a, b| b.event_at.cmp(&a.event_at).then_with(|| a.id.cmp(&b.id)));
    active_seeds.truncate(6);

    if !active_seeds.is_empty() {
        let share = 0.35 / (active_seeds.len() as f64);
        for t in active_seeds {
            *raw.entry(t.id.clone()).or_insert(0.0) += share;
        }
    }

    // 3. Memory seeds (0.20)
    let mem_ids: Vec<String> = if input.memory_seed_ids.is_empty() {
        fallback_memory_seeds(graph, &input.trigger_text, viewer)
    } else {
        input
            .memory_seed_ids
            .iter()
            .filter(|id| graph.node(id).is_some_and(|n| viewer.is_visible(n)))
            .cloned()
            .collect()
    };
    if !mem_ids.is_empty() {
        let share = 0.20 / (mem_ids.len() as f64);
        for mid in mem_ids {
            *raw.entry(mid).or_insert(0.0) += share;
        }
    }

    let sum: f64 = raw.values().sum();
    if sum > 0.0 {
        for v in raw.values_mut() {
            *v /= sum;
        }
    }
    raw
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct PushState {
    node_id: String,
    hop: u8,
    anchor_hops: u8,
    incoming_rel: Option<String>,
}

fn find_steiner_bridges(
    graph: &InMemoryGraph,
    selected: &BTreeSet<String>,
    visited: &BTreeSet<String>,
    viewer: &ViewerScope,
    max_bridges: usize,
) -> Vec<String> {
    if selected.len() <= 1 || max_bridges == 0 {
        return Vec::new();
    }

    // Compute connected components on `selected` using active edges in `graph`.
    let mut comp_of: BTreeMap<String, usize> = BTreeMap::new();
    let mut comp_idx = 0usize;
    for start in selected {
        if comp_of.contains_key(start) {
            continue;
        }
        let mut q = VecDeque::new();
        q.push_back(start.clone());
        comp_of.insert(start.clone(), comp_idx);
        while let Some(u) = q.pop_front() {
            if let Some(edges) = graph.adj.get(&u) {
                for e in edges {
                    if selected.contains(&e.neighbor_id) && !comp_of.contains_key(&e.neighbor_id) {
                        comp_of.insert(e.neighbor_id.clone(), comp_idx);
                        q.push_back(e.neighbor_id.clone());
                    }
                }
            }
        }
        comp_idx += 1;
    }

    if comp_idx <= 1 {
        return Vec::new();
    }

    let mut bridges = Vec::new();
    let mut bridge_set = BTreeSet::new();

    // BFS up to 2 hops from each component across visited+visible nodes to locate 1-hop or 2-hop bridges.
    for start in selected {
        if bridges.len() >= max_bridges {
            break;
        }
        let start_comp = comp_of[start];
        let mut parent: BTreeMap<String, String> = BTreeMap::new();
        let mut depth: BTreeMap<String, u8> = BTreeMap::new();
        let mut q = VecDeque::new();
        q.push_back(start.clone());
        depth.insert(start.clone(), 0);

        while let Some(u) = q.pop_front() {
            let d = depth[&u];
            if d >= 2 {
                continue;
            }
            let Some(edges) = graph.adj.get(&u) else {
                continue;
            };
            for e in edges {
                let Some(v_node) = graph.node(&e.neighbor_id) else {
                    continue;
                };
                if !viewer.is_visible(v_node) || !visited.contains(&e.neighbor_id) {
                    continue;
                }
                if v_node.kind == NodeKind::Anchor && v_node.non_transmissive {
                    continue;
                }
                if let Some(&target_comp) = comp_of.get(&e.neighbor_id) {
                    if target_comp != start_comp && u != *start {
                        // Found bridge node `u` (or path back to `start`)
                        let mut cur = u.clone();
                        while cur != *start {
                            if !selected.contains(&cur) && bridge_set.insert(cur.clone()) {
                                bridges.push(cur.clone());
                            }
                            let Some(p) = parent.get(&cur) else {
                                break;
                            };
                            cur = p.clone();
                        }
                        if bridges.len() >= max_bridges {
                            return bridges;
                        }
                    }
                }
                if !depth.contains_key(&e.neighbor_id) && e.neighbor_id != *start {
                    depth.insert(e.neighbor_id.clone(), d + 1);
                    parent.insert(e.neighbor_id.clone(), u.clone());
                    q.push_back(e.neighbor_id.clone());
                }
            }
        }
    }

    bridges
}

fn should_display_node(node: &KgNode, is_seed: bool) -> bool {
    if is_seed {
        return true;
    }
    if node.kind == NodeKind::Note && node.status.as_deref() == Some("system_event") {
        return false;
    }
    if node.kind == NodeKind::Wait {
        // Wait summary is folded onto its task's waiting_on/blocked_by edges.
        return false;
    }
    if matches!(
        node.status.as_deref(),
        Some("cancelled" | "superseded" | "retired" | "deleted")
    ) {
        return false;
    }
    true
}

pub fn build_context_map_from_graph(
    graph: &InMemoryGraph,
    input: &WakeBuildInput,
    viewer: &ViewerScope,
    config: &MapConfig,
) -> BuiltMap {
    let started = Instant::now();
    let now = parse_time(&input.now_rfc3339).unwrap_or_else(Utc::now);
    let seeds = build_seed_vector(graph, input, viewer);

    // Precompute 1-hop causal neighbors of seeds so recent causal history retains higher lifecycle weight.
    let mut direct_causal_to_seed = BTreeSet::new();
    for seed_id in seeds.keys() {
        direct_causal_to_seed.insert(seed_id.clone());
        if let Some(edges) = graph.adj.get(seed_id) {
            for e in edges {
                if e.edge_class == EdgeClass::Causal {
                    direct_causal_to_seed.insert(e.neighbor_id.clone());
                }
            }
        }
    }

    let mut p: BTreeMap<String, f64> = BTreeMap::new();
    let mut r: BTreeMap<PushState, f64> = BTreeMap::new();
    let mut queue: VecDeque<PushState> = VecDeque::new();
    let mut visited: BTreeSet<String> = BTreeSet::new();

    for (seed_id, weight) in &seeds {
        let state = PushState {
            node_id: seed_id.clone(),
            hop: 0,
            anchor_hops: 0,
            incoming_rel: None,
        };
        visited.insert(seed_id.clone());
        r.insert(state.clone(), *weight);
        queue.push_back(state);
    }

    while let Some(state) = queue.pop_front() {
        let res = r.remove(&state).unwrap_or(0.0);
        if res < config.eps || state.hop > config.max_hops {
            continue;
        }
        *p.entry(state.node_id.clone()).or_insert(0.0) += config.alpha * res;
        visited.insert(state.node_id.clone());

        if state.hop == config.max_hops {
            continue;
        }
        let Some(curr_node) = graph.node(&state.node_id) else {
            continue;
        };
        if !viewer.is_visible(curr_node) {
            continue;
        }

        let Some(neighbors) = graph.adj.get(&state.node_id) else {
            continue;
        };

        let mut transitions = Vec::new();
        let mut total_w = 0.0;
        for edge in neighbors {
            let Some(next_node) = graph.node(&edge.neighbor_id) else {
                continue;
            };
            if !viewer.is_visible(next_node) {
                continue;
            }
            if !metapath_allowed(
                curr_node,
                state.incoming_rel.as_deref(),
                edge,
                next_node,
                state.anchor_hops,
                config.hub_degree_cap,
            ) {
                continue;
            }
            let lc = lifecycle_multiplier(
                next_node,
                direct_causal_to_seed.contains(&next_node.id),
                now,
            );
            if lc <= 0.0 {
                continue;
            }
            let w = edge.weight * lc * time_decay(next_node, now) * idf_weight(next_node);
            if w > 0.0 {
                total_w += w;
                let next_anchor_hops = if next_node.kind == NodeKind::Anchor {
                    state.anchor_hops.saturating_add(1)
                } else {
                    state.anchor_hops
                };
                transitions.push((
                    edge.neighbor_id.clone(),
                    edge.rel.clone(),
                    next_anchor_hops,
                    w,
                ));
            }
        }

        if total_w <= 0.0 {
            continue;
        }

        let push_mass = (1.0 - config.alpha) * res;
        for (dst_id, rel, next_anchor_hops, w) in transitions {
            let delta = push_mass * (w / total_w);
            if delta < config.eps * 0.25 {
                continue;
            }
            let next_state = PushState {
                node_id: dst_id.clone(),
                hop: state.hop + 1,
                anchor_hops: next_anchor_hops,
                incoming_rel: Some(rel),
            };
            visited.insert(dst_id);
            let entry = r.entry(next_state.clone()).or_insert(0.0);
            let was_below = *entry < config.eps;
            *entry += delta;
            if was_below && *entry >= config.eps {
                queue.push_back(next_state);
            }
        }
    }

    // Rank candidates deterministically.
    let mut candidates: Vec<(&KgNode, f64)> = p
        .iter()
        .filter_map(|(id, &score)| {
            let node = graph.node(id)?;
            if !viewer.is_visible(node) {
                return None;
            }
            let is_seed = seeds.contains_key(id);
            if !should_display_node(node, is_seed) {
                return None;
            }
            if node.kind == NodeKind::Anchor && !is_seed {
                return None;
            }
            Some((node, score))
        })
        .collect();

    candidates.sort_by(|(na, sa), (nb, sb)| {
        sb.partial_cmp(sa)
            .unwrap_or(Ordering::Equal)
            .then_with(|| nb.event_at.cmp(&na.event_at))
            .then_with(|| na.id.cmp(&nb.id))
    });

    let top1 = candidates.first().map(|(_, s)| *s).unwrap_or(0.0);
    let cutoff = config.theta_abs.max(config.rel_floor * top1);

    let mut selected_ids: BTreeSet<String> = BTreeSet::new();
    let mut selected_scores: BTreeMap<String, f64> = BTreeMap::new();
    for (node, score) in &candidates {
        let is_trigger = input.trigger_node_id.as_deref() == Some(node.id.as_str());
        if *score >= cutoff || is_trigger {
            if selected_ids.len() >= config.budget.max_nodes {
                break;
            }
            selected_ids.insert(node.id.clone());
            selected_scores.insert(node.id.clone(), *score);
        }
    }

    // Steiner bridge recovery across disconnected components within visited+visible subgraph.
    let bridge_ids = find_steiner_bridges(
        graph,
        &selected_ids,
        &visited,
        viewer,
        config.max_bridge_nodes,
    );
    let bridge_set: BTreeSet<String> = bridge_ids.iter().cloned().collect();
    for bid in bridge_ids {
        if selected_ids.len() >= config.budget.max_nodes {
            break;
        }
        selected_ids.insert(bid.clone());
        selected_scores.insert(bid.clone(), p.get(&bid).copied().unwrap_or(0.0));
    }

    // Edge contraction: collapse `msg` relay when `task --spawned_by--> msg --woke_from--> gmsg`
    // and `msg` is not the focus trigger itself.
    let mut contracted_edges: Vec<MapSelectedEdge> = Vec::new();
    let mut relay_msgs_to_drop: BTreeSet<String> = BTreeSet::new();
    for e in graph.active_edges() {
        if e.rel == "woke_from"
            && selected_ids.contains(&e.src)
            && selected_ids.contains(&e.dst)
            && input.trigger_node_id.as_deref() != Some(e.src.as_str())
        {
            let linked_tasks: Vec<String> = graph
                .active_edges()
                .iter()
                .filter(|te| {
                    te.rel == "spawned_by" && te.dst == e.src && selected_ids.contains(&te.src)
                })
                .map(|te| te.src.clone())
                .collect();
            if !linked_tasks.is_empty() {
                relay_msgs_to_drop.insert(e.src.clone());
                for task_id in linked_tasks {
                    contracted_edges.push(MapSelectedEdge {
                        src: task_id,
                        rel: "spawned_by".to_owned(),
                        dst: e.dst.clone(),
                        edge_class: EdgeClass::Causal,
                    });
                }
            }
        }
    }
    for relay in &relay_msgs_to_drop {
        selected_ids.remove(relay);
        selected_scores.remove(relay);
    }

    // Dominance pruning: if Y --supersedes/corrected--> X and both visible in selected_ids,
    // suppress X and annotate Y.
    let mut suppressed_ids: BTreeSet<String> = BTreeSet::new();
    let mut supersedes_notes: BTreeMap<String, String> = BTreeMap::new();
    for e in graph.active_edges() {
        if matches!(e.rel.as_str(), "supersedes" | "corrected")
            && selected_ids.contains(&e.src)
            && selected_ids.contains(&e.dst)
        {
            suppressed_ids.insert(e.dst.clone());
            supersedes_notes
                .entry(e.src.clone())
                .or_insert_with(|| format!("{} {}", e.rel, e.dst));
        }
    }
    for sup in &suppressed_ids {
        selected_ids.remove(sup);
        selected_scores.remove(sup);
    }

    // Collect display edges among selected nodes (+ task evidence PR anchors for visibility).
    let mut display_edges: Vec<MapSelectedEdge> = Vec::new();
    let mut seen_edges: BTreeSet<(String, String, String)> = BTreeSet::new();
    for e in graph
        .active_edges()
        .iter()
        .map(|e| MapSelectedEdge {
            src: e.src.clone(),
            rel: e.rel.clone(),
            dst: e.dst.clone(),
            edge_class: e.edge_class,
        })
        .chain(contracted_edges)
    {
        if selected_ids.contains(&e.src)
            && selected_ids.contains(&e.dst)
            && seen_edges.insert((e.src.clone(), e.rel.clone(), e.dst.clone()))
        {
            display_edges.push(e);
        }
    }
    display_edges.sort_by(|a, b| {
        a.src
            .cmp(&b.src)
            .then_with(|| a.rel.cmp(&b.rel))
            .then_with(|| a.dst.cmp(&b.dst))
    });

    // Unexpanded neighbor counts per selected node (visible hidden neighbors).
    let mut unexpanded_counts: Vec<(String, usize)> = Vec::new();
    for id in &selected_ids {
        let count = graph
            .adj
            .get(id)
            .map(|list| {
                list.iter()
                    .filter(|t| {
                        !selected_ids.contains(&t.neighbor_id)
                            && !suppressed_ids.contains(&t.neighbor_id)
                            && graph
                                .node(&t.neighbor_id)
                                .is_some_and(|n| viewer.is_visible(n) && n.kind != NodeKind::Anchor)
                    })
                    .map(|t| &t.neighbor_id)
                    .collect::<BTreeSet<_>>()
                    .len()
            })
            .unwrap_or(0);
        if count > 0 {
            unexpanded_counts.push((id.clone(), count));
        }
    }

    let mut selected_nodes: Vec<MapSelectedNode> = selected_ids
        .iter()
        .filter_map(|id| {
            let n = graph.node(id)?;
            Some(MapSelectedNode {
                id: n.id.clone(),
                kind: n.kind,
                summary: n.summary.clone(),
                status: n.status.clone(),
                owner_bot: n.owner_bot.clone(),
                score: selected_scores.get(id).copied().unwrap_or(0.0),
                is_bridge: bridge_set.contains(id),
                supersedes_label: supersedes_notes.get(id).cloned(),
            })
        })
        .collect();
    selected_nodes.sort_by(|a, b| {
        let a_trig = input.trigger_node_id.as_deref() == Some(a.id.as_str());
        let b_trig = input.trigger_node_id.as_deref() == Some(b.id.as_str());
        b_trig
            .cmp(&a_trig)
            .then_with(|| b.score.partial_cmp(&a.score).unwrap_or(Ordering::Equal))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut wait_notes: BTreeMap<String, String> = BTreeMap::new();
    for n in &selected_nodes {
        if n.kind == NodeKind::Task {
            if let Some(task_id) = n.id.strip_prefix("task:") {
                if let Some(w) = graph.node(&wait_node_id(task_id)) {
                    if w.kind == NodeKind::Wait
                        && matches!(w.status.as_deref(), Some("waiting" | "overdue"))
                        && viewer.is_visible(w)
                    {
                        wait_notes.insert(n.id.clone(), w.summary.clone());
                    }
                }
            }
        }
    }

    let rendered_text = render_with_budget(
        input,
        &selected_nodes,
        &display_edges,
        &unexpanded_counts,
        &wait_notes,
        config.budget.max_tokens,
    );
    let token_estimate = estimate_tokens(&rendered_text);

    let mut scores_vec: Vec<(String, f64)> = selected_scores.into_iter().collect();
    scores_vec.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(Ordering::Equal)
            .then_with(|| a.0.cmp(&b.0))
    });

    let manifest = MapManifest {
        algo_version: ALGO_VERSION.to_owned(),
        seed_ids: seeds.keys().cloned().collect(),
        node_ids: selected_nodes.iter().map(|n| n.id.clone()).collect(),
        edges: display_edges,
        scores: scores_vec,
        suppressed_ids: suppressed_ids.into_iter().collect(),
        unexpanded_counts,
    };

    let build_us = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    BuiltMap {
        event_key: input.event_key.clone(),
        bot_id: input.viewer_bot.clone(),
        rendered_text,
        manifest,
        nodes: selected_nodes,
        token_estimate,
        build_us,
    }
}

fn render_with_budget(
    input: &WakeBuildInput,
    nodes: &[MapSelectedNode],
    edges: &[MapSelectedEdge],
    unexpanded: &[(String, usize)],
    wait_notes: &BTreeMap<String, String>,
    max_tokens: usize,
) -> String {
    let mut mem_limit = nodes.len();
    let mut include_unexpanded = true;

    loop {
        let mut out = String::new();
        let _ = writeln!(out, "## Context Map (frozen for {})", input.event_key);
        if let Some(trig) = input
            .trigger_node_id
            .as_deref()
            .and_then(|id| nodes.iter().find(|n| n.id == id))
        {
            let _ = writeln!(out, "Focus: [{}] \"{}\"", trig.id, trig.summary);
        } else if !input.trigger_text.trim().is_empty() {
            let preview = crate::types::truncate_summary(&input.trigger_text, 100);
            let _ = writeln!(out, "Focus: \"{preview}\"");
        }

        let operational: Vec<&MapSelectedNode> = nodes
            .iter()
            .filter(|n| matches!(n.kind.default_layer(), NodeLayer::Operational))
            .collect();
        if !operational.is_empty() {
            let _ = writeln!(out, "\n### Causal Chain & Active Work");
            for n in operational {
                let status = n.status.as_deref().unwrap_or("active");
                let owner = n
                    .owner_bot
                    .as_deref()
                    .map(|o| format!(", @{o}"))
                    .unwrap_or_default();
                let bridge = if n.is_bridge { " [bridge]" } else { "" };
                let _ = writeln!(
                    out,
                    "- [{}] \"{}\" ({status}{owner}){bridge}",
                    n.id, n.summary
                );
                if let Some(note) = &n.supersedes_label {
                    let _ = writeln!(out, "  * ({note})");
                }
                if let Some(wait_summary) = wait_notes.get(&n.id) {
                    let _ = writeln!(out, "  * ({wait_summary})");
                }
                for e in edges.iter().filter(|e| e.src == n.id) {
                    let _ = writeln!(out, "  -> {} [{}]", e.rel, e.dst);
                }
                for e in edges
                    .iter()
                    .filter(|e| e.dst == n.id && e.edge_class == EdgeClass::Causal)
                {
                    let _ = writeln!(out, "  <- {} [{}]", e.rel, e.src);
                }
            }
        }

        let memory_and_anchors: Vec<&MapSelectedNode> = nodes
            .iter()
            .filter(|n| !matches!(n.kind.default_layer(), NodeLayer::Operational))
            .take(mem_limit)
            .collect();
        if !memory_and_anchors.is_empty() {
            let _ = writeln!(out, "\n### Constraints & Anchors");
            for n in memory_and_anchors {
                let status = n.status.as_deref().unwrap_or("active");
                let sup = n
                    .supersedes_label
                    .as_deref()
                    .map(|s| format!(" ({s})"))
                    .unwrap_or_default();
                let _ = writeln!(out, "- [{}] ({status}): \"{}\"{sup}", n.id, n.summary);
            }
        }

        if include_unexpanded && !unexpanded.is_empty() {
            let _ = writeln!(
                out,
                "\n### Unexpanded Neighbors (use `context_map` to inspect/expand)"
            );
            for (id, count) in unexpanded.iter().take(6) {
                let _ = writeln!(out, "- [{id}] has {count} more linked item(s)");
            }
        }
        let tip = "\nTip: use `context_map` (inspect/expand/find) before broad searches; use `memory` for past dialogue/self notes.";
        let with_tip = format!("{out}{tip}");
        if estimate_tokens(&with_tip) <= max_tokens {
            return with_tip.trim_end().to_owned();
        }

        if estimate_tokens(&out) <= max_tokens {
            return out.trim_end().to_owned();
        }
        if include_unexpanded {
            include_unexpanded = false;
        } else if mem_limit > 0 {
            mem_limit /= 2;
        } else {
            return out.trim_end().to_owned();
        }
    }
}

pub async fn build_context_map(
    pool: &SqlitePool,
    input: &WakeBuildInput,
    viewer: &ViewerScope,
    config: &MapConfig,
) -> Result<BuiltMap> {
    let mut enriched = input.clone();
    if enriched.memory_seed_ids.is_empty() {
        if let Some(expr) = crate::types::build_fts5_match(&enriched.trigger_text, 3) {
            if let Ok(ids) = sqlx::query_scalar::<_, String>(
                "SELECT r.id FROM derived_records_fts f
                 JOIN derived_records r ON f.rowid = r.rowid
                 WHERE derived_records_fts MATCH ?1 AND r.kind = 'memory' AND r.status = 'active'
                 ORDER BY bm25(derived_records_fts) ASC, r.updated_at DESC
                 LIMIT 3",
            )
            .bind(expr)
            .fetch_all(pool)
            .await
            {
                enriched.memory_seed_ids = ids.into_iter().map(|id| mem_node_id(&id)).collect();
            }
        }
    }
    let graph = InMemoryGraph::load_cached(pool).await?;
    Ok(build_context_map_from_graph(
        &graph, &enriched, viewer, config,
    ))
}
