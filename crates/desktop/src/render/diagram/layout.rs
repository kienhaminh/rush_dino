use std::collections::{HashMap, HashSet};

use super::parse::parse_diagram;
use super::types::{
    BLOCK_REACH, DiagramLayout, FlowDirection, FlowEdge, FlowGroup, FlowNode, LaidOutFlowEdge,
    LaidOutFlowGroup, LaidOutFlowNode, LaidOutSeqBlock, LaidOutSeqParticipant, LaidOutSeqRow,
    LaidOutTimelineCard, NodeShape, ParsedDiagram, SELF_CALL_REACH, STAGE_SIDE, STAGE_TOP,
    SeqBlock, SeqEvent, SeqParticipant, TimelineItem, edge_label_width, estimate_text_width,
    wrap_lines,
};

/// `tight` draws the steps of a sideways flow only as far apart as their arrows need.
fn layout_flowchart(
    direction: FlowDirection,
    groups: &[FlowGroup],
    nodes: &[FlowNode],
    edges: &[FlowEdge],
    tight: bool,
) -> Result<DiagramLayout, String> {
    if nodes.is_empty() {
        return Err("Diagram has no nodes to display.".to_owned());
    }
    let horizontal = matches!(direction, FlowDirection::Lr | FlowDirection::Rl);
    let reversed = matches!(direction, FlowDirection::Rl | FlowDirection::Bt);

    let mut measured: Vec<LaidOutFlowNode> = nodes
        .iter()
        .map(|n| {
            if n.shape == NodeShape::Circle && n.label.trim().is_empty() {
                return LaidOutFlowNode {
                    id: n.id.clone(),
                    lines: Vec::new(),
                    sub_lines: Vec::new(),
                    attrs: Vec::new(),
                    detail: n.detail.clone(),
                    shape: n.shape,
                    tone: n.tone,
                    x: 0.0,
                    y: 0.0,
                    w: 24.0,
                    h: 24.0,
                };
            }
            if n.shape == NodeShape::Entity {
                let max_attr_w = n
                    .attrs
                    .iter()
                    .map(|a| estimate_text_width(a, 11.5))
                    .fold(0.0_f32, f32::max);
                let title_w = estimate_text_width(&n.label, 12.5);
                let w = (title_w.max(max_attr_w) + 32.0).clamp(146.0, 270.0);
                let h = 32.0
                    + (n.attrs.len() as f32) * 19.0
                    + if n.attrs.is_empty() { 0.0 } else { 8.0 };
                return LaidOutFlowNode {
                    id: n.id.clone(),
                    lines: vec![n.label.clone()],
                    sub_lines: Vec::new(),
                    attrs: n.attrs.clone(),
                    detail: n.detail.clone(),
                    shape: n.shape,
                    tone: n.tone,
                    x: 0.0,
                    y: 0.0,
                    w,
                    h,
                };
            }
            let lines = wrap_lines(&n.label, 24);
            let sub_lines = n
                .subtitle
                .as_deref()
                .map(|s| wrap_lines(s, 28))
                .unwrap_or_default();
            let title_w = lines
                .iter()
                .map(|l| estimate_text_width(l, 12.5))
                .fold(0.0_f32, f32::max);
            let sub_w = sub_lines
                .iter()
                .map(|l| estimate_text_width(l, 11.0))
                .fold(0.0_f32, f32::max);
            let pad_x = match n.shape {
                NodeShape::Diamond => 28.0,
                NodeShape::Pill => 22.0,
                _ => 16.0,
            };
            let w = (title_w.max(sub_w) + pad_x * 2.0).clamp(104.0, 248.0);
            let pad_y = if n.shape == NodeShape::Diamond {
                15.0
            } else {
                10.0
            };
            let content_h = (lines.len() as f32) * 17.0
                + if sub_lines.is_empty() {
                    0.0
                } else {
                    4.0 + (sub_lines.len() as f32) * 14.0
                };
            let h = (content_h + pad_y * 2.0).max(40.0);
            LaidOutFlowNode {
                id: n.id.clone(),
                lines,
                sub_lines,
                attrs: Vec::new(),
                detail: n.detail.clone(),
                shape: n.shape,
                tone: n.tone,
                x: 0.0,
                y: 0.0,
                w,
                h,
            }
        })
        .collect();

    let id_to_idx: HashMap<String, usize> = measured
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.clone(), i))
        .collect();
    let group_by_node: HashMap<String, String> = nodes
        .iter()
        .filter_map(|n| n.group_id.as_ref().map(|g| (n.id.clone(), g.clone())))
        .collect();

    let valid_edges: Vec<&FlowEdge> = edges
        .iter()
        .filter(|e| id_to_idx.contains_key(&e.from) && id_to_idx.contains_key(&e.to))
        .collect();

    // DFS cycle breaking
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); measured.len()];
    for (e_idx, e) in valid_edges.iter().enumerate() {
        let u = id_to_idx[&e.from];
        let v = id_to_idx[&e.to];
        adj[u].push((v, e_idx));
    }
    let mut visit = vec![0_u8; measured.len()];
    let mut back_edges = HashSet::new();
    fn dfs(
        u: usize,
        adj: &[Vec<(usize, usize)>],
        visit: &mut [u8],
        back_edges: &mut HashSet<usize>,
    ) {
        visit[u] = 1;
        for &(v, e_idx) in &adj[u] {
            if visit[v] == 1 {
                back_edges.insert(e_idx);
            } else if visit[v] == 0 {
                dfs(v, adj, visit, back_edges);
            }
        }
        visit[u] = 2;
    }
    for u in 0..measured.len() {
        if visit[u] == 0 {
            dfs(u, &adj, &mut visit, &mut back_edges);
        }
    }

    // Longest-path rank
    let mut rank = vec![0usize; measured.len()];
    for _ in 0..measured.len() {
        let mut changed = false;
        for (e_idx, e) in valid_edges.iter().enumerate() {
            if back_edges.contains(&e_idx) || e.from == e.to {
                continue;
            }
            let u = id_to_idx[&e.from];
            let v = id_to_idx[&e.to];
            if rank[u] + 1 > rank[v] {
                rank[v] = rank[u] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let max_rank = rank.iter().copied().max().unwrap_or(0);
    if reversed {
        for r in &mut rank {
            *r = max_rank - *r;
        }
    }

    let mut layers: Vec<Vec<usize>> = vec![Vec::new(); max_rank + 1];
    for (idx, &r) in rank.iter().enumerate() {
        layers[r].push(idx);
    }

    // Subgraph grouping + 2-pass barycenter crossing reduction
    layers[0].sort_by_key(|&i| {
        group_by_node
            .get(&measured[i].id)
            .cloned()
            .unwrap_or_default()
    });
    for _pass in 0..2 {
        for r in 1..=max_rank {
            let mut prev_pos = HashMap::new();
            for (pos, &idx) in layers[r - 1].iter().enumerate() {
                prev_pos.insert(idx, pos as f32);
            }
            let mut bary: HashMap<usize, f32> = HashMap::new();
            for &idx in &layers[r] {
                let mut sum = 0.0_f32;
                let mut cnt = 0usize;
                for (e_idx, e) in valid_edges.iter().enumerate() {
                    if back_edges.contains(&e_idx) {
                        continue;
                    }
                    let u = id_to_idx[&e.from];
                    let v = id_to_idx[&e.to];
                    if v == idx
                        && let Some(&p) = prev_pos.get(&u)
                    {
                        sum += p;
                        cnt += 1;
                    }
                }
                bary.insert(idx, if cnt > 0 { sum / cnt as f32 } else { 1e6 });
            }
            layers[r].sort_by(|&a, &b| {
                let ga = group_by_node
                    .get(&measured[a].id)
                    .map(String::as_str)
                    .unwrap_or("");
                let gb = group_by_node
                    .get(&measured[b].id)
                    .map(String::as_str)
                    .unwrap_or("");
                ga.cmp(gb).then_with(|| {
                    bary.get(&a)
                        .copied()
                        .unwrap_or(0.0)
                        .total_cmp(&bary.get(&b).copied().unwrap_or(0.0))
                })
            });
        }
    }

    let has_labels = valid_edges.iter().any(|e| e.label.is_some());
    let rank_gap = if horizontal && tight {
        let label_w = valid_edges
            .iter()
            .filter_map(|e| Some(edge_label_width(e.label.as_ref()?)))
            .fold(0.0_f32, f32::max);
        (label_w + 24.0).clamp(44.0, 86.0)
    } else if horizontal {
        if has_labels { 86.0 } else { 64.0 }
    } else if has_labels {
        64.0
    } else {
        50.0
    };
    let node_gap = if horizontal { 24.0 } else { 26.0 };

    let layer_depth: Vec<f32> = layers
        .iter()
        .map(|layer| {
            layer
                .iter()
                .map(|&i| {
                    if horizontal {
                        measured[i].w
                    } else {
                        measured[i].h
                    }
                })
                .fold(40.0_f32, f32::max)
        })
        .collect();
    let layer_span: Vec<f32> = layers
        .iter()
        .map(|layer| {
            layer.iter().enumerate().fold(0.0_f32, |acc, (k, &i)| {
                acc + if horizontal {
                    measured[i].h
                } else {
                    measured[i].w
                } + if k > 0 { node_gap } else { 0.0 }
            })
        })
        .collect();
    let max_span = layer_span.iter().copied().fold(100.0_f32, f32::max);

    let mut main_cursor = 28.0_f32;
    for (r, layer) in layers.iter().enumerate() {
        let depth = layer_depth[r];
        let span = layer_span[r];
        let mut cross_cursor = 28.0 + (max_span - span) * 0.5;
        for &i in layer {
            if horizontal {
                measured[i].x = main_cursor + (depth - measured[i].w) * 0.5;
                measured[i].y = cross_cursor;
                cross_cursor += measured[i].h + node_gap;
            } else {
                measured[i].x = cross_cursor;
                measured[i].y = main_cursor + (depth - measured[i].h) * 0.5;
                cross_cursor += measured[i].w + node_gap;
            }
        }
        main_cursor += depth + rank_gap;
    }

    let mut laid_groups = Vec::new();
    for g in groups {
        let members: Vec<&LaidOutFlowNode> = g
            .nodes
            .iter()
            .filter_map(|id| id_to_idx.get(id).map(|&idx| &measured[idx]))
            .collect();
        if members.is_empty() {
            continue;
        }
        let min_x = members.iter().map(|m| m.x).fold(f32::INFINITY, f32::min) - 16.0;
        let min_y = members.iter().map(|m| m.y).fold(f32::INFINITY, f32::min) - 28.0;
        let max_x = members
            .iter()
            .map(|m| m.x + m.w)
            .fold(f32::NEG_INFINITY, f32::max)
            + 16.0;
        let max_y = members
            .iter()
            .map(|m| m.y + m.h)
            .fold(f32::NEG_INFINITY, f32::max)
            + 16.0;
        laid_groups.push(LaidOutFlowGroup {
            title: g.title.clone(),
            tone: g.tone,
            x: min_x,
            y: min_y,
            w: (max_x - min_x).max(60.0),
            h: (max_y - min_y).max(60.0),
        });
    }

    let mut out_total: HashMap<String, usize> = HashMap::new();
    let mut in_total: HashMap<String, usize> = HashMap::new();
    for e in &valid_edges {
        *out_total.entry(e.from.clone()).or_insert(0) += 1;
        *in_total.entry(e.to.clone()).or_insert(0) += 1;
    }
    let mut out_used: HashMap<String, usize> = HashMap::new();
    let mut in_used: HashMap<String, usize> = HashMap::new();

    let mut routed_edges = Vec::with_capacity(valid_edges.len());
    for (e_idx, e) in valid_edges.iter().enumerate() {
        let a = &measured[id_to_idx[&e.from]];
        let b = &measured[id_to_idx[&e.to]];
        let oi = *out_used.get(&e.from).unwrap_or(&0);
        out_used.insert(e.from.clone(), oi + 1);
        let ii = *in_used.get(&e.to).unwrap_or(&0);
        in_used.insert(e.to.clone(), ii + 1);
        let oc = *out_total.get(&e.from).unwrap_or(&1);
        let ic = *in_total.get(&e.to).unwrap_or(&1);
        let o_shift = (oi as f32 - (oc as f32 - 1.0) * 0.5) * 9.0;
        let i_shift = (ii as f32 - (ic as f32 - 1.0) * 0.5) * 9.0;

        let acx = a.x + a.w * 0.5;
        let acy = a.y + a.h * 0.5;
        let bcx = b.x + b.w * 0.5;
        let bcy = b.y + b.h * 0.5;
        let is_back = back_edges.contains(&e_idx);

        let (sx, sy, c1x, c1y, c2x, c2y, ex, ey, lx, ly) = if e.from == e.to {
            let sx = a.x + a.w * 0.72;
            let sy = a.y;
            let ex = a.x + a.w;
            let ey = acy;
            (
                sx,
                sy,
                sx + 8.0,
                sy - 32.0,
                ex + 34.0,
                ey - 22.0,
                ex,
                ey,
                ex + 22.0,
                sy - 12.0,
            )
        } else if is_back {
            if horizontal {
                let sy = a.y;
                let ey = b.y;
                let arc_y = sy.min(ey) - 42.0;
                (
                    acx,
                    sy,
                    acx,
                    arc_y,
                    bcx,
                    arc_y,
                    bcx,
                    ey,
                    (acx + bcx) * 0.5,
                    arc_y + 10.0,
                )
            } else {
                let sx = a.x + a.w;
                let ex = b.x + b.w;
                let arc_x = sx.max(ex) + 46.0;
                (
                    sx,
                    acy,
                    arc_x,
                    acy,
                    arc_x,
                    bcy,
                    ex,
                    bcy,
                    arc_x - 8.0,
                    (acy + bcy) * 0.5,
                )
            }
        } else if horizontal {
            let right = bcx >= acx;
            let sx = if right { a.x + a.w } else { a.x };
            let sy = acy + o_shift;
            let ex = if right { b.x } else { b.x + b.w };
            let ey = bcy + i_shift;
            let dx = ((ex - sx).abs() * 0.48).max(26.0);
            let c1x = if right { sx + dx } else { sx - dx };
            let c2x = if right { ex - dx } else { ex + dx };
            (
                sx,
                sy,
                c1x,
                sy,
                c2x,
                ey,
                ex,
                ey,
                (sx + ex) * 0.5,
                (sy + ey) * 0.5,
            )
        } else {
            let down = bcy >= acy;
            let sx = acx + o_shift;
            let sy = if down { a.y + a.h } else { a.y };
            let ex = bcx + i_shift;
            let ey = if down { b.y } else { b.y + b.h };
            let dy = ((ey - sy).abs() * 0.48).max(22.0);
            let c1y = if down { sy + dy } else { sy - dy };
            let c2y = if down { ey - dy } else { ey + dy };
            (
                sx,
                sy,
                sx,
                c1y,
                ex,
                c2y,
                ex,
                ey,
                (sx + ex) * 0.5,
                (sy + ey) * 0.5,
            )
        };

        routed_edges.push(LaidOutFlowEdge {
            from: e.from.clone(),
            to: e.to.clone(),
            label: e.label.clone(),
            style: e.style,
            arrow: e.arrow,
            sx,
            sy,
            c1x,
            c1y,
            c2x,
            c2y,
            ex,
            ey,
            label_x: lx,
            label_y: ly,
        });
    }

    // Normalize bounding box to positive coordinates (0..width, 0..height)
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for n in &measured {
        min_x = min_x.min(n.x);
        min_y = min_y.min(n.y);
        max_x = max_x.max(n.x + n.w);
        max_y = max_y.max(n.y + n.h);
    }
    for g in &laid_groups {
        min_x = min_x.min(g.x);
        min_y = min_y.min(g.y);
        max_x = max_x.max(g.x + g.w);
        max_y = max_y.max(g.y + g.h);
    }
    for e in &routed_edges {
        for px in [e.sx, e.c1x, e.c2x, e.ex, e.label_x] {
            min_x = min_x.min(px);
            max_x = max_x.max(px);
        }
        for py in [e.sy, e.c1y, e.c2y, e.ey, e.label_y] {
            min_y = min_y.min(py);
            max_y = max_y.max(py);
        }
    }

    let shift_x = STAGE_SIDE - min_x;
    let shift_y = STAGE_TOP - min_y;
    for n in &mut measured {
        n.x += shift_x;
        n.y += shift_y;
    }
    for g in &mut laid_groups {
        g.x += shift_x;
        g.y += shift_y;
    }
    for e in &mut routed_edges {
        e.sx += shift_x;
        e.c1x += shift_x;
        e.c2x += shift_x;
        e.ex += shift_x;
        e.label_x += shift_x;
        e.sy += shift_y;
        e.c1y += shift_y;
        e.c2y += shift_y;
        e.ey += shift_y;
        e.label_y += shift_y;
    }

    Ok(DiagramLayout::Flow {
        width: (max_x - min_x + STAGE_SIDE * 2.0).max(240.0),
        height: max_y - min_y + STAGE_TOP * 2.0,
        groups: laid_groups,
        nodes: measured,
        edges: routed_edges,
    })
}

fn layout_sequence(
    participants: &[SeqParticipant],
    events: &[SeqEvent],
    blocks: &[SeqBlock],
) -> Result<DiagramLayout, String> {
    if participants.is_empty() {
        return Err("Sequence diagram has no participants.".to_owned());
    }
    let p_count = participants.len();
    let box_widths: Vec<f32> = participants
        .iter()
        .map(|p| (estimate_text_width(&p.label, 12.5) + 28.0).clamp(108.0, 200.0))
        .collect();
    let p_index: HashMap<&str, usize> = participants
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.as_str(), i))
        .collect();

    let mut col_gaps = Vec::with_capacity(p_count.saturating_sub(1));
    for i in 0..p_count.saturating_sub(1) {
        let a = participants[i].id.as_str();
        let b = participants[i + 1].id.as_str();
        let adj_max = events
            .iter()
            .filter_map(|e| match e {
                SeqEvent::Msg { from, to, text, .. }
                    if (from == a && to == b) || (from == b && to == a) =>
                {
                    Some(estimate_text_width(text, 11.5) + 38.0)
                }
                _ => None,
            })
            .fold(0.0_f32, f32::max);
        let min_gap = ((box_widths[i] + box_widths[i + 1]) * 0.5 + 26.0)
            .max(120.0)
            .max(adj_max);
        col_gaps.push(min_gap);
    }

    let mut xs = Vec::with_capacity(p_count);
    let side = if blocks.is_empty() {
        STAGE_SIDE
    } else {
        STAGE_SIDE + BLOCK_REACH
    };
    let mut cur_x = side + box_widths[0] * 0.5;
    xs.push(cur_x);
    for gap in col_gaps {
        cur_x += gap;
        xs.push(cur_x);
    }

    let header_y = STAGE_TOP;
    let header_h = 34.0_f32;
    let row_h = 42.0_f32;
    let start_y = header_y + header_h + 32.0;

    let mut rows = Vec::with_capacity(events.len());
    for (idx, ev) in events.iter().enumerate() {
        let y = start_y + (idx as f32) * row_h;
        match ev {
            SeqEvent::Msg {
                from,
                to,
                text,
                dashed,
            } => {
                let fx = p_index.get(from.as_str()).map_or(xs[0], |&i| xs[i]);
                let tx = p_index.get(to.as_str()).map_or(xs[0], |&i| xs[i]);
                rows.push(LaidOutSeqRow::Msg {
                    from_x: fx,
                    to_x: tx,
                    y,
                    text: text.clone(),
                    dashed: *dashed,
                    self_call: from == to,
                });
            }
            SeqEvent::Note { pos, targets, text } => {
                let idxs: Vec<usize> = targets
                    .iter()
                    .filter_map(|t| p_index.get(t.as_str()).copied())
                    .collect();
                let (min_c, max_c) = if idxs.is_empty() {
                    (xs[0], xs[0])
                } else {
                    (
                        idxs.iter().map(|&i| xs[i]).fold(f32::INFINITY, f32::min),
                        idxs.iter()
                            .map(|&i| xs[i])
                            .fold(f32::NEG_INFINITY, f32::max),
                    )
                };
                let nw = (estimate_text_width(text, 11.5) + 22.0).max(118.0);
                let nx = match pos.as_str() {
                    "right of" => max_c + 12.0,
                    "left of" => (min_c - nw - 12.0).max(12.0),
                    _ => ((min_c + max_c) * 0.5 - nw * 0.5).max(12.0),
                };
                rows.push(LaidOutSeqRow::Note {
                    x: nx,
                    y: y - 13.0,
                    w: nw,
                    h: 24.0,
                    text: text.clone(),
                });
            }
        }
    }

    let lifeline_top = header_y + header_h;
    let lifeline_bottom = start_y + (rows.len().max(1) as f32) * row_h + 14.0;
    // A call to oneself and a note may stand right of the last participant.
    let beside = rows.iter().map(|row| match row {
        LaidOutSeqRow::Msg {
            from_x,
            text,
            self_call: true,
            ..
        } => from_x + SELF_CALL_REACH + estimate_text_width(text, 11.5) + 12.0,
        LaidOutSeqRow::Note { x, w, .. } => x + w,
        LaidOutSeqRow::Msg { .. } => 0.0,
    });
    let total_w = beside.fold(
        (xs[p_count - 1] + box_widths[p_count - 1] * 0.5 + side).max(280.0),
        f32::max,
    );
    let total_h = lifeline_bottom + STAGE_TOP;

    let row_y = |row_idx: usize| -> f32 { start_y + (row_idx as f32) * row_h };
    let laid_blocks = blocks
        .iter()
        .map(|b| {
            let y1 = row_y(b.start_row) - 22.0;
            let y2 = row_y(b.end_row) + 18.0;
            LaidOutSeqBlock {
                kind: b.kind.clone(),
                label: b.label.clone(),
                x: STAGE_SIDE,
                y: y1,
                w: total_w - STAGE_SIDE * 2.0,
                h: (y2 - y1).max(36.0),
                else_lines: b
                    .else_rows
                    .iter()
                    .map(|(r, lbl)| (row_y(*r) - 20.0, lbl.clone()))
                    .collect(),
            }
        })
        .collect();

    Ok(DiagramLayout::Sequence {
        width: total_w,
        height: total_h,
        participants: participants
            .iter()
            .enumerate()
            .map(|(i, p)| LaidOutSeqParticipant {
                label: p.label.clone(),
                cx: xs[i],
                x: xs[i] - box_widths[i] * 0.5,
                y: header_y,
                w: box_widths[i],
                h: header_h,
            })
            .collect(),
        rows,
        blocks: laid_blocks,
        lifeline_top,
        lifeline_bottom,
    })
}

fn layout_timeline(title: Option<String>, items: &[TimelineItem]) -> Result<DiagramLayout, String> {
    if items.is_empty() {
        return Err("Timeline has no items.".to_owned());
    }
    let card_w = 172.0_f32;
    let gap = 18.0_f32;
    let pad_x = STAGE_SIDE;
    let axis_y = if title.is_some() { 44.0 } else { 16.0 };
    let card_y = axis_y + 20.0;

    let cards: Vec<LaidOutTimelineCard> = items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let title_lines = wrap_lines(&it.title, 20);
            let detail_lines = if it.detail.trim().is_empty() {
                Vec::new()
            } else {
                wrap_lines(&it.detail, 23)
            };
            let h = 24.0
                + (title_lines.len() as f32) * 16.0
                + (detail_lines.len() as f32) * 14.0
                + 12.0;
            let x = pad_x + (i as f32) * (card_w + gap);
            LaidOutTimelineCard {
                step: it.step.clone(),
                title_lines,
                detail_lines,
                tone: it.tone,
                x,
                y: card_y,
                w: card_w,
                h: h.max(72.0),
                cx: x + card_w * 0.5,
            }
        })
        .collect();
    let max_h = cards.iter().map(|c| c.h).fold(72.0_f32, f32::max);
    let width = (pad_x * 2.0
        + (cards.len() as f32) * card_w
        + (cards.len().saturating_sub(1) as f32) * gap)
        .max(260.0);
    let height = card_y + max_h + STAGE_TOP;
    Ok(DiagramLayout::Timeline {
        width,
        height,
        title,
        axis_y,
        cards,
    })
}

/// Lays a diagram out for a place `room` wide, once that is known.
pub(super) fn build_layout(source: &str, room: Option<f32>) -> Result<DiagramLayout, String> {
    match parse_diagram(source)? {
        ParsedDiagram::Flow {
            direction,
            groups,
            nodes,
            edges,
        } => {
            let layout = |tight| layout_flowchart(direction, &groups, &nodes, &edges, tight);
            let roomy = layout(false)?;
            if room.is_some_and(|room| roomy.dimensions().0 > room) {
                return layout(true);
            }
            Ok(roomy)
        }
        ParsedDiagram::Sequence {
            participants,
            events,
            blocks,
        } => layout_sequence(&participants, &events, &blocks),
        ParsedDiagram::Timeline { title, items } => layout_timeline(title, &items),
    }
}
