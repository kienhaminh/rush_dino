//! Virtual Native Tree IR rendered by platform-native UI backends (GPUI).

use serde::{Deserialize, Serialize};

/// Semantic tone mapped onto the host design system (`RushTheme`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiTone {
    #[default]
    Neutral,
    Accent,
    Success,
    Attention,
    Danger,
    Muted,
}

impl UiTone {
    pub(crate) fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "accent" | "info" | "primary" => Self::Accent,
            "success" | "ok" | "done" | "green" | "up" => Self::Success,
            "attention" | "warning" | "warn" | "amber" => Self::Attention,
            "danger" | "error" | "critical" | "red" | "down" => Self::Danger,
            "muted" | "subtle" | "pending" => Self::Muted,
            _ => Self::Neutral,
        }
    }
}

/// Visual prominence of a button control.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonStyle {
    Primary,
    #[default]
    Secondary,
    Ghost,
}

impl ButtonStyle {
    pub(crate) fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "primary" => Self::Primary,
            "ghost" => Self::Ghost,
            _ => Self::Secondary,
        }
    }
}

/// Supported native chart families.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    #[default]
    Bar,
    Hbar,
    Line,
    Area,
    Donut,
}

impl ChartKind {
    pub(crate) fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hbar" | "horizontal_bar" => Self::Hbar,
            "line" => Self::Line,
            "area" => Self::Area,
            "donut" | "pie" => Self::Donut,
            _ => Self::Bar,
        }
    }
}

/// One series plotted inside a [`UiNode::Chart`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChartSeries {
    pub name: String,
    pub values: Vec<f64>,
    pub tone: Option<UiTone>,
}

/// One tab pane inside [`UiNode::Tabs`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TabItem {
    pub label: String,
    pub children: Vec<UiNode>,
}

/// Host-side action emitted by a sandboxed event handler (`send`, `copy`, `open`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiAction {
    /// Post a follow-up user message to the active chat.
    Send(String),
    /// Copy plain text to the system clipboard.
    Copy(String),
    /// Open an `https://` URL or `rushdino://space/...` file link.
    Open(String),
}

/// Virtual Native Tree node ready for GPUI rendering.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiNode {
    Stack {
        gap: Option<f32>,
        children: Vec<UiNode>,
    },
    Row {
        gap: Option<f32>,
        children: Vec<UiNode>,
    },
    Grid {
        columns: usize,
        gap: Option<f32>,
        children: Vec<UiNode>,
    },
    Card {
        title: Option<String>,
        subtitle: Option<String>,
        tone: UiTone,
        children: Vec<UiNode>,
    },
    Divider,
    Heading {
        text: String,
        level: u8,
    },
    Text {
        text: String,
        muted: bool,
        mono: bool,
    },
    Metric {
        label: String,
        value: String,
        delta: Option<String>,
        tone: UiTone,
    },
    Badge {
        label: String,
        tone: UiTone,
    },
    Callout {
        title: Option<String>,
        text: String,
        tone: UiTone,
    },
    Progress {
        label: Option<String>,
        value: f64,
        max: f64,
        tone: UiTone,
    },
    Tabs {
        active: usize,
        on_change: Option<usize>,
        items: Vec<TabItem>,
    },
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<String>>,
    },
    Chart {
        kind: ChartKind,
        title: Option<String>,
        labels: Vec<String>,
        series: Vec<ChartSeries>,
        prefix: Option<String>,
        unit: Option<String>,
    },
    Button {
        label: String,
        style: ButtonStyle,
        disabled: bool,
        on_click: Option<usize>,
    },
    Slider {
        label: Option<String>,
        value: f64,
        min: f64,
        max: f64,
        step: Option<f64>,
        prefix: Option<String>,
        unit: Option<String>,
        on_change: Option<usize>,
    },
    Toggle {
        label: String,
        description: Option<String>,
        checked: bool,
        on_change: Option<usize>,
    },
    Segmented {
        label: Option<String>,
        options: Vec<String>,
        value: String,
        on_change: Option<usize>,
    },
    Input {
        label: Option<String>,
        placeholder: Option<String>,
        value: String,
        on_change: Option<usize>,
    },
}

/// Output of one pure-Rust render pass.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UiRender {
    pub nodes: Vec<UiNode>,
    pub issues: Vec<String>,
}

/// Result of dispatching one interactive control event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiOutcome {
    pub actions: Vec<UiAction>,
    pub changed: bool,
    pub error: Option<String>,
}
