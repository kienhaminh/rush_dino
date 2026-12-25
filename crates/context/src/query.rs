use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt::Write as _,
};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};

use rushdino_common::{AppError, Result};

use crate::{
    map_builder::{estimate_tokens, InMemoryGraph},
    store::{get_snapshot, record_telemetry, TelemetryRecord},
    types::{
        gmsg_node_id, mem_node_id, msg_node_id, note_node_id, task_node_id, truncate_summary,
        EdgeClass, KgNode, MapSelectedEdge, NodeKind, TelemetrySignal, ViewerScope,
    },
};

const MAX_INSPECT_IDS: usize = 5;
const EXPAND_MAX_NODES: usize = 12;
const EXPAND_TOKEN_BUDGET: usize = 450;
const FIND_TOKEN_BUDGET: usize = 550;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExpandMode {
    Causes,
    Effects,
    Neighbors,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedNode {
    pub id: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<NodeKind>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_bot: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edges: Vec<MapSelectedEdge>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectResult {
    pub items: Vec<InspectedNode>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpandResult {
    pub root_id: String,
    pub found: bool,
    pub mode: ExpandMode,
    pub hops: u8,
    pub rendered_text: String,
    pub node_ids: Vec<String>,
    pub edges: Vec<MapSelectedEdge>,
    pub token_estimate: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindResult {
    pub query: String,
    pub rendered_text: String,
    pub node_ids: Vec<String>,
    pub edges: Vec<MapSelectedEdge>,
    pub token_estimate: usize,
}

fn not_found_item(id: String) -> InspectedNode {
    InspectedNode {
        id,
        status: "not_found_or_out_of_scope".to_owned(),
        kind: None,
        summary: None,
        node_status: None,
        owner_bot: None,
        detail: None,
        edges: Vec::new(),
    }
}

fn raw_id<'a>(canonical_id: &'a str, prefix: &str) -> &'a str {
    canonical_id.strip_prefix(prefix).unwrap_or(canonical_id)
}

async fn load_node_detail(pool: &SqlitePool, node: &KgNode) -> Result<Value> {
    match node.kind {
        NodeKind::Task => {
            let tid = raw_id(&node.id, "task:");
            let row = sqlx::query(
                "SELECT id, title, description, status, priority, assigned_agent, expected_proof,
                        labels_json, areas_json, created_by, created_at, updated_at, completed_at
                 FROM bot_tasks WHERE id = ?1",
            )
            .bind(tid)
            .fetch_optional(pool)
            .await?;

            let Some(row) = row else {
                return Ok(json!({ "summary": node.summary }));
            };

            let notes = sqlx::query(
                "SELECT id, author, kind, body, created_at
                 FROM bot_task_notes WHERE task_id = ?1
                 ORDER BY created_at DESC, rowid DESC LIMIT 12",
            )
            .bind(tid)
            .fetch_all(pool)
            .await?
            .into_iter()
            .map(|r| {
                let body: String = r.get("body");
                json!({
                    "id": r.get::<String, _>("id"),
                    "author": r.get::<String, _>("author"),
                    "kind": r.get::<String, _>("kind"),
                    "body": truncate_summary(&body, 400),
                    "createdAt": r.get::<String, _>("created_at"),
                })
            })
            .collect::<Vec<_>>();

            let wait = sqlx::query(
                "SELECT owner, waiting_for, dependency_id, review_id, reason, state, due_at
                 FROM task_waits WHERE task_id = ?1",
            )
            .bind(tid)
            .fetch_optional(pool)
            .await?
            .map(|r| {
                json!({
                    "owner": r.get::<String, _>("owner"),
                    "waitingFor": r.get::<String, _>("waiting_for"),
                    "dependencyId": r.get::<Option<String>, _>("dependency_id"),
                    "reviewId": r.get::<Option<String>, _>("review_id"),
                    "reason": r.get::<String, _>("reason"),
                    "state": r.get::<String, _>("state"),
                    "dueAt": r.get::<Option<String>, _>("due_at"),
                })
            });

            let evidence = sqlx::query(
                "SELECT summary, urls_json, merged_json, verification_pending
                 FROM task_evidence WHERE task_id = ?1",
            )
            .bind(tid)
            .fetch_optional(pool)
            .await?
            .map(|r| {
                let urls_raw: String = r.get("urls_json");
                let merged_raw: String = r.get("merged_json");
                json!({
                    "summary": r.get::<Option<String>, _>("summary"),
                    "urls": serde_json::from_str::<Value>(&urls_raw).unwrap_or_else(|_| json!([])),
                    "merged": serde_json::from_str::<Value>(&merged_raw).unwrap_or_else(|_| json!([])),
                    "verificationPending": r.get::<i64, _>("verification_pending") == 1,
                })
            });

            let desc: String = row.get("description");
            let labels_raw: String = row.get("labels_json");
            let areas_raw: String = row.get("areas_json");
            Ok(json!({
                "title": row.get::<String, _>("title"),
                "description": truncate_summary(&desc, 2000),
                "status": row.get::<String, _>("status"),
                "priority": row.get::<String, _>("priority"),
                "assignedAgent": row.get::<Option<String>, _>("assigned_agent"),
                "expectedProof": row.get::<Option<String>, _>("expected_proof"),
                "labels": serde_json::from_str::<Value>(&labels_raw).unwrap_or_else(|_| json!([])),
                "areas": serde_json::from_str::<Value>(&areas_raw).unwrap_or_else(|_| json!([])),
                "createdBy": row.get::<String, _>("created_by"),
                "createdAt": row.get::<String, _>("created_at"),
                "updatedAt": row.get::<String, _>("updated_at"),
                "completedAt": row.get::<Option<String>, _>("completed_at"),
                "notes": notes,
                "wait": wait,
                "evidence": evidence,
            }))
        }
        NodeKind::Msg => {
            let mid = raw_id(&node.id, "msg:");
            let row = sqlx::query(
                "SELECT from_agent, to_agent, kind, content, reply_to_message_id, mission_id,
                        artifact_refs_json, created_at
                 FROM bot_messages WHERE id = ?1",
            )
            .bind(mid)
            .fetch_optional(pool)
            .await?;
            let Some(row) = row else {
                return Ok(json!({ "summary": node.summary }));
            };
            let content: String = row.get("content");
            let refs_raw: Option<String> = row.get("artifact_refs_json");
            Ok(json!({
                "fromAgent": row.get::<String, _>("from_agent"),
                "toAgent": row.get::<String, _>("to_agent"),
                "kind": row.get::<String, _>("kind"),
                "content": truncate_summary(&content, 2000),
                "replyToMessageId": row.get::<Option<String>, _>("reply_to_message_id"),
                "missionId": row.get::<Option<String>, _>("mission_id"),
                "artifactRefs": refs_raw.and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or_else(|| json!([])),
                "createdAt": row.get::<String, _>("created_at"),
            }))
        }
        NodeKind::Gmsg => {
            let gid = raw_id(&node.id, "gmsg:");
            let row = sqlx::query(
                "SELECT group_id, seq, author, body, parent_id, created_at
                 FROM group_messages WHERE id = ?1",
            )
            .bind(gid)
            .fetch_optional(pool)
            .await?;
            let Some(row) = row else {
                return Ok(json!({ "summary": node.summary }));
            };
            let body: String = row.get("body");
            Ok(json!({
                "groupId": row.get::<String, _>("group_id"),
                "seq": row.get::<i64, _>("seq"),
                "author": row.get::<String, _>("author"),
                "body": truncate_summary(&body, 2000),
                "parentId": row.get::<Option<String>, _>("parent_id"),
                "createdAt": row.get::<String, _>("created_at"),
            }))
        }
        NodeKind::Note => {
            let nid = raw_id(&node.id, "note:");
            let row = sqlx::query(
                "SELECT task_id, author, kind, body, reply_to_note_id, created_at
                 FROM bot_task_notes WHERE id = ?1",
            )
            .bind(nid)
            .fetch_optional(pool)
            .await?;
            let Some(row) = row else {
                return Ok(json!({ "summary": node.summary }));
            };
            let body: String = row.get("body");
            Ok(json!({
                "taskId": row.get::<String, _>("task_id"),
                "author": row.get::<String, _>("author"),
                "kind": row.get::<String, _>("kind"),
                "body": truncate_summary(&body, 1500),
                "replyToNoteId": row.get::<Option<String>, _>("reply_to_note_id"),
                "createdAt": row.get::<String, _>("created_at"),
            }))
        }
        NodeKind::Review => {
            let rid = raw_id(&node.id, "review:");
            let row = sqlx::query(
                "SELECT space_id, path, revision, task_id, reviewer, status, comment, created_at, decided_at
                 FROM document_reviews WHERE id = ?1",
            )
            .bind(rid)
            .fetch_optional(pool)
            .await?;
            let Some(row) = row else {
                return Ok(json!({ "summary": node.summary }));
            };
            Ok(json!({
                "spaceId": row.get::<String, _>("space_id"),
                "path": row.get::<String, _>("path"),
                "revision": row.get::<String, _>("revision"),
                "taskId": row.get::<String, _>("task_id"),
                "reviewer": row.get::<String, _>("reviewer"),
                "status": row.get::<String, _>("status"),
                "comment": row.get::<Option<String>, _>("comment"),
                "createdAt": row.get::<String, _>("created_at"),
                "decidedAt": row.get::<Option<String>, _>("decided_at"),
            }))
        }
        NodeKind::Mem => {
            let rid = raw_id(&node.id, "mem:");
            let row = sqlx::query(
                "SELECT kind, subject, attribute, tier, status, text, conditions, evidence_json, updated_at
                 FROM derived_records WHERE id = ?1",
            )
            .bind(rid)
            .fetch_optional(pool)
            .await?;
            let Some(row) = row else {
                return Ok(json!({ "summary": node.summary }));
            };
            let ev_raw: String = row.get("evidence_json");
            Ok(json!({
                "kind": row.get::<String, _>("kind"),
                "subject": row.get::<String, _>("subject"),
                "attribute": row.get::<String, _>("attribute"),
                "tier": row.get::<String, _>("tier"),
                "status": row.get::<String, _>("status"),
                "text": row.get::<String, _>("text"),
                "conditions": row.get::<String, _>("conditions"),
                "evidence": serde_json::from_str::<Value>(&ev_raw).unwrap_or_else(|_| json!([])),
                "updatedAt": row.get::<String, _>("updated_at"),
            }))
        }
        NodeKind::Obs => {
            let oid = raw_id(&node.id, "obs:");
            let row = sqlx::query(
                "SELECT provenance, kind, content, evidence_json, created_at
                 FROM observations WHERE id = ?1",
            )
            .bind(oid)
            .fetch_optional(pool)
            .await?;
            let Some(row) = row else {
                return Ok(json!({ "summary": node.summary }));
            };
            let ev_raw: String = row.get("evidence_json");
            Ok(json!({
                "provenance": row.get::<String, _>("provenance"),
                "kind": row.get::<String, _>("kind"),
                "content": row.get::<String, _>("content"),
                "evidence": serde_json::from_str::<Value>(&ev_raw).unwrap_or_else(|_| json!({})),
                "createdAt": row.get::<String, _>("created_at"),
            }))
        }
        NodeKind::Handoff => {
            let hid = raw_id(&node.id, "handoff:");
            let row = sqlx::query(
                "SELECT handoff_id, parent_revision, author, content, source_ids, created_at
                 FROM context_handoff_revisions WHERE id = ?1",
            )
            .bind(hid)
            .fetch_optional(pool)
            .await?;
            let Some(row) = row else {
                return Ok(json!({ "summary": node.summary }));
            };
            let content: String = row.get("content");
            let src_raw: String = row.get("source_ids");
            Ok(json!({
                "handoffId": row.get::<String, _>("handoff_id"),
                "parentRevision": row.get::<Option<String>, _>("parent_revision"),
                "author": row.get::<String, _>("author"),
                "content": truncate_summary(&content, 2000),
                "sourceIds": serde_json::from_str::<Value>(&src_raw).unwrap_or_else(|_| json!([])),
                "createdAt": row.get::<String, _>("created_at"),
            }))
        }
        NodeKind::Bot => {
            let bid = raw_id(&node.id, "bot:");
            let row = sqlx::query(
                "SELECT slug, display_name, description, claim_tags, reports_to
                 FROM bots WHERE id = ?1 OR slug = ?1 COLLATE NOCASE LIMIT 1",
            )
            .bind(bid)
            .fetch_optional(pool)
            .await?;
            let Some(row) = row else {
                return Ok(json!({ "summary": node.summary }));
            };
            Ok(json!({
                "slug": row.get::<String, _>("slug"),
                "displayName": row.get::<Option<String>, _>("display_name"),
                "description": row.get::<String, _>("description"),
                "claimTags": row.get::<Option<String>, _>("claim_tags"),
                "reportsTo": row.get::<Option<String>, _>("reports_to"),
            }))
        }
        NodeKind::Anchor | NodeKind::Wait => Ok(json!({
            "summary": node.summary,
            "degree": node.degree,
            "nonTransmissive": node.non_transmissive,
            "eventAt": node.event_at,
        })),
    }
}

pub async fn inspect_nodes(
    pool: &SqlitePool,
    ids: &[String],
    viewer: &ViewerScope,
    event_key: Option<&str>,
) -> Result<InspectResult> {
    let cleaned: Vec<String> = ids
        .iter()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect();
    if cleaned.is_empty() || cleaned.len() > MAX_INSPECT_IDS {
        return Err(AppError::Validation(format!(
            "inspect requires between 1 and {MAX_INSPECT_IDS} node IDs"
        )));
    }

    let graph = InMemoryGraph::load_cached(pool).await?;
    let snapshot_nodes: BTreeSet<String> = if let Some(ev) = event_key {
        get_snapshot(pool, ev, &viewer.bot_id)
            .await?
            .map(|s| s.manifest.node_ids.into_iter().collect())
            .unwrap_or_default()
    } else {
        BTreeSet::new()
    };

    let mut items = Vec::with_capacity(cleaned.len());
    for id in cleaned {
        let Some(node) = graph.node(&id) else {
            items.push(not_found_item(id));
            continue;
        };
        if !viewer.is_visible(node) {
            items.push(not_found_item(id));
            continue;
        }

        let detail = load_node_detail(pool, node).await?;
        let mut edges: Vec<MapSelectedEdge> = graph
            .neighbors(&id)
            .iter()
            .filter_map(|t| {
                let neighbor = graph.node(&t.neighbor_id)?;
                if !viewer.is_visible(neighbor) {
                    return None;
                }
                Some(if t.is_forward {
                    MapSelectedEdge {
                        src: id.clone(),
                        rel: t.rel.clone(),
                        dst: t.neighbor_id.clone(),
                        edge_class: t.edge_class,
                    }
                } else {
                    MapSelectedEdge {
                        src: t.neighbor_id.clone(),
                        rel: t.rel.clone(),
                        dst: id.clone(),
                        edge_class: t.edge_class,
                    }
                })
            })
            .take(12)
            .collect();
        edges.sort_by(|a, b| {
            a.src
                .cmp(&b.src)
                .then_with(|| a.rel.cmp(&b.rel))
                .then_with(|| a.dst.cmp(&b.dst))
        });

        if let Some(ev) = event_key {
            let _ = record_telemetry(
                pool,
                &TelemetryRecord {
                    event_key: ev.to_owned(),
                    bot_id: viewer.bot_id.clone(),
                    signal_kind: TelemetrySignal::Inspect,
                    node_id: Some(id.clone()),
                    was_in_graph: Some(true),
                    shortest_hops: None,
                    ppr_score: None,
                    cut_reason: None,
                },
            )
            .await;
            if snapshot_nodes.contains(&id) {
                let _ = record_telemetry(
                    pool,
                    &TelemetryRecord {
                        event_key: ev.to_owned(),
                        bot_id: viewer.bot_id.clone(),
                        signal_kind: TelemetrySignal::MapHit,
                        node_id: Some(id.clone()),
                        was_in_graph: Some(true),
                        shortest_hops: Some(0),
                        ppr_score: None,
                        cut_reason: None,
                    },
                )
                .await;
            }
        }

        items.push(InspectedNode {
            id,
            status: "ok".to_owned(),
            kind: Some(node.kind),
            summary: Some(node.summary.clone()),
            node_status: node.status.clone(),
            owner_bot: node.owner_bot.clone(),
            detail: Some(detail),
            edges,
        });
    }

    Ok(InspectResult { items })
}

fn edge_matches_expand_mode(mode: ExpandMode, rel: &str, is_forward: bool) -> bool {
    match mode {
        ExpandMode::Neighbors => rel != "in_context",
        ExpandMode::Causes => {
            (is_forward
                && matches!(
                    rel,
                    "spawned_by"
                        | "blocked_by"
                        | "waiting_on"
                        | "subtask_of"
                        | "distilled_from"
                        | "reply_to"
                        | "woke_from"
                ))
                || (!is_forward && matches!(rel, "caused_rework" | "corrected" | "supersedes"))
        }
        ExpandMode::Effects => {
            (!is_forward
                && matches!(
                    rel,
                    "spawned_by"
                        | "blocked_by"
                        | "waiting_on"
                        | "subtask_of"
                        | "distilled_from"
                        | "reply_to"
                        | "woke_from"
                ))
                || (is_forward
                    && matches!(
                        rel,
                        "unblocked" | "caused_rework" | "supersedes" | "corrected" | "produced_for"
                    ))
        }
    }
}

fn is_active_display_node(node: &KgNode) -> bool {
    if node.kind == NodeKind::Note && node.status.as_deref() == Some("system_event") {
        return false;
    }
    !matches!(
        node.status.as_deref(),
        Some("cancelled" | "superseded" | "retired" | "deleted")
    )
}

fn render_mini_map(
    header: &str,
    graph: &InMemoryGraph,
    node_ids: &[String],
    edges: &[MapSelectedEdge],
    max_tokens: usize,
) -> String {
    let mut limit = node_ids.len();
    loop {
        let mut out = String::new();
        let _ = writeln!(out, "{header}");
        let kept: BTreeSet<&str> = node_ids.iter().take(limit).map(String::as_str).collect();
        for id in node_ids.iter().take(limit) {
            if let Some(n) = graph.node(id) {
                let status = n.status.as_deref().unwrap_or("active");
                let owner = n
                    .owner_bot
                    .as_deref()
                    .map(|o| format!(", @{o}"))
                    .unwrap_or_default();
                let _ = writeln!(out, "- [{}] \"{}\" ({status}{owner})", n.id, n.summary);
                for e in edges
                    .iter()
                    .filter(|e| e.src == n.id && kept.contains(e.dst.as_str()))
                {
                    let _ = writeln!(out, "  -> {} [{}]", e.rel, e.dst);
                }
                for e in edges.iter().filter(|e| {
                    e.dst == n.id
                        && e.edge_class == EdgeClass::Causal
                        && kept.contains(e.src.as_str())
                }) {
                    let _ = writeln!(out, "  <- {} [{}]", e.rel, e.src);
                }
            }
        }
        if estimate_tokens(&out) <= max_tokens || limit <= 1 {
            return out.trim_end().to_owned();
        }
        limit = (limit / 2).max(1);
    }
}

pub async fn expand_node(
    pool: &SqlitePool,
    id: &str,
    mode: ExpandMode,
    hops: u8,
    viewer: &ViewerScope,
    event_key: Option<&str>,
) -> Result<ExpandResult> {
    let id = id.trim();
    if id.is_empty() {
        return Err(AppError::Validation("id is required".to_owned()));
    }
    let hops = hops.clamp(1, 2);
    let graph = InMemoryGraph::load_cached(pool).await?;

    let Some(root) = graph.node(id) else {
        return Ok(ExpandResult {
            root_id: id.to_owned(),
            found: false,
            mode,
            hops,
            rendered_text: "not_found_or_out_of_scope".to_owned(),
            node_ids: Vec::new(),
            edges: Vec::new(),
            token_estimate: 1,
        });
    };
    if !viewer.is_visible(root) {
        return Ok(ExpandResult {
            root_id: id.to_owned(),
            found: false,
            mode,
            hops,
            rendered_text: "not_found_or_out_of_scope".to_owned(),
            node_ids: Vec::new(),
            edges: Vec::new(),
            token_estimate: 1,
        });
    }

    let mut ordered_nodes = vec![id.to_owned()];
    let mut seen: BTreeSet<String> = BTreeSet::from([id.to_owned()]);
    let mut queue: VecDeque<(String, u8)> = VecDeque::from([(id.to_owned(), 0)]);

    while let Some((curr_id, depth)) = queue.pop_front() {
        if depth >= hops || ordered_nodes.len() > EXPAND_MAX_NODES {
            continue;
        }
        let Some(curr_node) = graph.node(&curr_id) else {
            continue;
        };
        if curr_node.kind == NodeKind::Anchor && curr_node.non_transmissive {
            continue;
        }
        for t in graph.neighbors(&curr_id) {
            if !edge_matches_expand_mode(mode, &t.rel, t.is_forward) {
                continue;
            }
            let Some(next) = graph.node(&t.neighbor_id) else {
                continue;
            };
            if !viewer.is_visible(next) || !is_active_display_node(next) {
                continue;
            }
            if seen.insert(t.neighbor_id.clone()) {
                ordered_nodes.push(t.neighbor_id.clone());
                if ordered_nodes.len() > EXPAND_MAX_NODES {
                    break;
                }
                queue.push_back((t.neighbor_id.clone(), depth + 1));
            }
        }
    }

    let selected: BTreeSet<&str> = ordered_nodes.iter().map(String::as_str).collect();
    let mut edges: Vec<MapSelectedEdge> = graph
        .active_edges()
        .iter()
        .filter(|e| selected.contains(e.src.as_str()) && selected.contains(e.dst.as_str()))
        .map(|e| MapSelectedEdge {
            src: e.src.clone(),
            rel: e.rel.clone(),
            dst: e.dst.clone(),
            edge_class: e.edge_class,
        })
        .collect();
    edges.sort_by(|a, b| {
        a.src
            .cmp(&b.src)
            .then_with(|| a.rel.cmp(&b.rel))
            .then_with(|| a.dst.cmp(&b.dst))
    });

    let mode_label = match mode {
        ExpandMode::Causes => "causes",
        ExpandMode::Effects => "effects",
        ExpandMode::Neighbors => "neighbors",
    };
    let header = format!("## Context Expand: [{id}] (mode={mode_label}, hops={hops})");
    let rendered_text =
        render_mini_map(&header, &graph, &ordered_nodes, &edges, EXPAND_TOKEN_BUDGET);
    let token_estimate = estimate_tokens(&rendered_text);

    if let Some(ev) = event_key {
        let _ = record_telemetry(
            pool,
            &TelemetryRecord {
                event_key: ev.to_owned(),
                bot_id: viewer.bot_id.clone(),
                signal_kind: TelemetrySignal::Expand,
                node_id: Some(id.to_owned()),
                was_in_graph: Some(true),
                shortest_hops: Some(i64::from(hops)),
                ppr_score: None,
                cut_reason: None,
            },
        )
        .await;
    }

    Ok(ExpandResult {
        root_id: id.to_owned(),
        found: true,
        mode,
        hops,
        rendered_text,
        node_ids: ordered_nodes,
        edges,
        token_estimate,
    })
}

pub async fn search_context_map(
    pool: &SqlitePool,
    query: &str,
    limit: Option<usize>,
    viewer: &ViewerScope,
    event_key: Option<&str>,
) -> Result<FindResult> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err(AppError::Validation("query is required".to_owned()));
    }
    let limit = limit.unwrap_or(8).clamp(1, 20);
    let graph = InMemoryGraph::load_cached(pool).await?;

    let terms: BTreeSet<String> = trimmed
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|w| w.chars().count() >= 2)
        .map(str::to_owned)
        .collect();

    let mut score_map: BTreeMap<String, f64> = BTreeMap::new();
    for node in graph.nodes() {
        if !viewer.is_visible(node) || !is_active_display_node(node) {
            continue;
        }
        let hay = format!("{} {}", node.id, node.summary).to_lowercase();
        let hits = terms.iter().filter(|t| hay.contains(t.as_str())).count();
        if hits > 0 {
            let bonus = if node.kind == NodeKind::Task || node.kind == NodeKind::Mem {
                0.25
            } else {
                0.0
            };
            score_map.insert(node.id.clone(), (hits as f64) + bonus);
        }
    }

    if let Some(expr) = crate::types::build_fts5_match(trimmed, 2) {
        if let Ok(kg_ids) = sqlx::query_scalar::<_, String>(
            "SELECT n.id FROM kg_nodes_fts f
             JOIN kg_nodes n ON f.rowid = n.rowid
             WHERE kg_nodes_fts MATCH ?1
             ORDER BY bm25(kg_nodes_fts) ASC LIMIT 16",
        )
        .bind(&expr)
        .fetch_all(pool)
        .await
        {
            for (rank, id) in kg_ids.into_iter().enumerate() {
                if graph
                    .node(&id)
                    .is_some_and(|n| viewer.is_visible(n) && is_active_display_node(n))
                {
                    *score_map.entry(id).or_insert(0.0) += 1.6 - (rank as f64) * 0.05;
                }
            }
        }
        if let Ok(mem_ids) = sqlx::query_scalar::<_, String>(
            "SELECT r.id FROM derived_records_fts f
             JOIN derived_records r ON f.rowid = r.rowid
             WHERE derived_records_fts MATCH ?1 AND r.status = 'active'
             ORDER BY bm25(derived_records_fts) ASC LIMIT 12",
        )
        .bind(&expr)
        .fetch_all(pool)
        .await
        {
            for (rank, raw) in mem_ids.into_iter().enumerate() {
                let id = mem_node_id(&raw);
                if graph
                    .node(&id)
                    .is_some_and(|n| viewer.is_visible(n) && is_active_display_node(n))
                {
                    *score_map.entry(id).or_insert(0.0) += 1.5 - (rank as f64) * 0.05;
                }
            }
        }
    }

    let mut body_terms: Vec<&str> = terms.iter().map(String::as_str).collect();
    body_terms.sort_by(|a, b| {
        b.chars()
            .count()
            .cmp(&a.chars().count())
            .then_with(|| a.cmp(b))
    });
    body_terms.truncate(4);
    for term in body_terms {
        if term.is_ascii() {
            let escaped = term
                .replace('#', "##")
                .replace('%', "#%")
                .replace('_', "#_");
            let pattern = format!("%{escaped}%");
            for (sql, to_node_id, weight) in [
                (
                    "SELECT id FROM bot_tasks WHERE title LIKE ?1 ESCAPE '#' OR description LIKE ?1 ESCAPE '#' ORDER BY updated_at DESC LIMIT 8",
                    task_node_id as fn(&str) -> String,
                    1.0,
                ),
                (
                    "SELECT id FROM bot_messages WHERE content LIKE ?1 ESCAPE '#' ORDER BY created_at DESC LIMIT 8",
                    msg_node_id as fn(&str) -> String,
                    0.9,
                ),
                (
                    "SELECT id FROM group_messages WHERE body LIKE ?1 ESCAPE '#' ORDER BY created_at DESC LIMIT 8",
                    gmsg_node_id as fn(&str) -> String,
                    0.9,
                ),
                (
                    "SELECT id FROM bot_task_notes WHERE body LIKE ?1 ESCAPE '#' ORDER BY created_at DESC LIMIT 8",
                    note_node_id as fn(&str) -> String,
                    0.8,
                ),
            ] {
                if let Ok(ids) = sqlx::query_scalar::<_, String>(sql)
                    .bind(&pattern)
                    .fetch_all(pool)
                    .await
                {
                    for raw in ids {
                        let id = to_node_id(&raw);
                        if graph
                            .node(&id)
                            .is_some_and(|n| viewer.is_visible(n) && is_active_display_node(n))
                        {
                            *score_map.entry(id).or_insert(0.0) += weight;
                        }
                    }
                }
            }
        } else {
            // SQLite's built-in LIKE only case-folds ASCII; filter non-ASCII terms (e.g. Vietnamese) in Rust.
            for (sql, to_node_id, weight) in [
                (
                    "SELECT id, COALESCE(title, '') || ' ' || COALESCE(description, '') FROM bot_tasks ORDER BY updated_at DESC LIMIT 200",
                    task_node_id as fn(&str) -> String,
                    1.0,
                ),
                (
                    "SELECT id, COALESCE(content, '') FROM bot_messages ORDER BY created_at DESC LIMIT 200",
                    msg_node_id as fn(&str) -> String,
                    0.9,
                ),
                (
                    "SELECT id, COALESCE(body, '') FROM group_messages ORDER BY created_at DESC LIMIT 200",
                    gmsg_node_id as fn(&str) -> String,
                    0.9,
                ),
                (
                    "SELECT id, COALESCE(body, '') FROM bot_task_notes ORDER BY created_at DESC LIMIT 200",
                    note_node_id as fn(&str) -> String,
                    0.8,
                ),
            ] {
                if let Ok(rows) = sqlx::query_as::<_, (String, String)>(sql)
                    .fetch_all(pool)
                    .await
                {
                    let mut matched = 0usize;
                    for (raw, text) in rows {
                        if !text.to_lowercase().contains(term) {
                            continue;
                        }
                        let id = to_node_id(&raw);
                        if graph
                            .node(&id)
                            .is_some_and(|n| viewer.is_visible(n) && is_active_display_node(n))
                        {
                            *score_map.entry(id).or_insert(0.0) += weight;
                            matched += 1;
                            if matched >= 8 {
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    let mut ranked: Vec<(&KgNode, f64)> = score_map
        .into_iter()
        .filter_map(|(id, score)| graph.node(&id).map(|n| (n, score)))
        .collect();
    ranked.sort_by(|(na, sa), (nb, sb)| {
        sb.partial_cmp(sa)
            .unwrap_or(Ordering::Equal)
            .then_with(|| nb.event_at.cmp(&na.event_at))
            .then_with(|| na.id.cmp(&nb.id))
    });
    ranked.truncate(limit);

    let mut node_ids: Vec<String> = ranked.iter().map(|(n, _)| n.id.clone()).collect();
    let mut selected: BTreeSet<String> = node_ids.iter().cloned().collect();

    // Attach up to 2 direct visible neighbors per top hit so `find` returns a connected mini-map.
    let seed_copy = node_ids.clone();
    for hit_id in seed_copy {
        let mut added = 0usize;
        for t in graph.neighbors(&hit_id) {
            if added >= 2 || node_ids.len() >= limit + 6 {
                break;
            }
            let Some(n) = graph.node(&t.neighbor_id) else {
                continue;
            };
            if !viewer.is_visible(n)
                || !is_active_display_node(n)
                || (n.kind == NodeKind::Anchor && n.non_transmissive)
            {
                continue;
            }
            if selected.insert(t.neighbor_id.clone()) {
                node_ids.push(t.neighbor_id.clone());
                added += 1;
            }
        }
    }

    let mut edges: Vec<MapSelectedEdge> = graph
        .active_edges()
        .iter()
        .filter(|e| selected.contains(&e.src) && selected.contains(&e.dst))
        .map(|e| MapSelectedEdge {
            src: e.src.clone(),
            rel: e.rel.clone(),
            dst: e.dst.clone(),
            edge_class: e.edge_class,
        })
        .collect();
    edges.sort_by(|a, b| {
        a.src
            .cmp(&b.src)
            .then_with(|| a.rel.cmp(&b.rel))
            .then_with(|| a.dst.cmp(&b.dst))
    });

    let header = format!(
        "## Context Find: \"{trimmed}\" ({} match(es))",
        ranked.len()
    );
    let rendered_text = if node_ids.is_empty() {
        format!("{header}\n(no visible graph matches)")
    } else {
        render_mini_map(&header, &graph, &node_ids, &edges, FIND_TOKEN_BUDGET)
    };
    let token_estimate = estimate_tokens(&rendered_text);

    if let Some(ev) = event_key {
        let _ = record_telemetry(
            pool,
            &TelemetryRecord {
                event_key: ev.to_owned(),
                bot_id: viewer.bot_id.clone(),
                signal_kind: TelemetrySignal::Find,
                node_id: node_ids.first().cloned(),
                was_in_graph: Some(!node_ids.is_empty()),
                shortest_hops: None,
                ppr_score: None,
                cut_reason: None,
            },
        )
        .await;
    }

    Ok(FindResult {
        query: trimmed.to_owned(),
        rendered_text,
        node_ids,
        edges,
        token_estimate,
    })
}

#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;
