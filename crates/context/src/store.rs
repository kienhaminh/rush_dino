use chrono::{DateTime, Duration, Utc};
use sqlx::{Row, SqliteConnection, SqlitePool};
use uuid::Uuid;

use rushdino_common::{AppError, Result};

use crate::{
    extractor::{normalize_file_path, AnchorExtractor, AnchorKind, ExtractedAnchor},
    types::{
        anchor_area_id, anchor_file_id, anchor_pr_id, anchor_subject_id, bot_node_id, gmsg_node_id,
        handoff_node_id, mem_node_id, msg_node_id, note_node_id, obs_node_id, review_node_id,
        task_node_id, truncate_summary, wait_node_id, EdgeClass, EdgeProvenance, MapManifest,
        NodeKind, NodeLayer, ScopeKind, TelemetrySignal, UpsertEdge, UpsertNode, SUMMARY_MAX_CHARS,
    },
};

pub const DEFAULT_HUB_DEGREE_CAP: i64 = 25;

pub async fn upsert_node_in(conn: &mut SqliteConnection, node: &UpsertNode) -> Result<()> {
    let summary = truncate_summary(&node.summary, SUMMARY_MAX_CHARS);
    sqlx::query(
        "INSERT INTO kg_nodes (
             id, kind, layer, summary, status, owner_bot, scope_kind, scope_id, mission_id,
             degree, non_transmissive, event_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 0, 0, ?10, ?11)
         ON CONFLICT(id) DO UPDATE SET
             kind = excluded.kind,
             layer = excluded.layer,
             summary = excluded.summary,
             status = excluded.status,
             owner_bot = excluded.owner_bot,
             scope_kind = excluded.scope_kind,
             scope_id = excluded.scope_id,
             mission_id = COALESCE(excluded.mission_id, kg_nodes.mission_id),
             event_at = excluded.event_at,
             updated_at = excluded.updated_at",
    )
    .bind(&node.id)
    .bind(node.kind.as_str())
    .bind(node.layer.as_str())
    .bind(&summary)
    .bind(&node.status)
    .bind(&node.owner_bot)
    .bind(node.scope_kind.as_str())
    .bind(&node.scope_id)
    .bind(&node.mission_id)
    .bind(&node.event_at)
    .bind(&node.updated_at)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Insert a placeholder node only if absent so FK-constrained edges never fail when
/// referencing entities created in raw SQL or out of order.
#[allow(clippy::too_many_arguments)]
pub async fn ensure_stub_node_in(
    conn: &mut SqliteConnection,
    id: &str,
    kind: NodeKind,
    layer: NodeLayer,
    scope_kind: ScopeKind,
    scope_id: &str,
    summary: &str,
    event_at: &str,
) -> Result<()> {
    let summary = truncate_summary(summary, SUMMARY_MAX_CHARS);
    sqlx::query(
        "INSERT OR IGNORE INTO kg_nodes (
             id, kind, layer, summary, status, owner_bot, scope_kind, scope_id, mission_id,
             degree, non_transmissive, event_at, updated_at
         ) VALUES (?1, ?2, ?3, ?4, NULL, NULL, ?5, ?6, NULL, 0, 0, ?7, ?7)",
    )
    .bind(id)
    .bind(kind.as_str())
    .bind(layer.as_str())
    .bind(&summary)
    .bind(scope_kind.as_str())
    .bind(scope_id)
    .bind(event_at)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

async fn adjust_degree_in(conn: &mut SqliteConnection, node_id: &str, delta: i64) -> Result<()> {
    if delta == 0 {
        return Ok(());
    }
    sqlx::query(
        "UPDATE kg_nodes
         SET degree = MAX(0, degree + ?2),
             non_transmissive = CASE
                 WHEN kind = 'anchor' AND (non_transmissive = 1 OR MAX(0, degree + ?2) > ?3) THEN 1
                 ELSE 0
             END
         WHERE id = ?1",
    )
    .bind(node_id)
    .bind(delta)
    .bind(DEFAULT_HUB_DEGREE_CAP)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

pub async fn upsert_edge_in(conn: &mut SqliteConnection, edge: &UpsertEdge) -> Result<()> {
    if edge.src == edge.dst {
        return Ok(());
    }
    let prior: Option<i64> =
        sqlx::query_scalar("SELECT active FROM kg_edges WHERE src = ?1 AND dst = ?2 AND rel = ?3")
            .bind(&edge.src)
            .bind(&edge.dst)
            .bind(&edge.rel)
            .fetch_optional(&mut *conn)
            .await?;

    sqlx::query(
        "INSERT INTO kg_edges (
             src, dst, rel, edge_class, weight, provenance, active, created_at,
             deactivated_at, deactivation_reason
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, NULL, NULL)
         ON CONFLICT(src, dst, rel) DO UPDATE SET
             edge_class = excluded.edge_class,
             weight = excluded.weight,
             provenance = excluded.provenance,
             active = 1,
             deactivated_at = NULL,
             deactivation_reason = NULL",
    )
    .bind(&edge.src)
    .bind(&edge.dst)
    .bind(&edge.rel)
    .bind(edge.edge_class.as_str())
    .bind(edge.weight)
    .bind(edge.provenance.as_str())
    .bind(&edge.created_at)
    .execute(&mut *conn)
    .await?;

    if prior != Some(1) {
        adjust_degree_in(conn, &edge.src, 1).await?;
        adjust_degree_in(conn, &edge.dst, 1).await?;
    }
    Ok(())
}

pub async fn deactivate_edge_in(
    conn: &mut SqliteConnection,
    src: &str,
    dst: &str,
    rel: &str,
    reason: &str,
    now: &str,
) -> Result<()> {
    let res = sqlx::query(
        "UPDATE kg_edges
         SET active = 0, deactivated_at = ?4, deactivation_reason = ?5
         WHERE src = ?1 AND dst = ?2 AND rel = ?3 AND active = 1",
    )
    .bind(src)
    .bind(dst)
    .bind(rel)
    .bind(now)
    .bind(reason)
    .execute(&mut *conn)
    .await?;

    if res.rows_affected() > 0 {
        adjust_degree_in(conn, src, -1).await?;
        adjust_degree_in(conn, dst, -1).await?;
    }
    Ok(())
}

pub async fn deactivate_edges_by_src_rel_in(
    conn: &mut SqliteConnection,
    src: &str,
    rel: &str,
    reason: &str,
    now: &str,
) -> Result<()> {
    let dsts: Vec<String> =
        sqlx::query_scalar("SELECT dst FROM kg_edges WHERE src = ?1 AND rel = ?2 AND active = 1")
            .bind(src)
            .bind(rel)
            .fetch_all(&mut *conn)
            .await?;

    if dsts.is_empty() {
        return Ok(());
    }

    sqlx::query(
        "UPDATE kg_edges
         SET active = 0, deactivated_at = ?3, deactivation_reason = ?4
         WHERE src = ?1 AND rel = ?2 AND active = 1",
    )
    .bind(src)
    .bind(rel)
    .bind(now)
    .bind(reason)
    .execute(&mut *conn)
    .await?;

    let drop_count = i64::try_from(dsts.len()).unwrap_or(i64::MAX);
    adjust_degree_in(conn, src, -drop_count).await?;
    for dst in dsts {
        adjust_degree_in(conn, &dst, -1).await?;
    }
    Ok(())
}

pub async fn delete_node_in(conn: &mut SqliteConnection, node_id: &str) -> Result<()> {
    let outgoing: Vec<String> =
        sqlx::query_scalar("SELECT dst FROM kg_edges WHERE src = ?1 AND active = 1")
            .bind(node_id)
            .fetch_all(&mut *conn)
            .await?;
    let incoming: Vec<String> =
        sqlx::query_scalar("SELECT src FROM kg_edges WHERE dst = ?1 AND active = 1")
            .bind(node_id)
            .fetch_all(&mut *conn)
            .await?;

    for other in outgoing.into_iter().chain(incoming) {
        if other != node_id {
            adjust_degree_in(conn, &other, -1).await?;
        }
    }

    sqlx::query("DELETE FROM kg_nodes WHERE id = ?1")
        .bind(node_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn recompute_degrees(pool: &SqlitePool) -> Result<()> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    // Separate lookups use the active src and dst indexes. Count a self-loop only once.
    sqlx::query(
        "UPDATE kg_nodes
         SET degree = (SELECT COUNT(*) FROM kg_edges WHERE active = 1 AND src = kg_nodes.id)
                    + (SELECT COUNT(*) FROM kg_edges WHERE active = 1 AND dst = kg_nodes.id AND src <> dst)",
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE kg_nodes
         SET non_transmissive = CASE
             WHEN kind = 'anchor' AND (non_transmissive = 1 OR degree > ?1) THEN 1
             ELSE 0
         END",
    )
    .bind(DEFAULT_HUB_DEGREE_CAP)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

struct AnchorLinkMeta<'a> {
    rel: &'a str,
    edge_class: EdgeClass,
    provenance: EdgeProvenance,
    weight: f64,
    scope_kind: ScopeKind,
    scope_id: &'a str,
    now: &'a str,
}

async fn upsert_anchor_and_link_in(
    conn: &mut SqliteConnection,
    src_id: &str,
    anchor: &ExtractedAnchor,
    meta: AnchorLinkMeta<'_>,
) -> Result<()> {
    upsert_node_in(
        conn,
        &UpsertNode {
            id: anchor.id.clone(),
            kind: NodeKind::Anchor,
            layer: NodeLayer::Entity,
            summary: anchor.label.clone(),
            status: None,
            owner_bot: None,
            scope_kind: meta.scope_kind,
            scope_id: meta.scope_id.to_owned(),
            mission_id: None,
            event_at: meta.now.to_owned(),
            updated_at: meta.now.to_owned(),
        },
    )
    .await?;
    upsert_edge_in(
        conn,
        &UpsertEdge {
            src: src_id.to_owned(),
            dst: anchor.id.clone(),
            rel: meta.rel.to_owned(),
            edge_class: meta.edge_class,
            weight: meta.weight,
            provenance: meta.provenance,
            created_at: meta.now.to_owned(),
        },
    )
    .await
}

fn anchor_scope_for(scope_kind: ScopeKind, scope_id: &str) -> (ScopeKind, String) {
    match scope_kind {
        ScopeKind::OutsideSafe => (ScopeKind::OutsideSafe, String::new()),
        ScopeKind::Group | ScopeKind::Channel | ScopeKind::Space => {
            (scope_kind, scope_id.to_owned())
        }
        ScopeKind::Bot => (ScopeKind::Bot, scope_id.to_owned()),
        ScopeKind::Global | ScopeKind::Team => (ScopeKind::Team, String::new()),
    }
}

struct AnchorScan<'a> {
    text: &'a str,
    excluded_quotes: &'a [String],
    extractor: &'a AnchorExtractor,
    scope_kind: ScopeKind,
    scope_id: &'a str,
    now: &'a str,
}

async fn link_extracted_anchors_in(
    conn: &mut SqliteConnection,
    src_id: &str,
    scan: AnchorScan<'_>,
) -> Result<()> {
    let (a_scope, a_scope_id) = anchor_scope_for(scan.scope_kind, scan.scope_id);
    for anchor in scan.extractor.extract(scan.text, scan.excluded_quotes) {
        upsert_anchor_and_link_in(
            conn,
            src_id,
            &anchor,
            AnchorLinkMeta {
                rel: "mentions",
                edge_class: EdgeClass::Anchor,
                provenance: EdgeProvenance::Extractor,
                weight: 0.45,
                scope_kind: a_scope,
                scope_id: &a_scope_id,
                now: scan.now,
            },
        )
        .await?;
    }
    Ok(())
}

fn normalize_slug_tag(raw: &str) -> Option<String> {
    let s = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>();
    let collapsed = s
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    (collapsed.len() >= 2).then_some(collapsed)
}

#[derive(Debug, Clone)]
pub struct BotGraphRecord {
    pub id: String,
    pub slug: String,
    pub display_name: String,
    pub description: String,
    pub reports_to: Option<String>,
    pub updated_at: String,
}

pub async fn sync_bot_in(conn: &mut SqliteConnection, rec: &BotGraphRecord) -> Result<()> {
    let id = bot_node_id(&rec.id);
    let label = if rec.description.trim().is_empty() {
        format!("@{} ({})", rec.slug, rec.display_name)
    } else {
        format!("@{}: {}", rec.slug, rec.description.trim())
    };
    upsert_node_in(
        conn,
        &UpsertNode {
            id: id.clone(),
            kind: NodeKind::Bot,
            layer: NodeLayer::Entity,
            summary: label,
            status: Some("ready".to_owned()),
            owner_bot: Some(rec.id.clone()),
            scope_kind: ScopeKind::Team,
            scope_id: String::new(),
            mission_id: None,
            event_at: rec.updated_at.clone(),
            updated_at: rec.updated_at.clone(),
        },
    )
    .await?;

    deactivate_edges_by_src_rel_in(conn, &id, "reports_to", "bot updated", &rec.updated_at).await?;
    if let Some(manager) = rec
        .reports_to
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let mgr_id = bot_node_id(manager);
        ensure_stub_node_in(
            conn,
            &mgr_id,
            NodeKind::Bot,
            NodeLayer::Entity,
            ScopeKind::Team,
            "",
            &format!("@{manager}"),
            &rec.updated_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: id,
                dst: mgr_id,
                rel: "reports_to".to_owned(),
                edge_class: EdgeClass::Structural,
                weight: 0.70,
                provenance: EdgeProvenance::DbFk,
                created_at: rec.updated_at.clone(),
            },
        )
        .await?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct TaskGraphRecord {
    pub id: String,
    pub title: String,
    pub description: String,
    pub status: String,
    pub assigned_agent: Option<String>,
    pub parent_id: Option<String>,
    pub origin_group_id: Option<String>,
    pub origin_channel_id: Option<String>,
    pub last_message_id: Option<String>,
    pub areas: Vec<String>,
    pub labels: Vec<String>,
    pub mission_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

pub async fn sync_bot_task_in(
    conn: &mut SqliteConnection,
    rec: &TaskGraphRecord,
    extractor: &AnchorExtractor,
) -> Result<()> {
    let id = task_node_id(&rec.id);
    let (scope_kind, scope_id) = if let Some(group) = rec
        .origin_group_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        (ScopeKind::Group, group.to_owned())
    } else if let Some(chan) = rec
        .origin_channel_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        (ScopeKind::Channel, chan.to_owned())
    } else {
        (ScopeKind::Team, String::new())
    };

    upsert_node_in(
        conn,
        &UpsertNode {
            id: id.clone(),
            kind: NodeKind::Task,
            layer: NodeLayer::Operational,
            summary: rec.title.clone(),
            status: Some(rec.status.clone()),
            owner_bot: rec.assigned_agent.clone(),
            scope_kind,
            scope_id: scope_id.clone(),
            mission_id: rec.mission_id.clone(),
            event_at: rec.updated_at.clone(),
            updated_at: rec.updated_at.clone(),
        },
    )
    .await?;

    deactivate_edges_by_src_rel_in(conn, &id, "assigned_to", "task updated", &rec.updated_at)
        .await?;
    if let Some(agent) = rec
        .assigned_agent
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let bot_id = bot_node_id(agent);
        ensure_stub_node_in(
            conn,
            &bot_id,
            NodeKind::Bot,
            NodeLayer::Entity,
            ScopeKind::Team,
            "",
            &format!("@{agent}"),
            &rec.updated_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: id.clone(),
                dst: bot_id,
                rel: "assigned_to".to_owned(),
                edge_class: EdgeClass::Structural,
                weight: 0.70,
                provenance: EdgeProvenance::DbFk,
                created_at: rec.updated_at.clone(),
            },
        )
        .await?;
    }

    if let Some(parent) = rec
        .parent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parent_node = task_node_id(parent);
        ensure_stub_node_in(
            conn,
            &parent_node,
            NodeKind::Task,
            NodeLayer::Operational,
            scope_kind,
            &scope_id,
            &format!("Task {parent}"),
            &rec.created_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: id.clone(),
                dst: parent_node,
                rel: "subtask_of".to_owned(),
                edge_class: EdgeClass::Structural,
                weight: 0.85,
                provenance: EdgeProvenance::DbFk,
                created_at: rec.created_at.clone(),
            },
        )
        .await?;
    }

    if let Some(msg_id) = rec
        .last_message_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let msg_node = msg_node_id(msg_id);
        ensure_stub_node_in(
            conn,
            &msg_node,
            NodeKind::Msg,
            NodeLayer::Operational,
            scope_kind,
            &scope_id,
            &format!("Message {msg_id}"),
            &rec.updated_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: id.clone(),
                dst: msg_node,
                rel: "spawned_by".to_owned(),
                edge_class: EdgeClass::Causal,
                weight: 1.00,
                provenance: EdgeProvenance::Runtime,
                created_at: rec.updated_at.clone(),
            },
        )
        .await?;
    }

    for tag in rec.areas.iter().chain(rec.labels.iter()) {
        if let Some(slug) = normalize_slug_tag(tag) {
            let anchor = ExtractedAnchor {
                id: anchor_area_id(&slug),
                kind: AnchorKind::Area,
                label: tag.trim().to_owned(),
            };
            let (a_scope, a_scope_id) = anchor_scope_for(scope_kind, &scope_id);
            upsert_anchor_and_link_in(
                conn,
                &id,
                &anchor,
                AnchorLinkMeta {
                    rel: "mentions",
                    edge_class: EdgeClass::Anchor,
                    provenance: EdgeProvenance::DbFk,
                    weight: 0.45,
                    scope_kind: a_scope,
                    scope_id: &a_scope_id,
                    now: &rec.updated_at,
                },
            )
            .await?;
        }
    }

    let combined = format!("{}\n{}", rec.title, rec.description);
    link_extracted_anchors_in(
        conn,
        &id,
        AnchorScan {
            text: &combined,
            excluded_quotes: &[],
            extractor,
            scope_kind,
            scope_id: &scope_id,
            now: &rec.updated_at,
        },
    )
    .await
}

#[derive(Debug, Clone)]
pub struct TaskNoteGraphRecord {
    pub id: String,
    pub task_id: String,
    pub author: String,
    pub body: String,
    pub kind: String,
    pub reply_to_note_id: Option<String>,
    pub created_at: String,
}

pub async fn sync_task_note_in(
    conn: &mut SqliteConnection,
    rec: &TaskNoteGraphRecord,
    extractor: &AnchorExtractor,
) -> Result<()> {
    let task_id = task_node_id(&rec.task_id);
    ensure_stub_node_in(
        conn,
        &task_id,
        NodeKind::Task,
        NodeLayer::Operational,
        ScopeKind::Team,
        "",
        &format!("Task {}", rec.task_id),
        &rec.created_at,
    )
    .await?;

    let (scope_kind, scope_id): (ScopeKind, String) = sqlx::query_as::<_, (String, String)>(
        "SELECT scope_kind, scope_id FROM kg_nodes WHERE id = ?1",
    )
    .bind(&task_id)
    .fetch_optional(&mut *conn)
    .await?
    .and_then(|(sk, sid)| ScopeKind::parse(&sk).map(|parsed| (parsed, sid)))
    .unwrap_or((ScopeKind::Team, String::new()));

    let id = note_node_id(&rec.id);
    upsert_node_in(
        conn,
        &UpsertNode {
            id: id.clone(),
            kind: NodeKind::Note,
            layer: NodeLayer::Operational,
            summary: format!("{}: {}", rec.author, rec.body),
            status: Some(rec.kind.clone()),
            owner_bot: Some(rec.author.clone()),
            scope_kind,
            scope_id: scope_id.clone(),
            mission_id: None,
            event_at: rec.created_at.clone(),
            updated_at: rec.created_at.clone(),
        },
    )
    .await?;

    upsert_edge_in(
        conn,
        &UpsertEdge {
            src: id.clone(),
            dst: task_id,
            rel: "note_on".to_owned(),
            edge_class: EdgeClass::Structural,
            weight: 0.75,
            provenance: EdgeProvenance::DbFk,
            created_at: rec.created_at.clone(),
        },
    )
    .await?;

    if let Some(parent) = rec
        .reply_to_note_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parent_id = note_node_id(parent);
        ensure_stub_node_in(
            conn,
            &parent_id,
            NodeKind::Note,
            NodeLayer::Operational,
            scope_kind,
            &scope_id,
            &format!("Note {parent}"),
            &rec.created_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: id.clone(),
                dst: parent_id,
                rel: "reply_to".to_owned(),
                edge_class: EdgeClass::Structural,
                weight: 0.75,
                provenance: EdgeProvenance::DbFk,
                created_at: rec.created_at.clone(),
            },
        )
        .await?;
    }

    if rec.kind != "system_event" {
        link_extracted_anchors_in(
            conn,
            &id,
            AnchorScan {
                text: &rec.body,
                excluded_quotes: &[],
                extractor,
                scope_kind,
                scope_id: &scope_id,
                now: &rec.created_at,
            },
        )
        .await?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct TaskWaitGraphRecord {
    pub task_id: String,
    pub owner: String,
    pub waiting_for: String,
    pub dependency_id: Option<String>,
    pub review_id: Option<String>,
    pub reason: String,
    pub state: String,
    pub created_at: String,
}

pub async fn sync_task_wait_in(
    conn: &mut SqliteConnection,
    rec: &TaskWaitGraphRecord,
) -> Result<()> {
    let task_id = task_node_id(&rec.task_id);
    ensure_stub_node_in(
        conn,
        &task_id,
        NodeKind::Task,
        NodeLayer::Operational,
        ScopeKind::Team,
        "",
        &format!("Task {}", rec.task_id),
        &rec.created_at,
    )
    .await?;

    deactivate_edges_by_src_rel_in(
        conn,
        &task_id,
        "blocked_by",
        "wait state updated",
        &rec.created_at,
    )
    .await?;
    deactivate_edges_by_src_rel_in(
        conn,
        &task_id,
        "waiting_on",
        "wait state updated",
        &rec.created_at,
    )
    .await?;

    let wait_id = wait_node_id(&rec.task_id);
    upsert_node_in(
        conn,
        &UpsertNode {
            id: wait_id.clone(),
            kind: NodeKind::Wait,
            layer: NodeLayer::Operational,
            summary: format!("waiting for {}: {}", rec.waiting_for, rec.reason),
            status: Some(rec.state.clone()),
            owner_bot: Some(rec.owner.clone()),
            scope_kind: ScopeKind::Team,
            scope_id: String::new(),
            mission_id: None,
            event_at: rec.created_at.clone(),
            updated_at: rec.created_at.clone(),
        },
    )
    .await?;

    let active = matches!(rec.state.as_str(), "waiting" | "overdue");
    if !active {
        deactivate_edges_by_src_rel_in(
            conn,
            &wait_id,
            "wait_for_task",
            "wait closed",
            &rec.created_at,
        )
        .await?;
        return Ok(());
    }

    upsert_edge_in(
        conn,
        &UpsertEdge {
            src: wait_id,
            dst: task_id.clone(),
            rel: "wait_for_task".to_owned(),
            edge_class: EdgeClass::Structural,
            weight: 0.70,
            provenance: EdgeProvenance::DbFk,
            created_at: rec.created_at.clone(),
        },
    )
    .await?;

    if let Some(dep) = rec
        .dependency_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let dep_id = task_node_id(dep);
        ensure_stub_node_in(
            conn,
            &dep_id,
            NodeKind::Task,
            NodeLayer::Operational,
            ScopeKind::Team,
            "",
            &format!("Task {dep}"),
            &rec.created_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: task_id.clone(),
                dst: dep_id,
                rel: "blocked_by".to_owned(),
                edge_class: EdgeClass::Causal,
                weight: 1.00,
                provenance: EdgeProvenance::DbFk,
                created_at: rec.created_at.clone(),
            },
        )
        .await?;
    }

    if let Some(rev) = rec
        .review_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let rev_id = review_node_id(rev);
        ensure_stub_node_in(
            conn,
            &rev_id,
            NodeKind::Review,
            NodeLayer::Operational,
            ScopeKind::Team,
            "",
            &format!("Review {rev}"),
            &rec.created_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: task_id.clone(),
                dst: rev_id,
                rel: "waiting_on".to_owned(),
                edge_class: EdgeClass::Causal,
                weight: 0.95,
                provenance: EdgeProvenance::DbFk,
                created_at: rec.created_at.clone(),
            },
        )
        .await?;
    }

    if !rec.waiting_for.trim().is_empty() && rec.waiting_for != "operator" {
        let peer_id = bot_node_id(&rec.waiting_for);
        ensure_stub_node_in(
            conn,
            &peer_id,
            NodeKind::Bot,
            NodeLayer::Entity,
            ScopeKind::Team,
            "",
            &format!("@{}", rec.waiting_for),
            &rec.created_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: task_id,
                dst: peer_id,
                rel: "waiting_on".to_owned(),
                edge_class: EdgeClass::Causal,
                weight: 0.90,
                provenance: EdgeProvenance::DbFk,
                created_at: rec.created_at.clone(),
            },
        )
        .await?;
    }

    Ok(())
}

#[derive(Debug, Clone)]
pub struct DocumentReviewGraphRecord {
    pub id: String,
    pub space_id: String,
    pub path: String,
    pub task_id: String,
    pub reviewer: String,
    pub status: String,
    pub comment: Option<String>,
    pub event_at: String,
}

pub async fn sync_document_review_in(
    conn: &mut SqliteConnection,
    rec: &DocumentReviewGraphRecord,
) -> Result<()> {
    let id = review_node_id(&rec.id);
    let task_id = task_node_id(&rec.task_id);
    ensure_stub_node_in(
        conn,
        &task_id,
        NodeKind::Task,
        NodeLayer::Operational,
        ScopeKind::Team,
        "",
        &format!("Task {}", rec.task_id),
        &rec.event_at,
    )
    .await?;

    let summary = match rec
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(comment) => format!("{} by @{}: {}", rec.status, rec.reviewer, comment),
        None => format!("{} on {} by @{}", rec.status, rec.path, rec.reviewer),
    };

    upsert_node_in(
        conn,
        &UpsertNode {
            id: id.clone(),
            kind: NodeKind::Review,
            layer: NodeLayer::Operational,
            summary,
            status: Some(rec.status.clone()),
            owner_bot: Some(rec.reviewer.clone()),
            scope_kind: ScopeKind::Space,
            scope_id: rec.space_id.clone(),
            mission_id: None,
            event_at: rec.event_at.clone(),
            updated_at: rec.event_at.clone(),
        },
    )
    .await?;

    if let Some(norm) = normalize_file_path(&rec.path) {
        let anchor = ExtractedAnchor {
            id: anchor_file_id(&norm),
            kind: AnchorKind::File,
            label: norm,
        };
        upsert_anchor_and_link_in(
            conn,
            &id,
            &anchor,
            AnchorLinkMeta {
                rel: "mentions",
                edge_class: EdgeClass::Anchor,
                provenance: EdgeProvenance::DbFk,
                weight: 0.45,
                scope_kind: ScopeKind::Space,
                scope_id: &rec.space_id,
                now: &rec.event_at,
            },
        )
        .await?;
    }

    match rec.status.as_str() {
        "approved" => {
            deactivate_edge_in(
                conn,
                &id,
                &task_id,
                "caused_rework",
                "review approved",
                &rec.event_at,
            )
            .await?;
            upsert_edge_in(
                conn,
                &UpsertEdge {
                    src: id,
                    dst: task_id,
                    rel: "unblocked".to_owned(),
                    edge_class: EdgeClass::Causal,
                    weight: 0.95,
                    provenance: EdgeProvenance::Runtime,
                    created_at: rec.event_at.clone(),
                },
            )
            .await?;
        }
        "changes_requested" => {
            upsert_edge_in(
                conn,
                &UpsertEdge {
                    src: id,
                    dst: task_id,
                    rel: "caused_rework".to_owned(),
                    edge_class: EdgeClass::Causal,
                    weight: 1.00,
                    provenance: EdgeProvenance::Runtime,
                    created_at: rec.event_at.clone(),
                },
            )
            .await?;
        }
        _ => {
            upsert_edge_in(
                conn,
                &UpsertEdge {
                    src: task_id,
                    dst: id,
                    rel: "waiting_on".to_owned(),
                    edge_class: EdgeClass::Causal,
                    weight: 0.90,
                    provenance: EdgeProvenance::DbFk,
                    created_at: rec.event_at.clone(),
                },
            )
            .await?;
        }
    }
    Ok(())
}

pub async fn sync_task_evidence_in(
    conn: &mut SqliteConnection,
    task_id: &str,
    urls: &[String],
    merged: &[String],
    scope_kind: ScopeKind,
    scope_id: &str,
    now: &str,
) -> Result<()> {
    let task_node = task_node_id(task_id);
    ensure_stub_node_in(
        conn,
        &task_node,
        NodeKind::Task,
        NodeLayer::Operational,
        scope_kind,
        scope_id,
        &format!("Task {task_id}"),
        now,
    )
    .await?;

    deactivate_edges_by_src_rel_in(conn, &task_node, "has_evidence", "evidence updated", now)
        .await?;

    let extractor = AnchorExtractor::default();
    let (a_scope, a_scope_id) = anchor_scope_for(scope_kind, scope_id);
    for url in urls.iter().chain(merged.iter()) {
        let anchors = extractor.extract(url, &[]);
        if anchors.is_empty() {
            let trimmed = url.trim();
            if trimmed.is_empty() {
                continue;
            }
            let anchor = ExtractedAnchor {
                id: anchor_pr_id(trimmed),
                kind: AnchorKind::Pr,
                label: trimmed.to_owned(),
            };
            upsert_anchor_and_link_in(
                conn,
                &task_node,
                &anchor,
                AnchorLinkMeta {
                    rel: "has_evidence",
                    edge_class: EdgeClass::Structural,
                    provenance: EdgeProvenance::DbFk,
                    weight: 0.80,
                    scope_kind: a_scope,
                    scope_id: &a_scope_id,
                    now,
                },
            )
            .await?;
        } else {
            for anchor in anchors {
                upsert_anchor_and_link_in(
                    conn,
                    &task_node,
                    &anchor,
                    AnchorLinkMeta {
                        rel: "has_evidence",
                        edge_class: EdgeClass::Structural,
                        provenance: EdgeProvenance::DbFk,
                        weight: 0.80,
                        scope_kind: a_scope,
                        scope_id: &a_scope_id,
                        now,
                    },
                )
                .await?;
            }
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct AgentMessageGraphRecord {
    pub id: String,
    pub from_agent: String,
    pub to_agent: String,
    pub content: String,
    pub kind: String,
    pub reply_to_message_id: Option<String>,
    pub mission_id: Option<String>,
    pub artifact_refs: Vec<String>,
    pub root_chat_conversation_id: Option<String>,
    pub created_at: String,
}

pub async fn sync_agent_message_in(
    conn: &mut SqliteConnection,
    rec: &AgentMessageGraphRecord,
    extractor: &AnchorExtractor,
) -> Result<()> {
    let id = msg_node_id(&rec.id);
    let (scope_kind, scope_id) = if let Some(ch) = rec
        .from_agent
        .strip_prefix("channel:")
        .or_else(|| rec.to_agent.strip_prefix("channel:"))
    {
        (ScopeKind::Channel, ch.to_owned())
    } else if rec
        .root_chat_conversation_id
        .as_deref()
        .is_some_and(|c| c.starts_with("group:"))
    {
        let group = rec
            .root_chat_conversation_id
            .as_deref()
            .and_then(|c| c.strip_prefix("group:"))
            .and_then(|rest| rest.split(':').next())
            .unwrap_or("")
            .to_owned();
        if group.is_empty() {
            (ScopeKind::Team, String::new())
        } else {
            (ScopeKind::Group, group)
        }
    } else {
        (ScopeKind::Team, String::new())
    };

    upsert_node_in(
        conn,
        &UpsertNode {
            id: id.clone(),
            kind: NodeKind::Msg,
            layer: NodeLayer::Operational,
            summary: format!("@{} -> @{}: {}", rec.from_agent, rec.to_agent, rec.content),
            status: Some(rec.kind.clone()),
            owner_bot: Some(rec.to_agent.clone()),
            scope_kind,
            scope_id: scope_id.clone(),
            mission_id: rec.mission_id.clone(),
            event_at: rec.created_at.clone(),
            updated_at: rec.created_at.clone(),
        },
    )
    .await?;

    if let Some(parent) = rec
        .reply_to_message_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parent_id = msg_node_id(parent);
        ensure_stub_node_in(
            conn,
            &parent_id,
            NodeKind::Msg,
            NodeLayer::Operational,
            scope_kind,
            &scope_id,
            &format!("Message {parent}"),
            &rec.created_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: id.clone(),
                dst: parent_id,
                rel: "reply_to".to_owned(),
                edge_class: EdgeClass::Structural,
                weight: 0.75,
                provenance: EdgeProvenance::DbFk,
                created_at: rec.created_at.clone(),
            },
        )
        .await?;
    }

    let (a_scope, a_scope_id) = anchor_scope_for(scope_kind, &scope_id);
    for path in &rec.artifact_refs {
        if let Some(norm) = normalize_file_path(path) {
            let anchor = ExtractedAnchor {
                id: anchor_file_id(&norm),
                kind: AnchorKind::File,
                label: norm,
            };
            upsert_anchor_and_link_in(
                conn,
                &id,
                &anchor,
                AnchorLinkMeta {
                    rel: "refs_artifact",
                    edge_class: EdgeClass::Structural,
                    provenance: EdgeProvenance::DbFk,
                    weight: 0.75,
                    scope_kind: a_scope,
                    scope_id: &a_scope_id,
                    now: &rec.created_at,
                },
            )
            .await?;
        }
    }

    link_extracted_anchors_in(
        conn,
        &id,
        AnchorScan {
            text: &rec.content,
            excluded_quotes: &[],
            extractor,
            scope_kind,
            scope_id: &scope_id,
            now: &rec.created_at,
        },
    )
    .await
}

#[derive(Debug, Clone)]
pub struct GroupMessageGraphRecord {
    pub id: String,
    pub group_id: String,
    pub author: String,
    pub body: String,
    pub parent_id: Option<String>,
    pub created_at: String,
}

pub async fn sync_group_message_in(
    conn: &mut SqliteConnection,
    rec: &GroupMessageGraphRecord,
    extractor: &AnchorExtractor,
) -> Result<()> {
    let id = gmsg_node_id(&rec.id);
    upsert_node_in(
        conn,
        &UpsertNode {
            id: id.clone(),
            kind: NodeKind::Gmsg,
            layer: NodeLayer::Operational,
            summary: format!("@{}: {}", rec.author, rec.body),
            status: None,
            owner_bot: Some(rec.author.clone()),
            scope_kind: ScopeKind::Group,
            scope_id: rec.group_id.clone(),
            mission_id: None,
            event_at: rec.created_at.clone(),
            updated_at: rec.created_at.clone(),
        },
    )
    .await?;

    if let Some(parent) = rec
        .parent_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parent_id = gmsg_node_id(parent);
        ensure_stub_node_in(
            conn,
            &parent_id,
            NodeKind::Gmsg,
            NodeLayer::Operational,
            ScopeKind::Group,
            &rec.group_id,
            &format!("Group message {parent}"),
            &rec.created_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: id.clone(),
                dst: parent_id,
                rel: "reply_to".to_owned(),
                edge_class: EdgeClass::Structural,
                weight: 0.75,
                provenance: EdgeProvenance::DbFk,
                created_at: rec.created_at.clone(),
            },
        )
        .await?;
    }

    link_extracted_anchors_in(
        conn,
        &id,
        AnchorScan {
            text: &rec.body,
            excluded_quotes: &[],
            extractor,
            scope_kind: ScopeKind::Group,
            scope_id: &rec.group_id,
            now: &rec.created_at,
        },
    )
    .await
}

pub async fn link_wake_origin_in(
    conn: &mut SqliteConnection,
    src_node_id: &str,
    rel: &str,
    dst_node_id: &str,
    now: &str,
) -> Result<()> {
    let src_kind = src_node_id
        .split(':')
        .next()
        .and_then(NodeKind::parse)
        .unwrap_or(NodeKind::Msg);
    let dst_kind = dst_node_id
        .split(':')
        .next()
        .and_then(NodeKind::parse)
        .unwrap_or(NodeKind::Msg);

    ensure_stub_node_in(
        conn,
        src_node_id,
        src_kind,
        src_kind.default_layer(),
        ScopeKind::Team,
        "",
        src_node_id,
        now,
    )
    .await?;
    ensure_stub_node_in(
        conn,
        dst_node_id,
        dst_kind,
        dst_kind.default_layer(),
        ScopeKind::Team,
        "",
        dst_node_id,
        now,
    )
    .await?;

    upsert_edge_in(
        conn,
        &UpsertEdge {
            src: src_node_id.to_owned(),
            dst: dst_node_id.to_owned(),
            rel: rel.to_owned(),
            edge_class: EdgeClass::Causal,
            weight: 0.95,
            provenance: EdgeProvenance::Runtime,
            created_at: now.to_owned(),
        },
    )
    .await
}

#[derive(Debug, Clone)]
pub struct HandoffGraphRecord {
    pub revision_id: String,
    pub parent_revision: Option<String>,
    pub recipient: String,
    pub author: String,
    pub scope_kind: String,
    pub scope_id: String,
    pub content: String,
    pub created_at: String,
}

pub async fn sync_handoff_revision_in(
    conn: &mut SqliteConnection,
    rec: &HandoffGraphRecord,
) -> Result<()> {
    let id = handoff_node_id(&rec.revision_id);
    let (scope_kind, scope_id) = match rec.scope_kind.as_str() {
        "mission" | "space" => (ScopeKind::Space, rec.scope_id.clone()),
        "group" => (ScopeKind::Group, rec.scope_id.clone()),
        "channel" => (ScopeKind::Channel, rec.scope_id.clone()),
        "bot" => (ScopeKind::Bot, rec.recipient.clone()),
        _ => (ScopeKind::Team, String::new()),
    };

    upsert_node_in(
        conn,
        &UpsertNode {
            id: id.clone(),
            kind: NodeKind::Handoff,
            layer: NodeLayer::Operational,
            summary: format!("@{}: {}", rec.author, rec.content),
            status: Some("active".to_owned()),
            owner_bot: Some(rec.recipient.clone()),
            scope_kind,
            scope_id: scope_id.clone(),
            mission_id: (rec.scope_kind == "mission").then(|| rec.scope_id.clone()),
            event_at: rec.created_at.clone(),
            updated_at: rec.created_at.clone(),
        },
    )
    .await?;

    if let Some(parent) = rec
        .parent_revision
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parent_id = handoff_node_id(parent);
        ensure_stub_node_in(
            conn,
            &parent_id,
            NodeKind::Handoff,
            NodeLayer::Operational,
            scope_kind,
            &scope_id,
            &format!("Handoff {parent}"),
            &rec.created_at,
        )
        .await?;
        sqlx::query("UPDATE kg_nodes SET status = 'superseded' WHERE id = ?1")
            .bind(&parent_id)
            .execute(&mut *conn)
            .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: id,
                dst: parent_id,
                rel: "supersedes".to_owned(),
                edge_class: EdgeClass::Causal,
                weight: 1.00,
                provenance: EdgeProvenance::DbFk,
                created_at: rec.created_at.clone(),
            },
        )
        .await?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct ObservationGraphRecord {
    pub id: String,
    pub provenance: String,
    pub kind: String,
    pub content: String,
    pub agent_id: Option<String>,
    pub message_id: Option<String>,
    pub third_party_quotes: Vec<String>,
    pub created_at: String,
}

pub async fn sync_observation_in(
    conn: &mut SqliteConnection,
    rec: &ObservationGraphRecord,
    extractor: &AnchorExtractor,
) -> Result<()> {
    let id = obs_node_id(&rec.id);
    let (scope_kind, scope_id) = match rec.provenance.as_str() {
        "third_party" => (ScopeKind::OutsideSafe, String::new()),
        _ => match rec
            .agent_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(bot) => (ScopeKind::Bot, bot.to_owned()),
            None => (ScopeKind::Team, String::new()),
        },
    };

    upsert_node_in(
        conn,
        &UpsertNode {
            id: id.clone(),
            kind: NodeKind::Obs,
            layer: NodeLayer::Memory,
            summary: format!("{}: {}", rec.kind, rec.content),
            status: Some("active".to_owned()),
            owner_bot: rec.agent_id.clone(),
            scope_kind,
            scope_id: scope_id.clone(),
            mission_id: None,
            event_at: rec.created_at.clone(),
            updated_at: rec.created_at.clone(),
        },
    )
    .await?;

    if matches!(rec.kind.as_str(), "correction" | "rejection") {
        if let Some(msg) = rec
            .message_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let msg_id = msg_node_id(msg);
            ensure_stub_node_in(
                conn,
                &msg_id,
                NodeKind::Msg,
                NodeLayer::Operational,
                ScopeKind::Team,
                "",
                &format!("Message {msg}"),
                &rec.created_at,
            )
            .await?;
            upsert_edge_in(
                conn,
                &UpsertEdge {
                    src: id.clone(),
                    dst: msg_id,
                    rel: "corrected".to_owned(),
                    edge_class: EdgeClass::Causal,
                    weight: 1.00,
                    provenance: EdgeProvenance::Runtime,
                    created_at: rec.created_at.clone(),
                },
            )
            .await?;
        }
    }

    link_extracted_anchors_in(
        conn,
        &id,
        AnchorScan {
            text: &rec.content,
            excluded_quotes: &rec.third_party_quotes,
            extractor,
            scope_kind,
            scope_id: &scope_id,
            now: &rec.created_at,
        },
    )
    .await
}

#[derive(Debug, Clone)]
pub struct DerivedRecordGraphRecord {
    pub id: String,
    pub kind: String,
    pub subject: String,
    pub memory_scope: String,
    pub tier: String,
    pub text: String,
    pub status: String,
    pub evidence: Vec<String>,
    pub team_delivery_eligible: bool,
    pub supersedes_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

pub async fn sync_derived_record_in(
    conn: &mut SqliteConnection,
    rec: &DerivedRecordGraphRecord,
    extractor: &AnchorExtractor,
) -> Result<()> {
    let id = mem_node_id(&rec.id);
    let (scope_kind, scope_id) = if rec.team_delivery_eligible && rec.memory_scope == "general" {
        (ScopeKind::Global, String::new())
    } else if let Some(space) = rec.memory_scope.strip_prefix("space:") {
        (ScopeKind::Space, space.to_owned())
    } else if let Some(bot) = rec.memory_scope.strip_prefix("bot:") {
        (ScopeKind::Bot, bot.to_owned())
    } else {
        (ScopeKind::Team, String::new())
    };

    upsert_node_in(
        conn,
        &UpsertNode {
            id: id.clone(),
            kind: NodeKind::Mem,
            layer: NodeLayer::Memory,
            summary: format!("{} ({}): {}", rec.kind, rec.tier, rec.text),
            status: Some(rec.status.clone()),
            owner_bot: rec.memory_scope.strip_prefix("bot:").map(str::to_owned),
            scope_kind,
            scope_id: scope_id.clone(),
            mission_id: None,
            event_at: rec.updated_at.clone(),
            updated_at: rec.updated_at.clone(),
        },
    )
    .await?;

    for obs_id_raw in &rec.evidence {
        let obs_id = obs_node_id(obs_id_raw);
        ensure_stub_node_in(
            conn,
            &obs_id,
            NodeKind::Obs,
            NodeLayer::Memory,
            scope_kind,
            &scope_id,
            &format!("Observation {obs_id_raw}"),
            &rec.created_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: id.clone(),
                dst: obs_id,
                rel: "distilled_from".to_owned(),
                edge_class: EdgeClass::Causal,
                weight: 0.95,
                provenance: EdgeProvenance::Dreaming,
                created_at: rec.created_at.clone(),
            },
        )
        .await?;
    }

    if let Some(slug) = normalize_slug_tag(&rec.subject) {
        let anchor = ExtractedAnchor {
            id: anchor_subject_id(&slug),
            kind: AnchorKind::Subject,
            label: rec.subject.clone(),
        };
        let (a_scope, a_scope_id) = anchor_scope_for(scope_kind, &scope_id);
        upsert_anchor_and_link_in(
            conn,
            &id,
            &anchor,
            AnchorLinkMeta {
                rel: "mentions",
                edge_class: EdgeClass::Anchor,
                provenance: EdgeProvenance::DbFk,
                weight: 0.45,
                scope_kind: a_scope,
                scope_id: &a_scope_id,
                now: &rec.updated_at,
            },
        )
        .await?;
    }

    if let Some(old_raw) = rec
        .supersedes_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let old_id = mem_node_id(old_raw);
        ensure_stub_node_in(
            conn,
            &old_id,
            NodeKind::Mem,
            NodeLayer::Memory,
            scope_kind,
            &scope_id,
            &format!("Memory {old_raw}"),
            &rec.created_at,
        )
        .await?;
        upsert_edge_in(
            conn,
            &UpsertEdge {
                src: id.clone(),
                dst: old_id,
                rel: "supersedes".to_owned(),
                edge_class: EdgeClass::Causal,
                weight: 1.00,
                provenance: EdgeProvenance::Dreaming,
                created_at: rec.updated_at.clone(),
            },
        )
        .await?;
    }

    link_extracted_anchors_in(
        conn,
        &id,
        AnchorScan {
            text: &rec.text,
            excluded_quotes: &[],
            extractor,
            scope_kind,
            scope_id: &scope_id,
            now: &rec.updated_at,
        },
    )
    .await
}

#[derive(Debug, Clone)]
pub struct MapSnapshotRecord {
    pub event_key: String,
    pub bot_id: String,
    pub algo_version: String,
    pub rendered_text: String,
    pub manifest: MapManifest,
    pub token_estimate: usize,
    pub build_us: u64,
    pub created_at: String,
}

pub async fn get_snapshot(
    pool: &SqlitePool,
    event_key: &str,
    bot_id: &str,
) -> Result<Option<MapSnapshotRecord>> {
    let row = sqlx::query(
        "SELECT event_key, bot_id, algo_version, rendered_text, manifest_json, token_estimate, build_us, created_at
         FROM kg_map_snapshots
         WHERE event_key = ?1 AND bot_id = ?2",
    )
    .bind(event_key)
    .bind(bot_id)
    .fetch_optional(pool)
    .await?;

    let Some(row) = row else {
        return Ok(None);
    };
    let manifest_raw: String = row.try_get("manifest_json")?;
    let manifest: MapManifest =
        serde_json::from_str(&manifest_raw).map_err(|e| AppError::Agent(e.to_string()))?;
    Ok(Some(MapSnapshotRecord {
        event_key: row.try_get("event_key")?,
        bot_id: row.try_get("bot_id")?,
        algo_version: row.try_get("algo_version")?,
        rendered_text: row.try_get("rendered_text")?,
        manifest,
        token_estimate: usize::try_from(row.try_get::<i64, _>("token_estimate")?.max(0))
            .unwrap_or(0),
        build_us: u64::try_from(row.try_get::<i64, _>("build_us")?.max(0)).unwrap_or(0),
        created_at: row.try_get("created_at")?,
    }))
}

pub async fn save_snapshot(pool: &SqlitePool, snap: &MapSnapshotRecord) -> Result<()> {
    let manifest_json =
        serde_json::to_string(&snap.manifest).map_err(|e| AppError::Agent(e.to_string()))?;
    sqlx::query(
        "INSERT OR IGNORE INTO kg_map_snapshots (
             event_key, bot_id, algo_version, rendered_text, manifest_json, token_estimate, build_us, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
    )
    .bind(&snap.event_key)
    .bind(&snap.bot_id)
    .bind(&snap.algo_version)
    .bind(&snap.rendered_text)
    .bind(&manifest_json)
    .bind(i64::try_from(snap.token_estimate).unwrap_or(i64::MAX))
    .bind(i64::try_from(snap.build_us).unwrap_or(i64::MAX))
    .bind(&snap.created_at)
    .execute(pool)
    .await?;
    Ok(())
}

#[derive(Debug, Clone)]
pub struct TelemetryRecord {
    pub event_key: String,
    pub bot_id: String,
    pub signal_kind: TelemetrySignal,
    pub node_id: Option<String>,
    pub was_in_graph: Option<bool>,
    pub shortest_hops: Option<i64>,
    pub ppr_score: Option<f64>,
    pub cut_reason: Option<String>,
}

pub async fn record_telemetry(pool: &SqlitePool, rec: &TelemetryRecord) -> Result<()> {
    sqlx::query(
        "INSERT INTO kg_map_telemetry (
             id, event_key, bot_id, signal_kind, node_id, was_in_graph, shortest_hops, ppr_score, cut_reason, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&rec.event_key)
    .bind(&rec.bot_id)
    .bind(rec.signal_kind.as_str())
    .bind(&rec.node_id)
    .bind(rec.was_in_graph.map(i64::from))
    .bind(rec.shortest_hops)
    .bind(rec.ppr_score)
    .bind(&rec.cut_reason)
    .bind(Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

/// Reads a single `bots` row on `conn` and synchronizes it into `kg_nodes` and `kg_edges`.
pub async fn sync_bot_by_id_in(conn: &mut SqliteConnection, id: &str) -> Result<()> {
    let row = sqlx::query(
        "SELECT id, slug, display_name, description, reports_to, updated_at FROM bots WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(());
    };
    let rec = BotGraphRecord {
        id: row.try_get("id")?,
        slug: row.try_get("slug")?,
        display_name: row.try_get("display_name")?,
        description: row.try_get("description")?,
        reports_to: row.try_get("reports_to")?,
        updated_at: row.try_get("updated_at")?,
    };
    sync_bot_in(conn, &rec).await
}

/// Reads a single `derived_records` row on `conn` and synchronizes it into `kg_nodes` and
/// `kg_edges`, optionally linking a `supersedes` edge to `supersedes_id`.
pub async fn sync_derived_record_by_id_in(
    conn: &mut SqliteConnection,
    id: &str,
    supersedes_id: Option<&str>,
) -> Result<()> {
    let row = sqlx::query(
        "SELECT id, kind, subject, memory_scope, tier, text, status, evidence_json, \
                team_delivery_eligible, created_at, updated_at \
         FROM derived_records WHERE id = ?1",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else {
        return Ok(());
    };
    let ev_raw: String = row.try_get("evidence_json")?;
    let evidence: Vec<String> = serde_json::from_str(&ev_raw).unwrap_or_default();
    let rec = DerivedRecordGraphRecord {
        id: row.try_get("id")?,
        kind: row.try_get("kind")?,
        subject: row.try_get("subject")?,
        memory_scope: row.try_get("memory_scope")?,
        tier: row.try_get("tier")?,
        text: row.try_get("text")?,
        status: row.try_get("status")?,
        evidence,
        team_delivery_eligible: row.try_get::<i64, _>("team_delivery_eligible")? == 1,
        supersedes_id: supersedes_id.map(str::to_owned),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    };
    sync_derived_record_in(conn, &rec, &AnchorExtractor::default()).await
}

/// Deletes `kg_map_snapshots` and `kg_map_telemetry` rows older than `retention_days`.
pub async fn prune_map_history(
    pool: &SqlitePool,
    retention_days: i64,
    now: DateTime<Utc>,
) -> Result<(u64, u64)> {
    let cutoff = (now - Duration::days(retention_days.max(1))).to_rfc3339();
    let snapshots = sqlx::query("DELETE FROM kg_map_snapshots WHERE created_at < ?1")
        .bind(&cutoff)
        .execute(pool)
        .await?
        .rows_affected();
    let telemetry = sqlx::query("DELETE FROM kg_map_telemetry WHERE created_at < ?1")
        .bind(&cutoff)
        .execute(pool)
        .await?
        .rows_affected();
    Ok((snapshots, telemetry))
}
