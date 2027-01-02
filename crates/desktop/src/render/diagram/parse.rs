use std::collections::{BTreeMap, HashMap};

use rushdino_jsx::UiTone;
use serde::Deserialize;
use serde_json::Value;

use super::types::{
    EdgeStyle, FlowDirection, FlowEdge, FlowGroup, FlowNode, NodeShape, ParsedDiagram, SeqBlock,
    SeqEvent, SeqParticipant, TimelineItem, parse_tone_name,
};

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

/// A name as Mermaid writes it: one word, in any language.
fn is_valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '.' | '-')
                || (!c.is_ascii() && !c.is_whitespace())
        })
}

/// What a bot may call a step at either end of an arrow. Mermaid wants one word there, but bots
/// also write whole phrases, and a step left out changes what the diagram says. Only what
/// belongs to a shape or to an arrow we do not read is no name.
fn is_step_name(name: &str) -> bool {
    is_valid_id(name)
        || (!name.is_empty()
            && !name.contains(['[', ']', '(', ')', '{', '}', '<', '>', '|', '"'])
            && !name.contains("--")
            && !name.contains("=="))
}

#[derive(Debug)]
struct NodeToken {
    id: String,
    label: Option<String>,
    shape: Option<NodeShape>,
    tone: Option<UiTone>,
}

/// Reads a node, whose name `is_name` accepts, with its shape, label and tone.
fn parse_node_token(raw: &str, is_name: fn(&str) -> bool) -> Option<NodeToken> {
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
            if is_name(id) {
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

    let name = unquote(rest);
    if is_name(&name) {
        return Some(NodeToken {
            id: name,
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

fn parse_mermaid_flowchart(lines: &[String]) -> ParsedDiagram {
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
                    .filter_map(|raw| parse_node_token(raw, is_step_name))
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
                    .filter_map(|raw| parse_node_token(raw, is_step_name))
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

        if let Some(tok) = parse_node_token(stmt, is_valid_id) {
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
                n.subtitle = Some(parts[1..].join(", "));
            } else if let Some(first_part) = parts.first() {
                n.label = first_part.clone();
            }
            n
        })
        .collect();

    ParsedDiagram::Flow {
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
    parse_mermaid_flowchart(&flow_lines)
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
        if let Some(open) = stmt.strip_suffix('{').map(unquote)
            && is_step_name(&open)
        {
            ensure_er_entity(&open, &mut entities, &mut order);
            current = Some(open);
            continue;
        }
        // Relationship like `BOT ||--o{ MESSAGE : sends`
        let (rel_part, lbl) = if let Some(colon) = stmt.find(':') {
            (stmt[..colon].trim(), Some(unquote(&stmt[colon + 1..])))
        } else {
            (stmt.as_str(), None)
        };
        // Quoted names may hold spaces, so the ends are what surrounds the connector.
        let connector = rel_part
            .split_whitespace()
            .find(|word| word.contains("--") || word.contains(".."));
        if let Some(connector) = connector
            && let Some((from, to)) = rel_part.split_once(connector)
            && let (from, to) = (unquote(from), unquote(to))
            && !from.is_empty()
            && !to.is_empty()
        {
            ensure_er_entity(&from, &mut entities, &mut order);
            ensure_er_entity(&to, &mut entities, &mut order);
            edges.push(FlowEdge {
                from,
                to,
                label: lbl.filter(|s| !s.is_empty()),
                style: if connector.contains("..") {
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
                parts[2..].join(", ")
            } else {
                section.clone()
            };
            items.push(TimelineItem {
                step,
                title: item_title,
                detail,
                tone: UiTone::Accent,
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
                direction,
                groups,
                nodes,
                edges,
            })
        }
    }
}

pub(super) fn parse_diagram(raw: &str) -> Result<ParsedDiagram, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Diagram source is empty.".to_owned());
    }
    if trimmed.starts_with('{') {
        let val: Value =
            serde_json::from_str(trimmed).map_err(|e| format!("Invalid diagram JSON: {e}"))?;
        return parse_json_diagram(&val);
    }
    let lines = split_statements(trimmed);
    if lines.is_empty() {
        return Err("No diagram statements found.".to_owned());
    }
    let head = lines[0].to_ascii_lowercase();
    if head.starts_with("flowchart") || head.starts_with("graph") {
        Ok(parse_mermaid_flowchart(&lines))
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
        Ok(parse_mermaid_flowchart(&prefixed))
    } else {
        Err(format!("Unsupported diagram header: \"{}\"", lines[0]))
    }
}
