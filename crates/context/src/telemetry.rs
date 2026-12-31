use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use rushdino_common::Result;

use crate::{
    map_builder::InMemoryGraph,
    store::{get_snapshot, recompute_degrees, record_telemetry, TelemetryRecord},
    types::{MapManifest, NodeKind, TelemetrySignal, ViewerScope},
};

const MISS_BFS_MAX_HOPS: u8 = 6;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MapAccessOutcome {
    pub recorded: bool,
    pub signal: Option<TelemetrySignal>,
    pub cut_reason: Option<String>,
    pub shortest_hops: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnchorNoiseReport {
    pub anchor_id: String,
    pub summary: String,
    pub degree: i64,
    pub snapshot_appearances: usize,
    pub hit_count: usize,
    pub hit_rate: f64,
    pub recommended_non_transmissive: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintenanceReport {
    pub degrees_recomputed: bool,
    pub anchors_flagged_noisy: usize,
    pub noise_reports: Vec<AnchorNoiseReport>,
}

fn bfs_shortest_hops(
    graph: &InMemoryGraph,
    seeds: &[String],
    target_id: &str,
    viewer: &ViewerScope,
    respect_hub_cutoff: bool,
) -> Option<i64> {
    if seeds.iter().any(|s| s == target_id) {
        return Some(0);
    }
    let mut visited: BTreeSet<String> = BTreeSet::new();
    let mut queue: VecDeque<(String, u8)> = VecDeque::new();
    for s in seeds {
        if graph.node(s).is_some_and(|n| viewer.is_visible(n)) && visited.insert(s.clone()) {
            queue.push_back((s.clone(), 0));
        }
    }

    while let Some((curr_id, depth)) = queue.pop_front() {
        if depth >= MISS_BFS_MAX_HOPS {
            continue;
        }
        let Some(curr_node) = graph.node(&curr_id) else {
            continue;
        };
        if respect_hub_cutoff && curr_node.kind == NodeKind::Anchor && curr_node.non_transmissive {
            continue;
        }
        for edge in graph.neighbors(&curr_id) {
            let Some(next) = graph.node(&edge.neighbor_id) else {
                continue;
            };
            if !viewer.is_visible(next) {
                continue;
            }
            if edge.neighbor_id == target_id {
                return Some(i64::from(depth + 1));
            }
            if visited.insert(edge.neighbor_id.clone()) {
                queue.push_back((edge.neighbor_id.clone(), depth + 1));
            }
        }
    }
    None
}

/// Records passive `map_hit` or `map_miss` (with diagnostic `cut_reason`) when a bot reads a
/// node via an existing read tool or `context_map`. No-op if no frozen snapshot exists for
/// `(event_key, bot_id)`.
pub async fn record_map_access_telemetry(
    pool: &SqlitePool,
    event_key: &str,
    bot_id: &str,
    accessed_node_id: &str,
    viewer: &ViewerScope,
) -> Result<MapAccessOutcome> {
    let Some(snapshot) = get_snapshot(pool, event_key, bot_id).await? else {
        return Ok(MapAccessOutcome {
            recorded: false,
            signal: None,
            cut_reason: None,
            shortest_hops: None,
        });
    };

    if snapshot
        .manifest
        .node_ids
        .iter()
        .any(|id| id == accessed_node_id)
    {
        record_telemetry(
            pool,
            &TelemetryRecord {
                event_key: event_key.to_owned(),
                bot_id: bot_id.to_owned(),
                signal_kind: TelemetrySignal::MapHit,
                node_id: Some(accessed_node_id.to_owned()),
                was_in_graph: Some(true),
                shortest_hops: Some(0),
                ppr_score: snapshot
                    .manifest
                    .scores
                    .iter()
                    .find(|(id, _)| id == accessed_node_id)
                    .map(|(_, s)| *s),
                cut_reason: None,
            },
        )
        .await?;
        return Ok(MapAccessOutcome {
            recorded: true,
            signal: Some(TelemetrySignal::MapHit),
            cut_reason: None,
            shortest_hops: Some(0),
        });
    }

    let graph = InMemoryGraph::load_cached(pool).await?;
    let target_node = graph.node(accessed_node_id);
    let was_in_graph = target_node.is_some();

    let (cut_reason, shortest_hops) = match target_node {
        Some(node) if !viewer.is_visible(node) => ("scope_blocked".to_owned(), None),
        Some(node) => {
            let hops_ignoring_hubs = bfs_shortest_hops(
                &graph,
                &snapshot.manifest.seed_ids,
                accessed_node_id,
                viewer,
                false,
            );
            let hops_respecting_hubs = bfs_shortest_hops(
                &graph,
                &snapshot.manifest.seed_ids,
                accessed_node_id,
                viewer,
                true,
            );

            if hops_ignoring_hubs.is_none() {
                ("disconnected".to_owned(), None)
            } else if hops_respecting_hubs.is_none() {
                ("hub_blocked".to_owned(), hops_ignoring_hubs)
            } else if matches!(
                node.status.as_deref(),
                Some("completed" | "cancelled" | "superseded" | "retired" | "deleted")
            ) {
                ("decayed".to_owned(), hops_respecting_hubs)
            } else {
                ("below_threshold".to_owned(), hops_respecting_hubs)
            }
        }
        None => ("disconnected".to_owned(), None),
    };

    let ppr_score = snapshot
        .manifest
        .scores
        .iter()
        .find(|(id, _)| id == accessed_node_id)
        .map(|(_, s)| *s);

    record_telemetry(
        pool,
        &TelemetryRecord {
            event_key: event_key.to_owned(),
            bot_id: bot_id.to_owned(),
            signal_kind: TelemetrySignal::MapMiss,
            node_id: Some(accessed_node_id.to_owned()),
            was_in_graph: Some(was_in_graph),
            shortest_hops,
            ppr_score,
            cut_reason: Some(cut_reason.clone()),
        },
    )
    .await?;

    Ok(MapAccessOutcome {
        recorded: true,
        signal: Some(TelemetrySignal::MapMiss),
        cut_reason: Some(cut_reason),
        shortest_hops,
    })
}

/// Identifies anchor nodes that repeatedly pull nodes into frozen maps without ever leading to
/// `map_hit`, `inspect`, or `expand` interactions.
pub async fn analyze_anchor_noise(
    pool: &SqlitePool,
    min_appearances: usize,
    max_hit_rate: f64,
) -> Result<Vec<AnchorNoiseReport>> {
    let anchors: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT id, summary, degree FROM kg_nodes WHERE kind = 'anchor' ORDER BY id ASC",
    )
    .fetch_all(pool)
    .await?;
    if anchors.is_empty() {
        return Ok(Vec::new());
    }

    let edge_rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT src, dst FROM kg_edges WHERE active = 1 AND (src LIKE 'anchor:%' OR dst LIKE 'anchor:%')",
    )
    .fetch_all(pool)
    .await?;
    let mut neighbors_of_anchor: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (src, dst) in edge_rows {
        if src.starts_with("anchor:") {
            neighbors_of_anchor.entry(src).or_default().insert(dst);
        } else if dst.starts_with("anchor:") {
            neighbors_of_anchor.entry(dst).or_default().insert(src);
        }
    }

    let snap_rows: Vec<(String, String, String)> =
        sqlx::query_as("SELECT event_key, bot_id, manifest_json FROM kg_map_snapshots")
            .fetch_all(pool)
            .await?;

    let mut snapshots: Vec<(String, String, BTreeSet<String>)> =
        Vec::with_capacity(snap_rows.len());
    for (event_key, bot_id, manifest_json) in snap_rows {
        if let Ok(manifest) = serde_json::from_str::<MapManifest>(&manifest_json) {
            snapshots.push((event_key, bot_id, manifest.node_ids.into_iter().collect()));
        }
    }

    let hit_rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT event_key, bot_id, node_id
         FROM kg_map_telemetry
         WHERE signal_kind IN ('map_hit', 'inspect', 'expand') AND node_id IS NOT NULL",
    )
    .fetch_all(pool)
    .await?;
    let mut hits_by_turn: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for (event_key, bot_id, node_id) in hit_rows {
        hits_by_turn
            .entry((event_key, bot_id))
            .or_default()
            .insert(node_id);
    }

    let mut reports = Vec::with_capacity(anchors.len());
    for (anchor_id, summary, degree) in anchors {
        let linked = neighbors_of_anchor
            .get(&anchor_id)
            .cloned()
            .unwrap_or_default();
        let mut appearances = 0usize;
        let mut hit_count = 0usize;

        for (event_key, bot_id, map_nodes) in &snapshots {
            let touches_anchor =
                map_nodes.contains(&anchor_id) || linked.iter().any(|nbr| map_nodes.contains(nbr));
            if !touches_anchor {
                continue;
            }
            appearances += 1;
            if let Some(turn_hits) = hits_by_turn.get(&(event_key.clone(), bot_id.clone())) {
                if turn_hits.contains(&anchor_id)
                    || linked.iter().any(|nbr| turn_hits.contains(nbr))
                {
                    hit_count += 1;
                }
            }
        }

        let hit_rate = if appearances == 0 {
            0.0
        } else {
            hit_count as f64 / appearances as f64
        };
        let recommended = appearances >= min_appearances && hit_rate <= max_hit_rate;
        reports.push(AnchorNoiseReport {
            anchor_id,
            summary,
            degree,
            snapshot_appearances: appearances,
            hit_count,
            hit_rate,
            recommended_non_transmissive: recommended,
        });
    }

    reports.sort_by(|a, b| {
        b.recommended_non_transmissive
            .cmp(&a.recommended_non_transmissive)
            .then_with(|| b.snapshot_appearances.cmp(&a.snapshot_appearances))
            .then_with(|| a.anchor_id.cmp(&b.anchor_id))
    });
    Ok(reports)
}

/// Offline Layer-3 graph maintenance:
/// 1. Reconciles exact node degrees.
/// 2. Flags noisy anchors (`non_transmissive = 1`) from passive telemetry.
pub async fn maintain_context_graph(
    pool: &SqlitePool,
    min_appearances: usize,
    max_hit_rate: f64,
) -> Result<MaintenanceReport> {
    recompute_degrees(pool).await?;

    let noise_reports = analyze_anchor_noise(pool, min_appearances, max_hit_rate).await?;
    let mut anchors_flagged_noisy = 0usize;
    for r in &noise_reports {
        if r.recommended_non_transmissive {
            let res = sqlx::query(
                "UPDATE kg_nodes SET non_transmissive = 1
                 WHERE id = ?1 AND kind = 'anchor' AND non_transmissive = 0",
            )
            .bind(&r.anchor_id)
            .execute(pool)
            .await?;
            if res.rows_affected() > 0 {
                anchors_flagged_noisy += 1;
            }
        }
    }

    Ok(MaintenanceReport {
        degrees_recomputed: true,
        anchors_flagged_noisy,
        noise_reports,
    })
}

#[cfg(test)]
#[path = "telemetry_tests.rs"]
mod tests;
