use gpui::Hsla;
use rushdino_jsx::UiTone;

use crate::theme::RushTheme;

#[derive(Debug, Clone, Copy)]
pub(super) struct TonePalette {
    pub(super) fill: Hsla,
    pub(super) fg: Hsla,
}

pub(super) fn tone_palette(tone: UiTone, rush: RushTheme) -> TonePalette {
    let (fill, fg) = match tone {
        UiTone::Neutral => (rush.fill, rush.text),
        UiTone::Accent => (rush.accent_surface, rush.accent_text),
        UiTone::Success => (rush.success_surface, rush.success),
        UiTone::Attention => (rush.attention_surface, rush.attention),
        UiTone::Danger => (rush.danger_surface, rush.danger),
        UiTone::Muted => (rush.item, rush.text_muted),
    };
    TonePalette { fill, fg }
}

pub(super) fn parse_tone_name(name: Option<&str>) -> UiTone {
    match name.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("accent" | "info" | "primary") => UiTone::Accent,
        Some("success" | "ok" | "done" | "green") => UiTone::Success,
        Some("attention" | "warning" | "warn" | "amber") => UiTone::Attention,
        Some("danger" | "error" | "critical" | "red") => UiTone::Danger,
        Some("muted" | "subtle" | "pending") => UiTone::Muted,
        _ => UiTone::Neutral,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FlowDirection {
    Lr,
    Rl,
    Td,
    Bt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NodeShape {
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
pub(super) enum EdgeStyle {
    Solid,
    Dashed,
    Thick,
}

#[derive(Debug, Clone)]
pub(super) struct FlowNode {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) subtitle: Option<String>,
    pub(super) attrs: Vec<String>,
    pub(super) detail: Option<String>,
    pub(super) shape: NodeShape,
    pub(super) tone: UiTone,
    pub(super) group_id: Option<String>,
}

#[derive(Debug, Clone)]
pub(super) struct FlowEdge {
    pub(super) from: String,
    pub(super) to: String,
    pub(super) label: Option<String>,
    pub(super) style: EdgeStyle,
    pub(super) arrow: bool,
}

#[derive(Debug, Clone)]
pub(super) struct FlowGroup {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) tone: UiTone,
    pub(super) nodes: Vec<String>,
}

#[derive(Debug, Clone)]
pub(super) struct SeqParticipant {
    pub(super) id: String,
    pub(super) label: String,
}

#[derive(Debug, Clone)]
pub(super) enum SeqEvent {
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
pub(super) struct SeqBlock {
    pub(super) kind: String,
    pub(super) label: String,
    pub(super) start_row: usize,
    pub(super) else_rows: Vec<(usize, String)>,
    pub(super) end_row: usize,
}

#[derive(Debug, Clone)]
pub(super) struct TimelineItem {
    pub(super) step: String,
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) tone: UiTone,
}

#[derive(Debug, Clone)]
pub(super) enum ParsedDiagram {
    Flow {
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
pub(super) struct LaidOutFlowNode {
    pub(super) id: String,
    pub(super) lines: Vec<String>,
    pub(super) sub_lines: Vec<String>,
    pub(super) attrs: Vec<String>,
    pub(super) detail: Option<String>,
    pub(super) shape: NodeShape,
    pub(super) tone: UiTone,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

#[derive(Debug, Clone)]
pub(super) struct LaidOutFlowGroup {
    pub(super) title: String,
    pub(super) tone: UiTone,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

#[derive(Debug, Clone)]
pub(super) struct LaidOutFlowEdge {
    pub(super) from: String,
    pub(super) to: String,
    pub(super) label: Option<String>,
    pub(super) style: EdgeStyle,
    pub(super) arrow: bool,
    pub(super) sx: f32,
    pub(super) sy: f32,
    pub(super) c1x: f32,
    pub(super) c1y: f32,
    pub(super) c2x: f32,
    pub(super) c2y: f32,
    pub(super) ex: f32,
    pub(super) ey: f32,
    pub(super) label_x: f32,
    pub(super) label_y: f32,
}

#[derive(Debug, Clone)]
pub(super) struct LaidOutSeqParticipant {
    pub(super) label: String,
    pub(super) cx: f32,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

#[derive(Debug, Clone)]
pub(super) enum LaidOutSeqRow {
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
pub(super) struct LaidOutSeqBlock {
    pub(super) kind: String,
    pub(super) label: String,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) else_lines: Vec<(f32, String)>,
}

#[derive(Debug, Clone)]
pub(super) struct LaidOutTimelineCard {
    pub(super) step: String,
    pub(super) title_lines: Vec<String>,
    pub(super) detail_lines: Vec<String>,
    pub(super) tone: UiTone,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) cx: f32,
}

#[derive(Debug, Clone)]
pub(super) enum DiagramLayout {
    Flow {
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
    pub(super) fn dimensions(&self) -> (f32, f32) {
        match self {
            Self::Flow { width, height, .. }
            | Self::Sequence { width, height, .. }
            | Self::Timeline { width, height, .. } => (*width, *height),
        }
    }
}

pub(super) fn estimate_text_width(text: &str, font_size: f32) -> f32 {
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

/// The tag an arrow's label sits in.
/// Room around a drawing: nearly none at its sides, where it starts on the prose's edge.
pub(super) const STAGE_SIDE: f32 = 2.0;
pub(super) const STAGE_TOP: f32 = 10.0;
/// How far right of its participant a call to itself is named.
pub(super) const SELF_CALL_REACH: f32 = 40.0;
/// How far a sequence's block reaches past the participants in it.
pub(super) const BLOCK_REACH: f32 = 14.0;

pub(super) fn edge_label_width(label: &str) -> f32 {
    (estimate_text_width(label, 11.0) + 14.0).max(30.0)
}

pub(super) fn wrap_lines(raw: &str, max_chars: usize) -> Vec<String> {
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
