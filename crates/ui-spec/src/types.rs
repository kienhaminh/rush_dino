//! The widget node schema. Every field reads through a helper in `lenient`, so a bad value
//! costs that value and not its node; [`crate::parse`] then keeps a bad node from costing
//! the widget.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::lenient as l;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StateVal {
    Bool(bool),
    Number(f64),
    String(String),
}

impl StateVal {
    pub fn as_f64(&self) -> f64 {
        match self {
            Self::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Self::Number(n) => *n,
            Self::String(s) => s.trim().parse::<f64>().unwrap_or(0.0),
        }
    }

    pub fn as_bool(&self) -> bool {
        match self {
            Self::Bool(b) => *b,
            Self::Number(n) => n.abs() > f64::EPSILON,
            Self::String(s) => {
                matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
            }
        }
    }

    pub fn display_string(&self) -> String {
        match self {
            Self::Bool(b) => b.to_string(),
            Self::Number(n) => {
                if (n - n.round()).abs() < 1e-6 {
                    format!("{}", n.round() as i64)
                } else {
                    let s = format!("{n:.2}");
                    s.trim_end_matches('0').trim_end_matches('.').to_owned()
                }
            }
            Self::String(s) => s.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiTone {
    #[default]
    Neutral,
    #[serde(alias = "info", alias = "primary")]
    Accent,
    #[serde(alias = "ok", alias = "done", alias = "green")]
    Success,
    #[serde(alias = "warning", alias = "warn", alias = "amber")]
    Attention,
    #[serde(alias = "error", alias = "critical", alias = "red")]
    Danger,
    #[serde(alias = "subtle", alias = "pending")]
    Muted,
}

impl UiTone {
    /// The tone a name stands for, its common aliases (`warning`, `error`, `info`…) included,
    /// in any case.
    pub fn from_name(name: &str) -> Option<Self> {
        serde_json::from_value(Value::String(name.trim().to_ascii_lowercase())).ok()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextStyle {
    Kicker,
    Title,
    #[default]
    Body,
    Muted,
    Mono,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeltaTone {
    Up,
    Down,
    #[default]
    Flat,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ButtonStyle {
    Primary,
    #[default]
    Secondary,
    Ghost,
}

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

/// What a button does when pressed. Plain text is a message sent as the user's own; a
/// mapping with one of `send`, `copy` or `open` names the action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiAction {
    /// Sends the text as the user's next message.
    Send(String),
    /// Copies the text.
    Copy(String),
    /// Opens a web page (`https://…`) or a Space file (`rushdino://space/…`).
    Open(String),
}

impl UiAction {
    pub fn text(&self) -> &str {
        match self {
            Self::Send(text) | Self::Copy(text) | Self::Open(text) => text,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Send(_) => "send",
            Self::Copy(_) => "copy",
            Self::Open(_) => "open",
        }
    }

    /// The same action with new text, for an action whose `{{expr}}` templates were filled in.
    pub fn with_text(&self, text: String) -> Self {
        match self {
            Self::Send(_) => Self::Send(text),
            Self::Copy(_) => Self::Copy(text),
            Self::Open(_) => Self::Open(text),
        }
    }
}

/// Child nodes are filled in by [`crate::parse`], never read here.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabItemSpec {
    #[serde(deserialize_with = "l::text")]
    pub label: String,
    #[serde(skip_deserializing)]
    pub children: Vec<UiNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccordionItemSpec {
    #[serde(deserialize_with = "l::text")]
    pub title: String,
    #[serde(default, deserialize_with = "l::flag")]
    pub open: bool,
    #[serde(skip_deserializing)]
    pub children: Vec<UiNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartSeriesSpec {
    #[serde(default, deserialize_with = "l::text_or_empty")]
    pub name: String,
    #[serde(default, deserialize_with = "l::numbers")]
    pub values: Vec<f64>,
    #[serde(default, deserialize_with = "l::texts_or_empty")]
    pub exprs: Vec<String>,
    /// With a chart `file`: the column whose numbers this series draws.
    #[serde(default, deserialize_with = "l::opt_text")]
    pub column: Option<String>,
    #[serde(default, deserialize_with = "l::opt_choice")]
    pub tone: Option<UiTone>,
}

/// One widget node, tagged by `type`. `children` (and the children of tabs and accordion
/// items) are filled in by [`crate::parse`], never read here.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiNode {
    Stack {
        #[serde(default, deserialize_with = "l::opt_f32")]
        gap: Option<f32>,
        #[serde(skip_deserializing)]
        children: Vec<UiNode>,
    },
    Row {
        #[serde(default, deserialize_with = "l::opt_f32")]
        gap: Option<f32>,
        #[serde(skip_deserializing)]
        children: Vec<UiNode>,
    },
    Grid {
        #[serde(default, deserialize_with = "l::opt_usize")]
        columns: Option<usize>,
        #[serde(default, deserialize_with = "l::opt_f32")]
        gap: Option<f32>,
        #[serde(skip_deserializing)]
        children: Vec<UiNode>,
    },
    Card {
        #[serde(default, deserialize_with = "l::opt_text")]
        title: Option<String>,
        #[serde(default, deserialize_with = "l::opt_text")]
        subtitle: Option<String>,
        #[serde(default, deserialize_with = "l::choice")]
        tone: UiTone,
        #[serde(skip_deserializing)]
        children: Vec<UiNode>,
    },
    Callout {
        #[serde(default, deserialize_with = "l::opt_text")]
        title: Option<String>,
        #[serde(deserialize_with = "l::text")]
        text: String,
        #[serde(default, deserialize_with = "l::choice")]
        tone: UiTone,
    },
    Divider,
    Text {
        #[serde(deserialize_with = "l::text")]
        text: String,
        #[serde(default, deserialize_with = "l::choice")]
        style: TextStyle,
    },
    Kpi {
        #[serde(deserialize_with = "l::text")]
        label: String,
        #[serde(default, deserialize_with = "l::opt_f64")]
        value: Option<f64>,
        #[serde(default, deserialize_with = "l::opt_text")]
        expr: Option<String>,
        #[serde(default, deserialize_with = "l::opt_text")]
        format: Option<String>,
        #[serde(default, deserialize_with = "l::opt_text")]
        prefix: Option<String>,
        #[serde(default, deserialize_with = "l::opt_text")]
        unit: Option<String>,
        #[serde(default, deserialize_with = "l::opt_text")]
        delta: Option<String>,
        #[serde(default, deserialize_with = "l::choice")]
        delta_tone: DeltaTone,
    },
    Badge {
        #[serde(deserialize_with = "l::text")]
        label: String,
        #[serde(default, deserialize_with = "l::choice")]
        tone: UiTone,
    },
    Progress {
        #[serde(default, deserialize_with = "l::opt_text")]
        label: Option<String>,
        #[serde(default, deserialize_with = "l::opt_f64")]
        value: Option<f64>,
        #[serde(default, deserialize_with = "l::opt_text")]
        expr: Option<String>,
        #[serde(default, deserialize_with = "l::opt_f64")]
        max: Option<f64>,
        #[serde(default, deserialize_with = "l::choice")]
        tone: UiTone,
    },
    Tabs {
        #[serde(default, deserialize_with = "l::opt_usize")]
        active: Option<usize>,
        tabs: Vec<TabItemSpec>,
    },
    Segmented {
        #[serde(deserialize_with = "l::text")]
        state_key: String,
        #[serde(default, deserialize_with = "l::opt_text")]
        label: Option<String>,
        #[serde(deserialize_with = "l::texts")]
        options: Vec<String>,
    },
    Slider {
        #[serde(deserialize_with = "l::text")]
        state_key: String,
        #[serde(default, deserialize_with = "l::opt_text")]
        label: Option<String>,
        #[serde(deserialize_with = "l::number")]
        min: f64,
        #[serde(deserialize_with = "l::number")]
        max: f64,
        #[serde(default, deserialize_with = "l::opt_f64")]
        step: Option<f64>,
        #[serde(default, deserialize_with = "l::opt_text")]
        prefix: Option<String>,
        #[serde(default, deserialize_with = "l::opt_text")]
        unit: Option<String>,
    },
    Toggle {
        #[serde(deserialize_with = "l::text")]
        state_key: String,
        #[serde(deserialize_with = "l::text")]
        label: String,
        #[serde(default, deserialize_with = "l::opt_text")]
        description: Option<String>,
    },
    Accordion {
        items: Vec<AccordionItemSpec>,
    },
    Table {
        /// The header; with a `file`, the file's columns to show, in this order.
        #[serde(default, deserialize_with = "l::texts_or_empty")]
        columns: Vec<String>,
        #[serde(default, deserialize_with = "l::rows")]
        rows: Vec<Vec<Value>>,
        /// A `.csv` or `.json` file in a Space whose rows the table shows.
        #[serde(default, deserialize_with = "l::opt_text")]
        file: Option<String>,
        #[serde(default, deserialize_with = "l::flag")]
        searchable: bool,
        #[serde(default, deserialize_with = "l::flag")]
        sortable: bool,
    },
    Button {
        #[serde(deserialize_with = "l::text")]
        label: String,
        #[serde(deserialize_with = "l::action")]
        action: UiAction,
        #[serde(default, deserialize_with = "l::choice")]
        style: ButtonStyle,
    },
    Chart {
        #[serde(default, deserialize_with = "l::choice")]
        kind: ChartKind,
        #[serde(default, deserialize_with = "l::opt_text")]
        title: Option<String>,
        #[serde(default, deserialize_with = "l::texts_or_empty")]
        labels: Vec<String>,
        #[serde(default)]
        series: Vec<ChartSeriesSpec>,
        /// A `.csv` or `.json` file in a Space whose columns the chart draws.
        #[serde(default, deserialize_with = "l::opt_text")]
        file: Option<String>,
        /// With a `file`: the column that labels the points; the first column when left out.
        #[serde(default, deserialize_with = "l::opt_text")]
        x: Option<String>,
        #[serde(default, deserialize_with = "l::opt_text")]
        prefix: Option<String>,
        #[serde(default, deserialize_with = "l::opt_text")]
        unit: Option<String>,
        #[serde(default, deserialize_with = "l::opt_f32")]
        height: Option<f32>,
    },
    Diagram {
        #[serde(default, deserialize_with = "l::opt_text")]
        title: Option<String>,
        #[serde(default, deserialize_with = "l::opt_text")]
        source: Option<String>,
        #[serde(default)]
        graph: Option<Value>,
    },
    /// A node that could not be read. Only [`crate::parse`] makes one; a spec cannot name it.
    #[serde(skip_deserializing)]
    Unavailable,
}

impl UiNode {
    /// The `type` a spec names this node by.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Stack { .. } => "stack",
            Self::Row { .. } => "row",
            Self::Grid { .. } => "grid",
            Self::Card { .. } => "card",
            Self::Callout { .. } => "callout",
            Self::Divider => "divider",
            Self::Text { .. } => "text",
            Self::Kpi { .. } => "kpi",
            Self::Badge { .. } => "badge",
            Self::Progress { .. } => "progress",
            Self::Tabs { .. } => "tabs",
            Self::Segmented { .. } => "segmented",
            Self::Slider { .. } => "slider",
            Self::Toggle { .. } => "toggle",
            Self::Accordion { .. } => "accordion",
            Self::Table { .. } => "table",
            Self::Button { .. } => "button",
            Self::Chart { .. } => "chart",
            Self::Diagram { .. } => "diagram",
            Self::Unavailable => "unavailable",
        }
    }
}

/// A whole widget. The node lists are filled in by [`crate::parse`], never read here.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UiSpec {
    #[serde(default, deserialize_with = "l::opt_text")]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "l::opt_text")]
    pub summary: Option<String>,
    #[serde(default, deserialize_with = "l::state")]
    pub state: BTreeMap<String, StateVal>,
    #[serde(skip_deserializing)]
    pub body: Option<UiNode>,
    #[serde(skip_deserializing)]
    pub blocks: Vec<UiNode>,
    #[serde(skip_deserializing)]
    pub children: Vec<UiNode>,
}

impl UiSpec {
    pub fn root_nodes(&self) -> Vec<UiNode> {
        if let Some(body) = &self.body {
            vec![body.clone()]
        } else if !self.blocks.is_empty() {
            self.blocks.clone()
        } else {
            self.children.clone()
        }
    }
}
