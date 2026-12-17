use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, PathBuilder, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, point, prelude::FluentBuilder as _, px,
};
use gpui_component::{Icon, h_flex, v_flex};
use gpui_kit_assets::IconName as KitIcon;
use serde::Deserialize;
use serde_json::Value;

use super::spec::{UiTone, parse_tone_name, tone_palette};
use crate::theme::TypeScale as _;
use crate::theme::{
    ICON_SM, RADIUS_LG, RADIUS_MD, RADIUS_PILL, RADIUS_SM, RushTheme, SmoothHoverExt as _,
    TYPE_MICRO, TYPE_SECONDARY, action_icon,
};

pub type DiagramActionHandler = Rc<dyn Fn(String, &mut Window, &mut App)>;

#[derive(Debug, Clone)]
pub enum DiagramInput {
    Mermaid(String),
    Json(Value),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagramKind {
    Flowchart,
    Sequence,
    State,
    Er,
    Timeline,
}

impl DiagramKind {
    pub fn title(self) -> &'static str {
        match self {
            Self::Flowchart => "Flowchart",
            Self::Sequence => "Sequence diagram",
            Self::State => "State diagram",
            Self::Er => "ER diagram",
            Self::Timeline => "Timeline",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlowDirection {
    Lr,
    Rl,
    Td,
    Bt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NodeShape {
    Rounded,
    Rect,
    Pill,
    Diamond,
    Database,
    Circle,
    Subroutine,
    Entity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EdgeStyle {
    Solid,
    Dashed,
    Thick,
}

#[derive(Debug, Clone)]
struct FlowNode {
    id: String,
    label: String,
    subtitle: Option<String>,
    attrs: Vec<String>,
    detail: Option<String>,
    action: Option<String>,
    shape: NodeShape,
    tone: UiTone,
    group_id: Option<String>,
}

#[derive(Debug, Clone)]
struct FlowEdge {
    from: String,
    to: String,
    label: Option<String>,
    style: EdgeStyle,
    arrow: bool,
}

#[derive(Debug, Clone)]
struct FlowGroup {
    id: String,
    title: String,
    tone: UiTone,
    nodes: Vec<String>,
}

#[derive(Debug, Clone)]
struct SeqParticipant {
    id: String,
    label: String,
}

#[derive(Debug, Clone)]
enum SeqEvent {
    Msg {
        from: String,
        to: String,
        text: String,
        dashed: bool,
    },
    Note {
        pos: String,
        targets: Vec<String>,
        text: String,
    },
}

#[derive(Debug, Clone)]
struct SeqBlock {
    kind: String,
    label: String,
    start_row: usize,
    else_rows: Vec<(usize, String)>,
    end_row: usize,
}

#[derive(Debug, Clone)]
struct TimelineItem {
    step: String,
    title: String,
    detail: String,
    tone: UiTone,
    action: Option<String>,
}

#[derive(Debug, Clone)]
enum ParsedDiagram {
    Flow {
        kind: DiagramKind,
        direction: FlowDirection,
        groups: Vec<FlowGroup>,
        nodes: Vec<FlowNode>,
        edges: Vec<FlowEdge>,
    },
    Sequence {
        participants: Vec<SeqParticipant>,
        events: Vec<SeqEvent>,
        blocks: Vec<SeqBlock>,
    },
    Timeline {
        title: Option<String>,
        items: Vec<TimelineItem>,
    },
}

#[derive(Debug, Clone)]
struct LaidOutFlowNode {
    id: String,
    lines: Vec<String>,
    sub_lines: Vec<String>,
    attrs: Vec<String>,
    detail: Option<String>,
    action: Option<String>,
    shape: NodeShape,
    tone: UiTone,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Debug, Clone)]
struct LaidOutFlowGroup {
    title: String,
    tone: UiTone,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Debug, Clone)]
struct LaidOutFlowEdge {
    from: String,
    to: String,
    label: Option<String>,
    style: EdgeStyle,
    arrow: bool,
    sx: f32,
    sy: f32,
    c1x: f32,
    c1y: f32,
    c2x: f32,
    c2y: f32,
    ex: f32,
    ey: f32,
    label_x: f32,
    label_y: f32,
}

#[derive(Debug, Clone)]
struct LaidOutSeqParticipant {
    label: String,
    cx: f32,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Debug, Clone)]
enum LaidOutSeqRow {
    Msg {
        from_x: f32,
        to_x: f32,
        y: f32,
        text: String,
        dashed: bool,
        self_call: bool,
    },
    Note {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        text: String,
    },
}

#[derive(Debug, Clone)]
struct LaidOutSeqBlock {
    kind: String,
    label: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    else_lines: Vec<(f32, String)>,
}

#[derive(Debug, Clone)]
struct LaidOutTimelineCard {
    step: String,
    title_lines: Vec<String>,
    detail_lines: Vec<String>,
    tone: UiTone,
    action: Option<String>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    cx: f32,
}

#[derive(Debug, Clone)]
enum DiagramLayout {
    Flow {
        kind: DiagramKind,
        width: f32,
        height: f32,
        groups: Vec<LaidOutFlowGroup>,
        nodes: Vec<LaidOutFlowNode>,
        edges: Vec<LaidOutFlowEdge>,
    },
    Sequence {
        width: f32,
        height: f32,
        participants: Vec<LaidOutSeqParticipant>,
        rows: Vec<LaidOutSeqRow>,
        blocks: Vec<LaidOutSeqBlock>,
        lifeline_top: f32,
        lifeline_bottom: f32,
    },
    Timeline {
        width: f32,
        height: f32,
        title: Option<String>,
        axis_y: f32,
        cards: Vec<LaidOutTimelineCard>,
    },
}

impl DiagramLayout {
    pub fn kind(&self) -> DiagramKind {
        match self {
            Self::Flow { kind, .. } => *kind,
            Self::Sequence { .. } => DiagramKind::Sequence,
            Self::Timeline { .. } => DiagramKind::Timeline,
        }
    }

    pub fn dimensions(&self) -> (f32, f32) {
        match self {
            Self::Flow { width, height, .. }
            | Self::Sequence { width, height, .. }
            | Self::Timeline { width, height, .. } => (*width, *height),
        }
    }
}

pub(crate) fn infer_diagram_kind(source: &str) -> DiagramKind {
    match infer_diagram_title(source) {
        "Sequence diagram" => DiagramKind::Sequence,
        "State diagram" => DiagramKind::State,
        "ER diagram" => DiagramKind::Er,
        "Timeline" => DiagramKind::Timeline,
        _ => DiagramKind::Flowchart,
    }
}

pub fn infer_diagram_title(source: &str) -> &'static str {
    let trimmed = source.trim();
    if trimmed.starts_with('{')
        && let Ok(val) = serde_json::from_str::<Value>(trimmed)
    {
        return match val
            .get("type")
            .and_then(|v| v.as_str())
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("sequence") => "Sequence diagram",
            Some("timeline") => "Timeline",
            Some("state") => "State diagram",
            Some("er") => "ER diagram",
            Some("flowchart") => "Flowchart",
            _ => "Diagram",
        };
    }
    for line in source.lines() {
        let s = line.trim();
        if s.is_empty() || s.starts_with("%%") {
            continue;
        }
        let lower = s.to_ascii_lowercase();
        if lower.starts_with("flowchart") || lower.starts_with("graph") {
            return "Flowchart";
        }
        if lower.starts_with("sequencediagram") {
            return "Sequence diagram";
        }
        if lower.starts_with("statediagram") {
            return "State diagram";
        }
        if lower.starts_with("erdiagram") {
            return "ER diagram";
        }
        if lower.starts_with("timeline") {
            return "Timeline";
        }
        break;
    }
    "Diagram"
}

fn estimate_text_width(text: &str, font_size: f32) -> f32 {
    let mut units = 0.0_f32;
    for ch in text.chars() {
        let cp = ch as u32;
        if (0x1100..=0x11FF).contains(&cp)
            || (0x2E80..=0x9FFF).contains(&cp)
            || (0xAC00..=0xD7AF).contains(&cp)
            || (0xF900..=0xFAFF).contains(&cp)
        {
            units += 1.05;
        } else if "ijlI|!.,:; '\"`".contains(ch) {
            units += 0.36;
        } else if "mwMW@%#&".contains(ch) {
            units += 0.84;
        } else if ch.is_ascii_uppercase() {
            units += 0.68;
        } else {
            units += 0.57;
        }
    }
    (units * font_size).ceil()
}

fn wrap_lines(raw: &str, max_chars: usize) -> Vec<String> {
    let normalized = raw
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n")
        .replace("\\n", "\n");
    let mut out = Vec::new();
    for para in normalized.lines() {
        let clean = para.trim();
        if clean.is_empty() {
            continue;
        }
        if clean.chars().count() <= max_chars {
            out.push(clean.to_owned());
            continue;
        }
        let mut line = String::new();
        for word in clean.split_whitespace() {
            if line.is_empty() {
                line.push_str(word);
            } else if line.chars().count() + 1 + word.chars().count() <= max_chars {
                line.push(' ');
                line.push_str(word);
            } else {
                out.push(line);
                line = word.to_owned();
            }
        }
        if !line.is_empty() {
            out.push(line);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

fn unquote(raw: &str) -> String {
    let t = raw.trim();
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        t[1..t.len() - 1].to_owned()
    } else {
        t.to_owned()
    }
}

fn split_statements(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw_line in src.replace("\r\n", "\n").lines() {
        let line = raw_line.split("%%").next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let mut cur = String::new();
        let mut quote: Option<char> = None;
        let mut prev_escape = false;
        for ch in line.chars() {
            if !prev_escape && (ch == '"' || ch == '\'') {
                quote = match quote {
                    Some(q) if q == ch => None,
                    Some(q) => Some(q),
                    None => Some(ch),
                };
            }
            if ch == ';' && quote.is_none() {
                let s = cur.trim();
                if !s.is_empty() {
                    out.push(s.to_owned());
                }
                cur.clear();
            } else {
                cur.push(ch);
            }
            prev_escape = ch == '\\' && !prev_escape;
        }
        let s = cur.trim();
        if !s.is_empty() {
            out.push(s.to_owned());
        }
    }
    out
}

fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

#[derive(Debug)]
struct NodeToken {
    id: String,
    label: Option<String>,
    shape: Option<NodeShape>,
    tone: Option<UiTone>,
}

fn parse_node_token(raw: &str) -> Option<NodeToken> {
    let mut rest = raw.trim();
    if rest.is_empty() {
        return None;
    }
    let mut tone = None;
    if let Some(idx) = rest.rfind(":::") {
        let candidate = rest[idx + 3..].trim();
        if !candidate.is_empty()
            && candidate
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        {
            tone = Some(parse_tone_name(Some(candidate)));
            rest = rest[..idx].trim();
        }
    }

    let delimiters = [
        ("([", "])", NodeShape::Pill),
        ("[(", ")]", NodeShape::Database),
        ("((", "))", NodeShape::Circle),
        ("[[", "]]", NodeShape::Subroutine),
        ("[", "]", NodeShape::Rect),
        ("(", ")", NodeShape::Rounded),
        ("{", "}", NodeShape::Diamond),
    ];

    for (open, close, shape) in delimiters {
        if let Some(pos) = rest.find(open)
            && pos > 0
            && rest.ends_with(close)
            && rest.len() >= pos + open.len() + close.len()
        {
            let id = rest[..pos].trim();
            if is_valid_id(id) {
                let inner = unquote(&rest[pos + open.len()..rest.len() - close.len()]);
                let label = if inner.is_empty() {
                    id.to_owned()
                } else {
                    inner
                };
                return Some(NodeToken {
                    id: id.to_owned(),
                    label: Some(label),
                    shape: Some(shape),
                    tone,
                });
            }
        }
    }

    if is_valid_id(rest) {
        return Some(NodeToken {
            id: rest.to_owned(),
            label: None,
            shape: None,
            tone,
        });
    }
    None
}

#[derive(Debug)]
struct ParsedEdgeOp {
    label: Option<String>,
    style: EdgeStyle,
    arrow: bool,
}

fn find_next_edge_op(s: &str, from: usize) -> Option<(usize, usize, ParsedEdgeOp)> {
    // Supported forms: `-->|lbl|`, `-.->|lbl|`, `==>|lbl|`, `---|lbl|`, `-- lbl -->`, `-->`, `-.->`, `==>`, `---`
    let ops = [
        ("-.->", EdgeStyle::Dashed, true),
        ("-->", EdgeStyle::Solid, true),
        ("==>", EdgeStyle::Thick, true),
        ("--x", EdgeStyle::Solid, true),
        ("---", EdgeStyle::Solid, false),
    ];

    let bytes = s.as_bytes();
    let mut best: Option<(usize, usize, ParsedEdgeOp)> = None;

    // Check `-- label -->` / `-. label .->` style first or direct operators
    let mut idx = from;
    while idx < s.len() {
        if !s.is_char_boundary(idx) {
            idx += 1;
            continue;
        }
        let slice = &s[idx..];
        if let Some(after_dash) = slice.strip_prefix("-- ") {
            if let Some(rel_end) = after_dash.find(" -->") {
                let lbl = after_dash[..rel_end].trim();
                let end = idx + 3 + rel_end + 4;
                best = Some((
                    idx,
                    end,
                    ParsedEdgeOp {
                        label: (!lbl.is_empty()).then(|| unquote(lbl)),
                        style: EdgeStyle::Solid,
                        arrow: true,
                    },
                ));
                break;
            }
            if let Some(rel_end) = after_dash.find(" -.->") {
                let lbl = after_dash[..rel_end].trim();
                let end = idx + 3 + rel_end + 5;
                best = Some((
                    idx,
                    end,
                    ParsedEdgeOp {
                        label: (!lbl.is_empty()).then(|| unquote(lbl)),
                        style: EdgeStyle::Dashed,
                        arrow: true,
                    },
                ));
                break;
            }
        }
        for (op, style, arrow) in ops {
            if slice.starts_with(op) {
                let mut end = idx + op.len();
                let mut label = None;
                let after = s[end..].trim_start();
                if let Some(after_pipe) = after.strip_prefix('|')
                    && let Some(close_pipe) = after_pipe.find('|')
                {
                    let trimmed_ws = s[end..].len() - after.len();
                    let lbl = unquote(&after_pipe[..close_pipe]);
                    if !lbl.is_empty() {
                        label = Some(lbl);
                    }
                    end += trimmed_ws + 1 + close_pipe + 1;
                }
                best = Some((
                    idx,
                    end,
                    ParsedEdgeOp {
                        label,
                        style,
                        arrow,
                    },
                ));
                break;
            }
        }
        if best.is_some() {
            break;
        }
        idx += bytes[idx..]
            .first()
            .map_or(1, |_| slice.chars().next().map_or(1, char::len_utf8));
    }
    best
}

fn parse_flow_chain(stmt: &str) -> Option<Vec<(String, Option<ParsedEdgeOp>)>> {
    let mut segments = Vec::new();
    let mut cursor = 0usize;
    while let Some((start, end, op)) = find_next_edge_op(stmt, cursor) {
        let part = stmt[cursor..start].trim();
        segments.push((part.to_owned(), Some(op)));
        cursor = end;
    }
    if segments.is_empty() {
        return None;
    }
    let tail = stmt[cursor..].trim();
    segments.push((tail.to_owned(), None));
    Some(segments)
}

fn ensure_flow_node(
    tok: NodeToken,
    nodes: &mut BTreeMap<String, FlowNode>,
    node_order: &mut Vec<String>,
    groups: &mut [FlowGroup],
    group_stack: &[usize],
) -> String {
    let id = tok.id;
    let active_group = group_stack.last().copied();
    if let Some(existing) = nodes.get_mut(&id) {
        if let Some(lbl) = tok.label {
            existing.label = lbl;
        }
        if let Some(sh) = tok.shape {
            existing.shape = sh;
        }
        if let Some(tn) = tok.tone {
            existing.tone = tn;
        }
        if existing.group_id.is_none()
            && let Some(g_idx) = active_group
        {
            existing.group_id = Some(groups[g_idx].id.clone());
        }
    } else {
        node_order.push(id.clone());
        nodes.insert(
            id.clone(),
            FlowNode {
                id: id.clone(),
                label: tok.label.unwrap_or_else(|| id.clone()),
                subtitle: None,
                attrs: Vec::new(),
                detail: None,
                action: None,
                shape: tok.shape.unwrap_or(NodeShape::Rounded),
                tone: tok.tone.unwrap_or(UiTone::Neutral),
                group_id: active_group.map(|g| groups[g].id.clone()),
            },
        );
    }
    if let Some(g_idx) = active_group
        && !groups[g_idx].nodes.contains(&id)
    {
        groups[g_idx].nodes.push(id.clone());
    }
    id
}

fn parse_mermaid_flowchart(lines: &[String], kind: DiagramKind) -> ParsedDiagram {
    let first = &lines[0];
    let dir_token = first
        .split_whitespace()
        .nth(1)
        .unwrap_or("LR")
        .to_ascii_uppercase();
    let direction = match dir_token.as_str() {
        "RL" => FlowDirection::Rl,
        "TD" | "TB" => FlowDirection::Td,
        "BT" => FlowDirection::Bt,
        _ => FlowDirection::Lr,
    };

    let mut nodes: BTreeMap<String, FlowNode> = BTreeMap::new();
    let mut node_order: Vec<String> = Vec::new();
    let mut edges: Vec<FlowEdge> = Vec::new();
    let mut groups: Vec<FlowGroup> = Vec::new();
    let mut group_stack: Vec<usize> = Vec::new();

    for stmt in &lines[1..] {
        let lower = stmt.to_ascii_lowercase();
        if let Some(rest) = stmt.strip_prefix("subgraph ").or_else(|| {
            lower
                .starts_with("subgraph ")
                .then(|| &stmt["subgraph ".len()..])
        }) {
            let raw = rest.trim();
            let (gid, title) = if let Some(b_start) = raw.find('[')
                && raw.ends_with(']')
            {
                (
                    raw[..b_start].trim().to_owned(),
                    unquote(&raw[b_start + 1..raw.len() - 1]),
                )
            } else {
                let id = format!("grp_{}", groups.len());
                (id, unquote(raw))
            };
            groups.push(FlowGroup {
                id: if gid.is_empty() {
                    format!("grp_{}", groups.len())
                } else {
                    gid
                },
                title: if title.is_empty() {
                    "Group".to_owned()
                } else {
                    title
                },
                tone: UiTone::Neutral,
                nodes: Vec::new(),
            });
            group_stack.push(groups.len() - 1);
            continue;
        }
        if lower == "end" {
            group_stack.pop();
            continue;
        }
        if lower.starts_with("style ")
            || lower.starts_with("linkstyle ")
            || lower.starts_with("classdef ")
            || lower.starts_with("direction ")
        {
            continue;
        }
        if lower.starts_with("class ") {
            let parts: Vec<&str> = stmt.split_whitespace().collect();
            if parts.len() >= 3 {
                let tone = parse_tone_name(Some(parts[2]));
                for raw_id in parts[1].split(',') {
                    let id = raw_id.trim();
                    if is_valid_id(id) {
                        let nid = ensure_flow_node(
                            NodeToken {
                                id: id.to_owned(),
                                label: None,
                                shape: None,
                                tone: Some(tone),
                            },
                            &mut nodes,
                            &mut node_order,
                            &mut groups,
                            &group_stack,
                        );
                        if let Some(n) = nodes.get_mut(&nid) {
                            n.tone = tone;
                        }
                    }
                }
            }
            continue;
        }

        if let Some(chain) = parse_flow_chain(stmt) {
            for idx in 0..chain.len().saturating_sub(1) {
                let Some(ref op) = chain[idx].1 else {
                    continue;
                };
                let from_ids: Vec<String> = chain[idx]
                    .0
                    .split('&')
                    .filter_map(parse_node_token)
                    .map(|tok| {
                        ensure_flow_node(
                            tok,
                            &mut nodes,
                            &mut node_order,
                            &mut groups,
                            &group_stack,
                        )
                    })
                    .collect();
                let to_ids: Vec<String> = chain[idx + 1]
                    .0
                    .split('&')
                    .filter_map(parse_node_token)
                    .map(|tok| {
                        ensure_flow_node(
                            tok,
                            &mut nodes,
                            &mut node_order,
                            &mut groups,
                            &group_stack,
                        )
                    })
                    .collect();
                for f in &from_ids {
                    for t in &to_ids {
                        edges.push(FlowEdge {
                            from: f.clone(),
                            to: t.clone(),
                            label: op.label.clone(),
                            style: op.style,
                            arrow: op.arrow,
                        });
                    }
                }
            }
            continue;
        }

        if let Some(tok) = parse_node_token(stmt) {
            ensure_flow_node(tok, &mut nodes, &mut node_order, &mut groups, &group_stack);
        }
    }

    let ordered_nodes = node_order
        .into_iter()
        .filter_map(|id| nodes.remove(&id))
        .map(|mut n| {
            let normalized = n
                .label
                .replace("<br/>", "\n")
                .replace("<br />", "\n")
                .replace("<br>", "\n")
                .replace("\\n", "\n");
            let parts: Vec<String> = normalized
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            if parts.len() > 1 {
                n.label = parts[0].clone();
                n.subtitle = Some(parts[1..].join(" · "));
            } else if let Some(first_part) = parts.first() {
                n.label = first_part.clone();
            }
            n
        })
        .collect();

    ParsedDiagram::Flow {
        kind,
        direction,
        groups,
        nodes: ordered_nodes,
        edges,
    }
}

fn parse_mermaid_state(lines: &[String]) -> ParsedDiagram {
    let mut flow_lines = vec!["flowchart LR".to_owned()];
    let mut term_count = 0usize;
    let mut map_id = |raw: &str| -> String {
        if raw.trim() == "[*]" {
            term_count += 1;
            format!("_term_{term_count}(( )):::muted")
        } else {
            raw.trim().to_owned()
        }
    };

    for stmt in &lines[1..] {
        let lower = stmt.to_ascii_lowercase();
        if let Some(dir) = lower.strip_prefix("direction ") {
            flow_lines[0] = format!("flowchart {}", dir.trim().to_ascii_uppercase());
            continue;
        }
        if lower.starts_with("state ")
            && let Some(as_idx) = lower.find(" as ")
        {
            let lbl = unquote(&stmt[6..as_idx]);
            let id = stmt[as_idx + 4..].trim();
            if is_valid_id(id) {
                flow_lines.push(format!("{id}({lbl})"));
            }
            continue;
        }
        if let Some(arrow_pos) = stmt.find("-->") {
            let lhs = stmt[..arrow_pos].trim();
            let rhs_and_lbl = &stmt[arrow_pos + 3..];
            let (rhs, lbl) = if let Some(colon) = rhs_and_lbl.find(':') {
                (
                    rhs_and_lbl[..colon].trim(),
                    Some(rhs_and_lbl[colon + 1..].trim()),
                )
            } else {
                (rhs_and_lbl.trim(), None)
            };
            let from = map_id(lhs);
            let to = map_id(rhs);
            match lbl {
                Some(l) if !l.is_empty() => flow_lines.push(format!("{from} -->|{l}| {to}")),
                _ => flow_lines.push(format!("{from} --> {to}")),
            }
        }
    }
    parse_mermaid_flowchart(&flow_lines, DiagramKind::State)
}

fn parse_mermaid_sequence(lines: &[String]) -> ParsedDiagram {
    let mut participants: Vec<SeqParticipant> = Vec::new();
    let mut index_by_id: HashMap<String, usize> = HashMap::new();
    let mut events: Vec<SeqEvent> = Vec::new();
    let mut blocks: Vec<SeqBlock> = Vec::new();
    let mut block_stack: Vec<usize> = Vec::new();

    let mut ensure_participant = |id: &str, label: Option<String>| {
        let clean = id.trim();
        if clean.is_empty() {
            return;
        }
        if let Some(&idx) = index_by_id.get(clean) {
            if let Some(lbl) = label
                && !lbl.is_empty()
            {
                participants[idx].label = lbl;
            }
        } else {
            let idx = participants.len();
            index_by_id.insert(clean.to_owned(), idx);
            participants.push(SeqParticipant {
                id: clean.to_owned(),
                label: label.unwrap_or_else(|| clean.to_owned()),
            });
        }
    };

    for stmt in &lines[1..] {
        let lower = stmt.to_ascii_lowercase();
        if let Some(rest) = lower
            .strip_prefix("participant ")
            .map(|_| stmt["participant ".len()..].trim())
            .or_else(|| {
                lower
                    .strip_prefix("actor ")
                    .map(|_| stmt["actor ".len()..].trim())
            })
        {
            if let Some(as_idx) = rest.to_ascii_lowercase().find(" as ") {
                let id = rest[..as_idx].trim();
                let lbl = unquote(&rest[as_idx + 4..]);
                ensure_participant(id, Some(lbl));
            } else {
                ensure_participant(rest, None);
            }
            continue;
        }

        let block_kw = ["alt", "opt", "loop", "par", "critical"]
            .into_iter()
            .find(|kw| lower == *kw || lower.starts_with(&format!("{kw} ")));
        if let Some(kw) = block_kw {
            let label = stmt[kw.len()..].trim().to_owned();
            blocks.push(SeqBlock {
                kind: kw.to_owned(),
                label,
                start_row: events.len(),
                else_rows: Vec::new(),
                end_row: events.len(),
            });
            block_stack.push(blocks.len() - 1);
            continue;
        }
        if let Some(else_lbl) = lower
            .strip_prefix("else")
            .map(|_| stmt[4..].trim().to_owned())
            && let Some(&b_idx) = block_stack.last()
        {
            blocks[b_idx].else_rows.push((events.len(), else_lbl));
            continue;
        }
        if lower == "end" {
            if let Some(b_idx) = block_stack.pop() {
                blocks[b_idx].end_row = events.len().saturating_sub(1).max(blocks[b_idx].start_row);
            }
            continue;
        }
        if lower.starts_with("note ")
            && let Some(colon) = stmt.find(':')
        {
            let head = stmt[5..colon].trim();
            let text = stmt[colon + 1..].trim().to_owned();
            let head_lower = head.to_ascii_lowercase();
            let (pos, targets_raw) = if let Some(rest) = head_lower.strip_prefix("over ") {
                ("over", &head[5..5 + rest.len()])
            } else if let Some(rest) = head_lower.strip_prefix("right of ") {
                ("right of", &head[9..9 + rest.len()])
            } else if let Some(rest) = head_lower.strip_prefix("left of ") {
                ("left of", &head[8..8 + rest.len()])
            } else {
                ("over", head)
            };
            let targets: Vec<String> = targets_raw
                .split(',')
                .map(|t| t.trim().to_owned())
                .filter(|t| !t.is_empty())
                .collect();
            for t in &targets {
                ensure_participant(t, None);
            }
            events.push(SeqEvent::Note {
                pos: pos.to_owned(),
                targets,
                text,
            });
            continue;
        }

        for op in ["-->>", "->>", "-->", "->", "--x", "-x"] {
            if let Some(op_idx) = stmt.find(op) {
                let from = stmt[..op_idx].trim();
                let after = &stmt[op_idx + op.len()..];
                if let Some(colon) = after.find(':') {
                    let to = after[..colon].trim().trim_start_matches(['+', '-']);
                    let text = after[colon + 1..].trim().to_owned();
                    ensure_participant(from, None);
                    ensure_participant(to, None);
                    events.push(SeqEvent::Msg {
                        from: from.to_owned(),
                        to: to.to_owned(),
                        text,
                        dashed: op.starts_with("--"),
                    });
                }
                break;
            }
        }
    }

    ParsedDiagram::Sequence {
        participants,
        events,
        blocks,
    }
}

fn ensure_er_entity(
    name: &str,
    entities: &mut BTreeMap<String, FlowNode>,
    order: &mut Vec<String>,
) {
    if !entities.contains_key(name) {
        order.push(name.to_owned());
        entities.insert(
            name.to_owned(),
            FlowNode {
                id: name.to_owned(),
                label: name.to_owned(),
                subtitle: None,
                attrs: Vec::new(),
                detail: None,
                action: None,
                shape: NodeShape::Entity,
                tone: UiTone::Neutral,
                group_id: None,
            },
        );
    }
}

fn parse_mermaid_er(lines: &[String]) -> ParsedDiagram {
    let mut entities: BTreeMap<String, FlowNode> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    let mut edges: Vec<FlowEdge> = Vec::new();
    let mut current: Option<String> = None;

    for stmt in &lines[1..] {
        if let Some(ref ent_name) = current {
            if stmt == "}" {
                current = None;
            } else if let Some(ent) = entities.get_mut(ent_name) {
                ent.attrs.push(stmt.clone());
            }
            continue;
        }
        if let Some(open) = stmt.strip_suffix('{').map(str::trim)
            && is_valid_id(open)
        {
            ensure_er_entity(open, &mut entities, &mut order);
            current = Some(open.to_owned());
            continue;
        }
        // Relationship like `BOT ||--o{ MESSAGE : sends`
        let (rel_part, lbl) = if let Some(colon) = stmt.find(':') {
            (stmt[..colon].trim(), Some(unquote(&stmt[colon + 1..])))
        } else {
            (stmt.as_str(), None)
        };
        let parts: Vec<&str> = rel_part.split_whitespace().collect();
        if parts.len() == 3 && (parts[1].contains("--") || parts[1].contains("..")) {
            ensure_er_entity(parts[0], &mut entities, &mut order);
            ensure_er_entity(parts[2], &mut entities, &mut order);
            edges.push(FlowEdge {
                from: parts[0].to_owned(),
                to: parts[2].to_owned(),
                label: lbl.filter(|s| !s.is_empty()),
                style: if parts[1].contains("..") {
                    EdgeStyle::Dashed
                } else {
                    EdgeStyle::Solid
                },
                arrow: true,
            });
        }
    }

    let nodes = order
        .into_iter()
        .filter_map(|id| entities.remove(&id))
        .collect();
    ParsedDiagram::Flow {
        kind: DiagramKind::Er,
        direction: FlowDirection::Lr,
        groups: Vec::new(),
        nodes,
        edges,
    }
}

fn parse_mermaid_timeline(lines: &[String]) -> ParsedDiagram {
    let mut title = None;
    let mut section = String::new();
    let mut items = Vec::new();
    for stmt in &lines[1..] {
        let lower = stmt.to_ascii_lowercase();
        if lower.strip_prefix("title ").is_some() {
            title = Some(stmt[6..].trim().to_owned());
            continue;
        }
        if lower.strip_prefix("section ").is_some() {
            section = stmt[8..].trim().to_owned();
            continue;
        }
        let parts: Vec<&str> = stmt
            .split(':')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if !parts.is_empty() {
            let step = parts[0].to_owned();
            let item_title = parts.get(1).copied().unwrap_or(parts[0]).to_owned();
            let detail = if parts.len() > 2 {
                parts[2..].join(" · ")
            } else {
                section.clone()
            };
            items.push(TimelineItem {
                step,
                title: item_title,
                detail,
                tone: UiTone::Accent,
                action: None,
            });
        }
    }
    ParsedDiagram::Timeline { title, items }
}

#[derive(Deserialize)]
struct JsonDiagramSpec {
    #[serde(default)]
    r#type: Option<String>,
    #[serde(default)]
    direction: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    groups: Vec<JsonGroupSpec>,
    #[serde(default)]
    nodes: Vec<JsonNodeSpec>,
    #[serde(default)]
    edges: Vec<JsonEdgeSpec>,
    #[serde(default)]
    participants: Vec<JsonParticipantSpec>,
    #[serde(default)]
    events: Vec<JsonSeqEventSpec>,
    #[serde(default)]
    items: Vec<JsonTimelineSpec>,
}

#[derive(Deserialize)]
struct JsonGroupSpec {
    id: Option<String>,
    title: Option<String>,
    label: Option<String>,
    tone: Option<String>,
    #[serde(default)]
    nodes: Vec<String>,
}

#[derive(Deserialize)]
struct JsonNodeSpec {
    id: String,
    label: Option<String>,
    subtitle: Option<String>,
    detail: Option<String>,
    action: Option<String>,
    shape: Option<String>,
    tone: Option<String>,
    #[serde(default)]
    attrs: Vec<String>,
    group: Option<String>,
    #[serde(rename = "groupId")]
    group_id: Option<String>,
}

#[derive(Deserialize)]
struct JsonEdgeSpec {
    from: String,
    to: String,
    label: Option<String>,
    style: Option<String>,
    arrow: Option<bool>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonParticipantSpec {
    Id(String),
    Full { id: String, label: Option<String> },
}

#[derive(Deserialize)]
struct JsonSeqEventSpec {
    kind: Option<String>,
    from: Option<String>,
    to: Option<String>,
    label: Option<String>,
    text: Option<String>,
    style: Option<String>,
    pos: Option<String>,
    #[serde(default)]
    targets: Vec<String>,
}

#[derive(Deserialize)]
struct JsonTimelineSpec {
    step: Option<String>,
    title: Option<String>,
    label: Option<String>,
    detail: Option<String>,
    subtitle: Option<String>,
    status: Option<String>,
    tone: Option<String>,
    action: Option<String>,
}

fn parse_json_diagram(value: &Value) -> Result<ParsedDiagram, String> {
    let spec: JsonDiagramSpec =
        serde_json::from_value(value.clone()).map_err(|e| format!("Invalid diagram JSON: {e}"))?;
    let kind = spec
        .r#type
        .as_deref()
        .unwrap_or("flowchart")
        .to_ascii_lowercase();
    match kind.as_str() {
        "sequence" => {
            let participants = if !spec.participants.is_empty() {
                spec.participants
                    .into_iter()
                    .map(|p| match p {
                        JsonParticipantSpec::Id(id) => SeqParticipant {
                            label: id.clone(),
                            id,
                        },
                        JsonParticipantSpec::Full { id, label } => SeqParticipant {
                            label: label.unwrap_or_else(|| id.clone()),
                            id,
                        },
                    })
                    .collect()
            } else {
                spec.nodes
                    .into_iter()
                    .map(|n| SeqParticipant {
                        label: n.label.unwrap_or_else(|| n.id.clone()),
                        id: n.id,
                    })
                    .collect()
            };
            let events = if !spec.events.is_empty() {
                spec.events
                    .into_iter()
                    .filter_map(|ev| {
                        if ev.kind.as_deref() == Some("note") {
                            Some(SeqEvent::Note {
                                pos: ev.pos.unwrap_or_else(|| "over".to_owned()),
                                targets: ev.targets,
                                text: ev.text.or(ev.label).unwrap_or_default(),
                            })
                        } else {
                            Some(SeqEvent::Msg {
                                from: ev.from?,
                                to: ev.to?,
                                text: ev.text.or(ev.label).unwrap_or_default(),
                                dashed: ev.style.as_deref() == Some("dashed"),
                            })
                        }
                    })
                    .collect()
            } else {
                spec.edges
                    .into_iter()
                    .map(|e| SeqEvent::Msg {
                        from: e.from,
                        to: e.to,
                        text: e.label.unwrap_or_default(),
                        dashed: e.style.as_deref() == Some("dashed"),
                    })
                    .collect()
            };
            Ok(ParsedDiagram::Sequence {
                participants,
                events,
                blocks: Vec::new(),
            })
        }
        "timeline" => {
            let items = spec
                .items
                .into_iter()
                .enumerate()
                .map(|(i, it)| {
                    let tone = parse_tone_name(it.tone.as_deref().or(it.status.as_deref()));
                    TimelineItem {
                        step: it.step.unwrap_or_else(|| format!("Step {}", i + 1)),
                        title: it
                            .title
                            .or(it.label)
                            .unwrap_or_else(|| format!("Step {}", i + 1)),
                        detail: it.detail.or(it.subtitle).unwrap_or_default(),
                        tone: if tone == UiTone::Neutral {
                            UiTone::Accent
                        } else {
                            tone
                        },
                        action: it.action,
                    }
                })
                .collect();
            Ok(ParsedDiagram::Timeline {
                title: spec.title,
                items,
            })
        }
        _ => {
            let direction = match spec
                .direction
                .as_deref()
                .unwrap_or("LR")
                .to_ascii_uppercase()
                .as_str()
            {
                "RL" => FlowDirection::Rl,
                "TD" | "TB" => FlowDirection::Td,
                "BT" => FlowDirection::Bt,
                _ => FlowDirection::Lr,
            };
            let groups: Vec<FlowGroup> = spec
                .groups
                .into_iter()
                .enumerate()
                .map(|(i, g)| {
                    let id = g.id.unwrap_or_else(|| format!("grp_{i}"));
                    FlowGroup {
                        title: g.title.or(g.label).unwrap_or_else(|| id.clone()),
                        id,
                        tone: parse_tone_name(g.tone.as_deref()),
                        nodes: g.nodes,
                    }
                })
                .collect();
            let mut group_lookup = HashMap::new();
            for g in &groups {
                for nid in &g.nodes {
                    group_lookup.insert(nid.clone(), g.id.clone());
                }
            }
            let nodes = spec
                .nodes
                .into_iter()
                .map(|n| {
                    let shape = match n.shape.as_deref().map(str::to_ascii_lowercase).as_deref() {
                        Some("rect") => NodeShape::Rect,
                        Some("pill") => NodeShape::Pill,
                        Some("diamond") => NodeShape::Diamond,
                        Some("db" | "database") => NodeShape::Database,
                        Some("circle") => NodeShape::Circle,
                        Some("subroutine") => NodeShape::Subroutine,
                        Some("entity") => NodeShape::Entity,
                        _ if !n.attrs.is_empty() => NodeShape::Entity,
                        _ => NodeShape::Rounded,
                    };
                    let gid = n
                        .group_id
                        .or(n.group)
                        .or_else(|| group_lookup.get(&n.id).cloned());
                    FlowNode {
                        label: n.label.unwrap_or_else(|| n.id.clone()),
                        id: n.id,
                        subtitle: n.subtitle,
                        attrs: n.attrs,
                        detail: n.detail,
                        action: n.action,
                        shape,
                        tone: parse_tone_name(n.tone.as_deref()),
                        group_id: gid,
                    }
                })
                .collect();
            let edges = spec
                .edges
                .into_iter()
                .map(|e| FlowEdge {
                    from: e.from,
                    to: e.to,
                    label: e.label,
                    style: match e.style.as_deref() {
                        Some("dashed") => EdgeStyle::Dashed,
                        Some("thick") => EdgeStyle::Thick,
                        _ => EdgeStyle::Solid,
                    },
                    arrow: e.arrow.unwrap_or(true),
                })
                .collect();
            Ok(ParsedDiagram::Flow {
                kind: DiagramKind::Flowchart,
                direction,
                groups,
                nodes,
                edges,
            })
        }
    }
}

fn parse_diagram(input: &DiagramInput) -> Result<ParsedDiagram, String> {
    match input {
        DiagramInput::Json(val) => parse_json_diagram(val),
        DiagramInput::Mermaid(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err("Diagram source is empty.".to_owned());
            }
            if trimmed.starts_with('{') {
                let val: Value = serde_json::from_str(trimmed)
                    .map_err(|e| format!("Invalid diagram JSON: {e}"))?;
                return parse_json_diagram(&val);
            }
            let lines = split_statements(trimmed);
            if lines.is_empty() {
                return Err("No diagram statements found.".to_owned());
            }
            let head = lines[0].to_ascii_lowercase();
            if head.starts_with("flowchart") || head.starts_with("graph") {
                Ok(parse_mermaid_flowchart(&lines, DiagramKind::Flowchart))
            } else if head.starts_with("sequencediagram") {
                Ok(parse_mermaid_sequence(&lines))
            } else if head.starts_with("statediagram") {
                Ok(parse_mermaid_state(&lines))
            } else if head.starts_with("erdiagram") {
                Ok(parse_mermaid_er(&lines))
            } else if head.starts_with("timeline") {
                Ok(parse_mermaid_timeline(&lines))
            } else if lines
                .iter()
                .any(|l| l.contains("-->") || l.contains("-.->") || l.contains("==>"))
            {
                let mut prefixed = Vec::with_capacity(lines.len() + 1);
                prefixed.push("flowchart LR".to_owned());
                prefixed.extend(lines);
                Ok(parse_mermaid_flowchart(&prefixed, DiagramKind::Flowchart))
            } else {
                Err(format!("Unsupported diagram header: \"{}\"", lines[0]))
            }
        }
    }
}

fn layout_flowchart(
    kind: DiagramKind,
    direction: FlowDirection,
    groups: &[FlowGroup],
    nodes: &[FlowNode],
    edges: &[FlowEdge],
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
                    action: n.action.clone(),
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
                    action: n.action.clone(),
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
                action: n.action.clone(),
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
    let rank_gap = if horizontal {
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

    let pad = 20.0_f32;
    let shift_x = pad - min_x;
    let shift_y = pad - min_y;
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
        kind,
        width: (max_x - min_x + pad * 2.0).max(240.0),
        height: (max_y - min_y + pad * 2.0).max(110.0),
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
    let mut cur_x = 28.0 + box_widths[0] * 0.5;
    xs.push(cur_x);
    for gap in col_gaps {
        cur_x += gap;
        xs.push(cur_x);
    }

    let header_y = 18.0_f32;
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
    let total_w = (xs[p_count - 1] + box_widths[p_count - 1] * 0.5 + 36.0).max(280.0);
    let total_h = lifeline_bottom + 20.0;

    let row_y = |row_idx: usize| -> f32 { start_y + (row_idx as f32) * row_h };
    let laid_blocks = blocks
        .iter()
        .map(|b| {
            let y1 = row_y(b.start_row) - 22.0;
            let y2 = row_y(b.end_row) + 18.0;
            LaidOutSeqBlock {
                kind: b.kind.clone(),
                label: b.label.clone(),
                x: 12.0,
                y: y1,
                w: total_w - 24.0,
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
    let pad_x = 20.0_f32;
    let axis_y = if title.is_some() { 48.0 } else { 22.0 };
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
                action: it.action.clone(),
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
    let height = card_y + max_h + 18.0;
    Ok(DiagramLayout::Timeline {
        width,
        height,
        title,
        axis_y,
        cards,
    })
}

fn build_layout(input: &DiagramInput) -> Result<DiagramLayout, String> {
    match parse_diagram(input)? {
        ParsedDiagram::Flow {
            kind,
            direction,
            groups,
            nodes,
            edges,
        } => layout_flowchart(kind, direction, &groups, &nodes, &edges),
        ParsedDiagram::Sequence {
            participants,
            events,
            blocks,
        } => layout_sequence(&participants, &events, &blocks),
        ParsedDiagram::Timeline { title, items } => layout_timeline(title, &items),
    }
}

fn eval_cubic_tangent(
    start: (f32, f32),
    ctrl1: (f32, f32),
    ctrl2: (f32, f32),
    end: (f32, f32),
) -> (f32, f32) {
    let dx = end.0 - ctrl2.0;
    let dy = end.1 - ctrl2.1;
    if dx.abs() > 0.01 || dy.abs() > 0.01 {
        return (dx, dy);
    }
    let dx2 = end.0 - ctrl1.0;
    let dy2 = end.1 - ctrl1.1;
    if dx2.abs() > 0.01 || dy2.abs() > 0.01 {
        return (dx2, dy2);
    }
    (end.0 - start.0, end.1 - start.1)
}

fn paint_arrow_head(ex: f32, ey: f32, dx: f32, dy: f32, color: Hsla, window: &mut Window) {
    let len = (dx * dx + dy * dy).sqrt();
    if len < 0.001 {
        return;
    }
    let ux = dx / len;
    let uy = dy / len;
    let nx = -uy;
    let ny = ux;
    let size = 7.5_f32;
    let wing = 3.8_f32;
    let mut head = PathBuilder::fill();
    head.move_to(point(px(ex), px(ey)));
    head.line_to(point(
        px(ex - ux * size + nx * wing),
        px(ey - uy * size + ny * wing),
    ));
    head.line_to(point(
        px(ex - ux * size - nx * wing),
        px(ey - uy * size - ny * wing),
    ));
    head.close();
    if let Ok(built) = head.build() {
        window.paint_path(built, color);
    }
}

#[derive(IntoElement)]
pub struct NativeDiagram {
    id: SharedString,
    title: Option<String>,
    input: DiagramInput,
    rush: RushTheme,
    on_action: Option<DiagramActionHandler>,
    show_chrome: bool,
}

impl NativeDiagram {
    pub fn new(
        id: SharedString,
        title: Option<String>,
        input: DiagramInput,
        rush: RushTheme,
        on_action: Option<DiagramActionHandler>,
        show_chrome: bool,
    ) -> Self {
        Self {
            id,
            title,
            input,
            rush,
            on_action,
            show_chrome,
        }
    }
}

impl RenderOnce for NativeDiagram {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rush = self.rush;
        let zoom_state = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "diagram-zoom"),
            cx,
            |_, _| 1.0_f32,
        );
        let hover_state = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "diagram-hover"),
            cx,
            |_, _| None::<String>,
        );

        let zoom = (*zoom_state.read(cx)).clamp(0.55, 2.0);
        let hovered_id = hover_state.read(cx).clone();

        let layout = match build_layout(&self.input) {
            Ok(l) => l,
            Err(err) => {
                return v_flex()
                    .w_full()
                    .p_3()
                    .gap_1p5()
                    .rounded(RADIUS_LG)
                    .bg(rush.attention_surface)
                    .border_1()
                    .border_color(rush.attention.opacity(0.45))
                    .child(
                        h_flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                Icon::new(KitIcon::CircleAlert)
                                    .size(ICON_SM)
                                    .text_color(rush.attention_fill),
                            )
                            .child(
                                div()
                                    .type_size(TYPE_SECONDARY)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rush.text)
                                    .child(format!("Could not render diagram: {err}")),
                            ),
                    )
                    .into_any_element();
            }
        };

        let (base_w, base_h) = layout.dimensions();
        let stage_w = base_w * zoom;
        let stage_h = base_h * zoom;

        let kind_title = self
            .title
            .clone()
            .unwrap_or_else(|| layout.kind().title().to_owned());

        let zoom_out_state = zoom_state.clone();
        let zoom_in_state = zoom_state.clone();
        let zoom_reset_state = zoom_state;

        let hovered_detail = match &layout {
            DiagramLayout::Flow { nodes, .. } => hovered_id.as_ref().and_then(|hid| {
                nodes.iter().find(|n| &n.id == hid).and_then(|n| {
                    let parts: Vec<String> = [
                        n.detail.clone(),
                        n.action.as_ref().map(|a| format!("Click: {a}")),
                    ]
                    .into_iter()
                    .flatten()
                    .collect();
                    (!parts.is_empty()).then(|| parts.join(" — "))
                })
            }),
            _ => None,
        };

        let stage_body: AnyElement = match layout {
            DiagramLayout::Flow {
                groups,
                nodes,
                edges,
                ..
            } => {
                let edges_for_canvas = edges.clone();
                let groups_for_canvas = groups.clone();
                let nodes_for_canvas = nodes.clone();
                let hovered_for_canvas = hovered_id.clone();

                let group_overlays: Vec<AnyElement> = groups
                    .iter()
                    .map(|g| {
                        div()
                            .absolute()
                            .left(px(g.x * zoom + 10.0 * zoom))
                            .top(px(g.y * zoom + 5.0 * zoom))
                            .type_size(TYPE_MICRO)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rush.text_muted)
                            .child(g.title.clone())
                            .into_any_element()
                    })
                    .collect();

                let edge_label_overlays: Vec<AnyElement> = edges
                    .iter()
                    .filter_map(|e| {
                        let lbl = e.label.as_ref()?.clone();
                        let lw = (estimate_text_width(&lbl, 11.0) + 14.0).max(30.0);
                        let lh = 20.0_f32;
                        let dimmed = hovered_id
                            .as_ref()
                            .is_some_and(|hid| &e.from != hid && &e.to != hid);
                        Some(
                            div()
                                .absolute()
                                .left(px(e.label_x * zoom - lw * 0.5))
                                .top(px(e.label_y * zoom - lh * 0.5))
                                .w(px(lw))
                                .h(px(lh))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(RADIUS_SM)
                                .bg(rush.surface)
                                .border_1()
                                .border_color(rush.border)
                                .when(dimmed, |d| d.opacity(0.35))
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(lbl)
                                .into_any_element(),
                        )
                    })
                    .collect();

                let connected_nodes: HashSet<String> = hovered_id
                    .as_ref()
                    .map(|hid| {
                        let mut set = HashSet::from([hid.clone()]);
                        for e in &edges {
                            if &e.from == hid {
                                set.insert(e.to.clone());
                            } else if &e.to == hid {
                                set.insert(e.from.clone());
                            }
                        }
                        set
                    })
                    .unwrap_or_default();

                let node_overlays: Vec<AnyElement> = nodes
                    .into_iter()
                    .enumerate()
                    .map(|(idx, n)| {
                        if n.shape == NodeShape::Circle && n.lines.is_empty() {
                            return div().into_any_element();
                        }
                        let palette = tone_palette(n.tone, rush);
                        let dimmed = hovered_id.is_some() && !connected_nodes.contains(&n.id);
                        let active = hovered_id.as_deref() == Some(n.id.as_str());
                        let hs = hover_state.clone();
                        let nid = n.id.clone();
                        let on_act = self.on_action.clone();
                        let click_action = n.action.clone();

                        let card_radius = match n.shape {
                            NodeShape::Pill | NodeShape::Circle => RADIUS_PILL,
                            NodeShape::Rect | NodeShape::Entity => RADIUS_SM,
                            _ => RADIUS_MD,
                        };
                        let custom_canvas_shape =
                            matches!(n.shape, NodeShape::Diamond | NodeShape::Database);

                        div()
                            .id(SharedString::from(format!("{}-node-{idx}", self.id)))
                            .absolute()
                            .left(px(n.x * zoom))
                            .top(px(n.y * zoom))
                            .w(px(n.w * zoom))
                            .h(px(n.h * zoom))
                            .when(!custom_canvas_shape, |d| {
                                d.rounded(card_radius)
                                    .bg(palette.fill)
                                    .border_1()
                                    .border_color(if active { rush.accent } else { palette.border })
                            })
                            .when(dimmed, |d| d.opacity(0.42))
                            .when(click_action.is_some(), |d| d.cursor_pointer())
                            .on_hover(move |entered, _, cx| {
                                hs.update(cx, |cur, cx| {
                                    let changed = if *entered {
                                        if cur.as_deref() != Some(nid.as_str()) {
                                            *cur = Some(nid.clone());
                                            true
                                        } else {
                                            false
                                        }
                                    } else if cur.as_deref() == Some(nid.as_str()) {
                                        *cur = None;
                                        true
                                    } else {
                                        false
                                    };
                                    if changed {
                                        cx.notify();
                                    }
                                });
                            })
                            .when_some(click_action.zip(on_act), |d, (act, cb)| {
                                d.on_click(move |_, window, cx| cb(act.clone(), window, cx))
                            })
                            .child(if n.shape == NodeShape::Entity {
                                v_flex()
                                    .size_full()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .w_full()
                                            .px_2p5()
                                            .py_1()
                                            .bg(rush.sunken)
                                            .border_b_1()
                                            .border_color(palette.border)
                                            .text_center()
                                            .truncate()
                                            .type_size(TYPE_MICRO)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rush.text)
                                            .child(n.lines.join(" ")),
                                    )
                                    .child(v_flex().px_2p5().py_1().gap_0p5().children(
                                        n.attrs.into_iter().map(|attr| {
                                            div()
                                                .truncate()
                                                .type_size(TYPE_MICRO)
                                                .text_color(rush.text_muted)
                                                .child(attr)
                                        }),
                                    ))
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .size_full()
                                    .px_2()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        div()
                                            .text_center()
                                            .type_size(TYPE_MICRO)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rush.text)
                                            .child(n.lines.join("\n")),
                                    )
                                    .when(!n.sub_lines.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .text_center()
                                                .type_size(TYPE_MICRO)
                                                .text_color(rush.text_muted)
                                                .child(n.sub_lines.join(" · ")),
                                        )
                                    })
                                    .into_any_element()
                            })
                            .into_any_element()
                    })
                    .collect();

                div()
                    .relative()
                    .w(px(stage_w))
                    .h(px(stage_h))
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |_, bounds, window, _| {
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);

                                // Subgraph frames
                                for g in &groups_for_canvas {
                                    let pal = tone_palette(g.tone, rush);
                                    let x = ox + g.x * zoom;
                                    let y = oy + g.y * zoom;
                                    let w = g.w * zoom;
                                    let h = g.h * zoom;
                                    let mut fill = PathBuilder::fill();
                                    fill.move_to(point(px(x), px(y)));
                                    fill.line_to(point(px(x + w), px(y)));
                                    fill.line_to(point(px(x + w), px(y + h)));
                                    fill.line_to(point(px(x), px(y + h)));
                                    fill.close();
                                    if let Ok(built) = fill.build() {
                                        window.paint_path(built, rush.sunken.opacity(0.65));
                                    }
                                    let mut stroke = PathBuilder::stroke(px(1.0))
                                        .dash_array(&[px(4.0), px(3.0)]);
                                    stroke.move_to(point(px(x), px(y)));
                                    stroke.line_to(point(px(x + w), px(y)));
                                    stroke.line_to(point(px(x + w), px(y + h)));
                                    stroke.line_to(point(px(x), px(y + h)));
                                    stroke.close();
                                    if let Ok(built) = stroke.build() {
                                        window.paint_path(built, pal.border);
                                    }
                                }

                                // Diamond, DB, and start/end Circle node geometries
                                for n in &nodes_for_canvas {
                                    let pal = tone_palette(n.tone, rush);
                                    let x = ox + n.x * zoom;
                                    let y = oy + n.y * zoom;
                                    let w = n.w * zoom;
                                    let h = n.h * zoom;
                                    if n.shape == NodeShape::Circle && n.lines.is_empty() {
                                        let r = (w.min(h) * 0.5).max(4.0);
                                        let cx = x + w * 0.5;
                                        let cy = y + h * 0.5;
                                        let mut dot = PathBuilder::fill();
                                        dot.move_to(point(px(cx - r), px(cy)));
                                        dot.curve_to(
                                            point(px(cx), px(cy - r)),
                                            point(px(cx - r), px(cy - r)),
                                        );
                                        dot.curve_to(
                                            point(px(cx + r), px(cy)),
                                            point(px(cx + r), px(cy - r)),
                                        );
                                        dot.curve_to(
                                            point(px(cx), px(cy + r)),
                                            point(px(cx + r), px(cy + r)),
                                        );
                                        dot.curve_to(
                                            point(px(cx - r), px(cy)),
                                            point(px(cx - r), px(cy + r)),
                                        );
                                        dot.close();
                                        if let Ok(built) = dot.build() {
                                            window.paint_path(built, rush.text_muted);
                                        }
                                    } else if n.shape == NodeShape::Diamond {
                                        let cx = x + w * 0.5;
                                        let cy = y + h * 0.5;
                                        let mut poly = PathBuilder::fill();
                                        poly.move_to(point(px(cx), px(y)));
                                        poly.line_to(point(px(x + w), px(cy)));
                                        poly.line_to(point(px(cx), px(y + h)));
                                        poly.line_to(point(px(x), px(cy)));
                                        poly.close();
                                        if let Ok(built) = poly.build() {
                                            window.paint_path(built, pal.fill);
                                        }
                                        let mut st = PathBuilder::stroke(px(1.3));
                                        st.move_to(point(px(cx), px(y)));
                                        st.line_to(point(px(x + w), px(cy)));
                                        st.line_to(point(px(cx), px(y + h)));
                                        st.line_to(point(px(x), px(cy)));
                                        st.close();
                                        if let Ok(built) = st.build() {
                                            window.paint_path(built, pal.border);
                                        }
                                    } else if n.shape == NodeShape::Database {
                                        let mut body = PathBuilder::fill();
                                        body.move_to(point(px(x), px(y + 6.0 * zoom)));
                                        body.line_to(point(px(x + w), px(y + 6.0 * zoom)));
                                        body.line_to(point(px(x + w), px(y + h - 4.0 * zoom)));
                                        body.line_to(point(px(x), px(y + h - 4.0 * zoom)));
                                        body.close();
                                        if let Ok(built) = body.build() {
                                            window.paint_path(built, pal.fill);
                                        }
                                        let mut st = PathBuilder::stroke(px(1.3));
                                        st.move_to(point(px(x), px(y + 6.0 * zoom)));
                                        st.line_to(point(px(x + w), px(y + 6.0 * zoom)));
                                        st.line_to(point(px(x + w), px(y + h - 4.0 * zoom)));
                                        st.line_to(point(px(x), px(y + h - 4.0 * zoom)));
                                        st.close();
                                        if let Ok(built) = st.build() {
                                            window.paint_path(built, pal.border);
                                        }
                                        let mut cap = PathBuilder::stroke(px(1.0));
                                        cap.move_to(point(px(x), px(y + 12.0 * zoom)));
                                        cap.curve_to(
                                            point(px(x + w), px(y + 12.0 * zoom)),
                                            point(px(x + w * 0.5), px(y + 18.0 * zoom)),
                                        );
                                        if let Ok(built) = cap.build() {
                                            window.paint_path(built, pal.border);
                                        }
                                    }
                                }

                                // Cubic Bezier edges + arrowheads (non-highlighted first, hovered edges on top)
                                for draw_hits in [false, true] {
                                    for e in &edges_for_canvas {
                                        let is_hit = hovered_for_canvas
                                            .as_ref()
                                            .is_some_and(|hid| &e.from == hid || &e.to == hid);
                                        if is_hit != draw_hits {
                                            continue;
                                        }
                                        let is_dim = hovered_for_canvas.is_some() && !is_hit;
                                        let color = if is_hit {
                                            rush.accent
                                        } else if is_dim {
                                            rush.text_muted.opacity(0.25)
                                        } else {
                                            rush.text_muted.opacity(0.85)
                                        };
                                        let sw = match e.style {
                                            EdgeStyle::Thick => 2.2,
                                            _ => {
                                                if is_hit {
                                                    1.9
                                                } else {
                                                    1.4
                                                }
                                            }
                                        };
                                        let mut pb = PathBuilder::stroke(px(sw));
                                        if e.style == EdgeStyle::Dashed {
                                            pb = pb.dash_array(&[px(5.0), px(4.0)]);
                                        }
                                        let sx = ox + e.sx * zoom;
                                        let sy = oy + e.sy * zoom;
                                        let c1x = ox + e.c1x * zoom;
                                        let c1y = oy + e.c1y * zoom;
                                        let c2x = ox + e.c2x * zoom;
                                        let c2y = oy + e.c2y * zoom;
                                        let ex = ox + e.ex * zoom;
                                        let ey = oy + e.ey * zoom;
                                        pb.move_to(point(px(sx), px(sy)));
                                        pb.cubic_bezier_to(
                                            point(px(ex), px(ey)),
                                            point(px(c1x), px(c1y)),
                                            point(px(c2x), px(c2y)),
                                        );
                                        if let Ok(built) = pb.build() {
                                            window.paint_path(built, color);
                                        }
                                        if e.arrow {
                                            let (dx, dy) = eval_cubic_tangent(
                                                (sx, sy),
                                                (c1x, c1y),
                                                (c2x, c2y),
                                                (ex, ey),
                                            );
                                            paint_arrow_head(ex, ey, dx, dy, color, window);
                                        }
                                    }
                                }
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(group_overlays)
                    .children(edge_label_overlays)
                    .children(node_overlays)
                    .into_any_element()
            }
            DiagramLayout::Sequence {
                participants,
                rows,
                blocks,
                lifeline_top,
                lifeline_bottom,
                ..
            } => {
                let p_canvas = participants.clone();
                let r_canvas = rows.clone();
                let b_canvas = blocks.clone();

                let p_overlays: Vec<AnyElement> = participants
                    .into_iter()
                    .map(|p| {
                        div()
                            .absolute()
                            .left(px(p.x * zoom))
                            .top(px(p.y * zoom))
                            .w(px(p.w * zoom))
                            .h(px(p.h * zoom))
                            .flex()
                            .items_center()
                            .justify_center()
                            .px_2()
                            .rounded(RADIUS_MD)
                            .bg(rush.sunken)
                            .border_1()
                            .border_color(rush.border_strong)
                            .truncate()
                            .type_size(TYPE_MICRO)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rush.text)
                            .child(p.label)
                            .into_any_element()
                    })
                    .collect();

                let block_overlays: Vec<AnyElement> = blocks
                    .into_iter()
                    .flat_map(|b| {
                        let mut els = Vec::new();
                        els.push(
                            div()
                                .absolute()
                                .left(px(b.x * zoom + 8.0))
                                .top(px(b.y * zoom + 3.0))
                                .px_1p5()
                                .py_0p5()
                                .rounded(RADIUS_SM)
                                .bg(rush.accent_surface)
                                .type_size(TYPE_MICRO)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rush.accent_text)
                                .child(if b.label.is_empty() {
                                    b.kind
                                } else {
                                    format!("{} [{}]", b.kind, b.label)
                                })
                                .into_any_element(),
                        );
                        for (ey, elbl) in b.else_lines {
                            if !elbl.is_empty() {
                                els.push(
                                    div()
                                        .absolute()
                                        .left(px(b.x * zoom + 10.0))
                                        .top(px(ey * zoom + 2.0))
                                        .type_size(TYPE_MICRO)
                                        .text_color(rush.text_muted)
                                        .child(format!("[else: {elbl}]"))
                                        .into_any_element(),
                                );
                            }
                        }
                        els
                    })
                    .collect();

                let row_overlays: Vec<AnyElement> = rows
                    .into_iter()
                    .filter_map(|r| match r {
                        LaidOutSeqRow::Note { x, y, w, h, text } => Some(
                            div()
                                .absolute()
                                .left(px(x * zoom))
                                .top(px(y * zoom))
                                .w(px(w * zoom))
                                .h(px(h * zoom))
                                .flex()
                                .items_center()
                                .justify_center()
                                .px_2()
                                .rounded(RADIUS_SM)
                                .bg(rush.accent_surface)
                                .border_1()
                                .border_color(rush.accent.opacity(0.45))
                                .truncate()
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text)
                                .child(text)
                                .into_any_element(),
                        ),
                        LaidOutSeqRow::Msg {
                            from_x,
                            to_x,
                            y,
                            text,
                            self_call,
                            ..
                        } => {
                            if text.is_empty() {
                                return None;
                            }
                            let lw = (estimate_text_width(&text, 11.5) + 12.0).max(40.0);
                            let lx = if self_call {
                                from_x * zoom + 40.0 * zoom
                            } else {
                                (from_x + to_x) * 0.5 * zoom - lw * 0.5
                            };
                            let ly = if self_call {
                                y * zoom - 8.0
                            } else {
                                y * zoom - 20.0
                            };
                            Some(
                                div()
                                    .absolute()
                                    .left(px(lx))
                                    .top(px(ly))
                                    .px_1()
                                    .rounded(RADIUS_SM)
                                    .bg(rush.canvas)
                                    .type_size(TYPE_MICRO)
                                    .text_color(rush.text)
                                    .child(text)
                                    .into_any_element(),
                            )
                        }
                    })
                    .collect();

                div()
                    .relative()
                    .w(px(stage_w))
                    .h(px(stage_h))
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |_, bounds, window, _| {
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);

                                // Alt/opt blocks
                                for b in &b_canvas {
                                    let x = ox + b.x * zoom;
                                    let y = oy + b.y * zoom;
                                    let w = b.w * zoom;
                                    let h = b.h * zoom;
                                    let mut st = PathBuilder::stroke(px(1.0));
                                    st.move_to(point(px(x), px(y)));
                                    st.line_to(point(px(x + w), px(y)));
                                    st.line_to(point(px(x + w), px(y + h)));
                                    st.line_to(point(px(x), px(y + h)));
                                    st.close();
                                    if let Ok(built) = st.build() {
                                        window.paint_path(built, rush.border);
                                    }
                                    for (ey, _) in &b.else_lines {
                                        let mut div_line = PathBuilder::stroke(px(1.0))
                                            .dash_array(&[px(4.0), px(3.0)]);
                                        div_line.move_to(point(px(x), px(oy + *ey * zoom)));
                                        div_line.line_to(point(px(x + w), px(oy + *ey * zoom)));
                                        if let Ok(built) = div_line.build() {
                                            window.paint_path(built, rush.border);
                                        }
                                    }
                                }

                                // Lifelines
                                for p in &p_canvas {
                                    let mut line = PathBuilder::stroke(px(1.2))
                                        .dash_array(&[px(4.0), px(4.0)]);
                                    line.move_to(point(
                                        px(ox + p.cx * zoom),
                                        px(oy + lifeline_top * zoom),
                                    ));
                                    line.line_to(point(
                                        px(ox + p.cx * zoom),
                                        px(oy + lifeline_bottom * zoom),
                                    ));
                                    if let Ok(built) = line.build() {
                                        window.paint_path(built, rush.border_strong);
                                    }
                                }

                                // Sequence messages
                                for r in &r_canvas {
                                    if let LaidOutSeqRow::Msg {
                                        from_x,
                                        to_x,
                                        y,
                                        dashed,
                                        self_call,
                                        ..
                                    } = r
                                    {
                                        let mut pb = PathBuilder::stroke(px(1.4));
                                        if *dashed {
                                            pb = pb.dash_array(&[px(5.0), px(4.0)]);
                                        }
                                        let fx = ox + from_x * zoom;
                                        let tx = ox + to_x * zoom;
                                        let py = oy + y * zoom;
                                        if *self_call {
                                            pb.move_to(point(px(fx), px(py - 8.0)));
                                            pb.cubic_bezier_to(
                                                point(px(fx + 2.0), px(py + 12.0)),
                                                point(px(fx + 36.0), px(py - 8.0)),
                                                point(px(fx + 36.0), px(py + 12.0)),
                                            );
                                            if let Ok(built) = pb.build() {
                                                window.paint_path(built, rush.text);
                                            }
                                            paint_arrow_head(
                                                fx + 2.0,
                                                py + 12.0,
                                                -1.0,
                                                0.0,
                                                rush.text,
                                                window,
                                            );
                                        } else {
                                            let dir = if tx >= fx { 1.0 } else { -1.0 };
                                            pb.move_to(point(px(fx), px(py)));
                                            pb.line_to(point(px(tx - dir * 3.0), px(py)));
                                            if let Ok(built) = pb.build() {
                                                window.paint_path(built, rush.text);
                                            }
                                            paint_arrow_head(tx, py, dir, 0.0, rush.text, window);
                                        }
                                    }
                                }
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(block_overlays)
                    .children(p_overlays)
                    .children(row_overlays)
                    .into_any_element()
            }
            DiagramLayout::Timeline {
                title,
                axis_y,
                cards,
                ..
            } => {
                let c_canvas = cards.clone();
                let card_overlays: Vec<AnyElement> = cards
                    .into_iter()
                    .enumerate()
                    .map(|(idx, c)| {
                        let pal = tone_palette(c.tone, rush);
                        let on_act = self.on_action.clone();
                        let click_act = c.action.clone();
                        div()
                            .id(SharedString::from(format!("{}-tl-{idx}", self.id)))
                            .absolute()
                            .left(px(c.x * zoom))
                            .top(px(c.y * zoom))
                            .w(px(c.w * zoom))
                            .h(px(c.h * zoom))
                            .p_2p5()
                            .rounded(RADIUS_MD)
                            .bg(pal.fill)
                            .border_1()
                            .border_color(pal.border)
                            .when(click_act.is_some(), |d| d.cursor_pointer())
                            .when_some(click_act.zip(on_act), |d, (act, cb)| {
                                d.on_click(move |_, window, cx| cb(act.clone(), window, cx))
                            })
                            .child(
                                v_flex()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .type_size(TYPE_MICRO)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.fg)
                                            .child(c.step),
                                    )
                                    .child(
                                        div()
                                            .type_size(TYPE_MICRO)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rush.text)
                                            .child(c.title_lines.join("\n")),
                                    )
                                    .when(!c.detail_lines.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .type_size(TYPE_MICRO)
                                                .text_color(rush.text_muted)
                                                .child(c.detail_lines.join(" ")),
                                        )
                                    }),
                            )
                            .into_any_element()
                    })
                    .collect();

                div()
                    .relative()
                    .w(px(stage_w))
                    .h(px(stage_h))
                    .when_some(title, |d, t| {
                        d.child(
                            div()
                                .absolute()
                                .left(px(20.0 * zoom))
                                .top(px(10.0 * zoom))
                                .type_size(TYPE_SECONDARY)
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rush.text)
                                .child(t),
                        )
                    })
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |_, bounds, window, _| {
                                if c_canvas.is_empty() {
                                    return;
                                }
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);
                                let first_x = ox + c_canvas[0].cx * zoom;
                                let last_x = ox + c_canvas[c_canvas.len() - 1].cx * zoom;
                                let ay = oy + axis_y * zoom;

                                let mut axis = PathBuilder::stroke(px(2.0));
                                axis.move_to(point(px(first_x), px(ay)));
                                axis.line_to(point(px(last_x), px(ay)));
                                if let Ok(built) = axis.build() {
                                    window.paint_path(built, rush.border_strong);
                                }
                                for c in &c_canvas {
                                    let pal = tone_palette(c.tone, rush);
                                    let cx = ox + c.cx * zoom;
                                    let r = 5.5_f32;
                                    let mut dot = PathBuilder::fill();
                                    dot.move_to(point(px(cx - r), px(ay)));
                                    dot.curve_to(
                                        point(px(cx), px(ay - r)),
                                        point(px(cx - r), px(ay - r)),
                                    );
                                    dot.curve_to(
                                        point(px(cx + r), px(ay)),
                                        point(px(cx + r), px(ay - r)),
                                    );
                                    dot.curve_to(
                                        point(px(cx), px(ay + r)),
                                        point(px(cx + r), px(ay + r)),
                                    );
                                    dot.curve_to(
                                        point(px(cx - r), px(ay)),
                                        point(px(cx - r), px(ay + r)),
                                    );
                                    dot.close();
                                    if let Ok(built) = dot.build() {
                                        window.paint_path(built, pal.fg);
                                    }
                                }
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(card_overlays)
                    .into_any_element()
            }
        };

        let toolbar = h_flex()
            .w_full()
            .px_3()
            .py_1p5()
            .items_center()
            .justify_between()
            .gap_2()
            .bg(rush.sunken)
            .border_b_1()
            .border_color(rush.hair)
            .child(if !self.show_chrome && self.title.is_none() {
                div().into_any_element()
            } else {
                div()
                    .truncate()
                    .type_size(TYPE_MICRO)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rush.text_muted)
                    .child(kind_title)
                    .into_any_element()
            })
            .child(
                h_flex()
                    .items_center()
                    .gap_1()
                    .child(
                        action_icon(
                            SharedString::from(format!("{}-zoom-out", self.id)),
                            KitIcon::Minus,
                            "Zoom out",
                        )
                        .on_click(move |_, _, cx| {
                            zoom_out_state.update(cx, |z, cx| {
                                *z = (*z / 1.15).clamp(0.55, 2.0);
                                cx.notify();
                            });
                        }),
                    )
                    .child(
                        div()
                            .w(px(38.0))
                            .text_center()
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child(format!("{}%", (zoom * 100.0).round() as i32)),
                    )
                    .child(
                        action_icon(
                            SharedString::from(format!("{}-zoom-in", self.id)),
                            KitIcon::Plus,
                            "Zoom in",
                        )
                        .on_click(move |_, _, cx| {
                            zoom_in_state.update(cx, |z, cx| {
                                *z = (*z * 1.15).clamp(0.55, 2.0);
                                cx.notify();
                            });
                        }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("{}-zoom-reset", self.id)))
                            .px_1p5()
                            .py_0p5()
                            .rounded(RADIUS_SM)
                            .cursor_pointer()
                            .smooth()
                            .hover_bg(rush.fill)
                            .type_size(TYPE_MICRO)
                            .text_color(rush.text_muted)
                            .child("Reset")
                            .on_click(move |_, _, cx| {
                                zoom_reset_state.update(cx, |z, cx| {
                                    *z = 1.0;
                                    cx.notify();
                                });
                            }),
                    ),
            );

        let content = v_flex()
            .w_full()
            .when(self.show_chrome, |d| {
                d.rounded(RADIUS_LG)
                    .bg(rush.canvas)
                    .border_1()
                    .border_color(rush.border)
                    .overflow_hidden()
            })
            .child(toolbar)
            .child(
                div()
                    .relative()
                    .w_full()
                    .child(
                        div()
                            .id(SharedString::from(format!("{}-scroll", self.id)))
                            .w_full()
                            .bg(rush.canvas)
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .child(stage_body),
                    )
                    .when_some(hovered_detail, |d, detail| {
                        d.child(
                            div()
                                .absolute()
                                .bottom_2()
                                .left_3()
                                .max_w(px(360.0))
                                .px_2p5()
                                .py_1()
                                .rounded(RADIUS_SM)
                                .bg(rush.surface)
                                .border_1()
                                .border_color(rush.border)
                                .type_size(TYPE_MICRO)
                                .text_color(rush.text_muted)
                                .truncate()
                                .child(detail),
                        )
                    }),
            );

        content.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lays_out_flowchart_with_subgraph_cycle_labels_and_tones_without_nans() {
        let src = r#"
        flowchart LR
          subgraph Core [RushDino Core]
            A[User Input] -->|submit| B{Router}:::accent
            B -->|fast| C([Reply]):::success
            B -.->|tool| D[(SQLite)]:::attention
            D -->|retry| B
          end
        "#;
        let layout = build_layout(&DiagramInput::Mermaid(src.to_owned())).unwrap();
        let DiagramLayout::Flow {
            kind,
            width,
            height,
            groups,
            nodes,
            edges,
        } = layout
        else {
            panic!("expected Flow layout");
        };
        assert_eq!(kind, DiagramKind::Flowchart);
        assert!(width.is_finite() && width > 240.0);
        assert!(height.is_finite() && height > 100.0);
        assert_eq!(groups.len(), 1);
        assert_eq!(nodes.len(), 4);
        assert_eq!(edges.len(), 4);
        assert!(
            nodes
                .iter()
                .all(|n| n.x.is_finite() && n.y.is_finite() && n.x >= 0.0 && n.y >= 0.0)
        );
        assert!(edges.iter().all(|e| e.sx.is_finite() && e.ex.is_finite()));
    }

    #[test]
    fn lays_out_sequence_state_er_timeline_and_json_graphs() {
        let seq = r#"
        sequenceDiagram
          participant U as User
          participant A as Agent
          U->>A: Run audit
          alt cached
            A-->>U: Instant summary
          else fresh
            Note right of A: Query DB
            A->>A: Format
            A-->>U: Final widget
          end
        "#;
        let DiagramLayout::Sequence {
            participants,
            rows,
            blocks,
            ..
        } = build_layout(&DiagramInput::Mermaid(seq.to_owned())).unwrap()
        else {
            panic!("expected Sequence layout");
        };
        assert_eq!(participants.len(), 2);
        assert_eq!(rows.len(), 5);
        assert_eq!(blocks.len(), 1);

        let state = "stateDiagram-v2\n[*] --> Idle\nIdle --> Running : start\nRunning --> [*]";
        assert_eq!(
            build_layout(&DiagramInput::Mermaid(state.to_owned()))
                .unwrap()
                .kind(),
            DiagramKind::State
        );

        let er = "erDiagram\nBOT ||--o{ MESSAGE : sends\nBOT {\n  text id PK\n  text slug\n}";
        assert_eq!(
            build_layout(&DiagramInput::Mermaid(er.to_owned()))
                .unwrap()
                .kind(),
            DiagramKind::Er
        );

        let tl = "timeline\ntitle Launch\nQ1 : Design : Audit prompts\nQ2 : Ship : Native GPUI";
        assert_eq!(
            build_layout(&DiagramInput::Mermaid(tl.to_owned()))
                .unwrap()
                .kind(),
            DiagramKind::Timeline
        );

        let json_graph = json!({
            "type": "flowchart",
            "direction": "TD",
            "groups": [{ "id": "g1", "title": "Edge", "nodes": ["gw"] }],
            "nodes": [
                { "id": "gw", "label": "API Gateway", "subtitle": "TLS", "tone": "accent" },
                { "id": "wk", "label": "Worker", "detail": "Async queue", "action": "Inspect Worker" }
            ],
            "edges": [{ "from": "gw", "to": "wk", "label": "dispatch" }]
        });
        let DiagramLayout::Flow { nodes, edges, .. } =
            build_layout(&DiagramInput::Json(json_graph)).unwrap()
        else {
            panic!("expected JSON Flow layout");
        };
        assert_eq!(nodes.len(), 2);
        assert_eq!(edges.len(), 1);
        assert_eq!(nodes[1].action.as_deref(), Some("Inspect Worker"));
    }

    #[test]
    fn infers_titles_and_reports_clean_error_on_invalid_syntax() {
        assert_eq!(infer_diagram_title("flowchart TD\nA-->B"), "Flowchart");
        assert_eq!(
            infer_diagram_title("sequenceDiagram\nU->>A: hi"),
            "Sequence diagram"
        );
        assert_eq!(
            infer_diagram_title("stateDiagram-v2\n[*]-->S"),
            "State diagram"
        );
        assert_eq!(
            infer_diagram_title("erDiagram\nA ||--o{ B : rel"),
            "ER diagram"
        );
        assert_eq!(infer_diagram_title("timeline\nQ1 : Build"), "Timeline");
        assert!(build_layout(&DiagramInput::Mermaid("not a diagram".to_owned())).is_err());
    }
}
