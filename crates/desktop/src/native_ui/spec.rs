use std::collections::BTreeMap;

use gpui::Hsla;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::theme::RushTheme;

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
    Accent,
    Success,
    Attention,
    Danger,
    Muted,
}

#[derive(Debug, Clone, Copy)]
pub struct TonePalette {
    pub fill: Hsla,
    pub border: Hsla,
    pub fg: Hsla,
}

pub fn tone_palette(tone: UiTone, rush: RushTheme) -> TonePalette {
    match tone {
        UiTone::Neutral => TonePalette {
            fill: rush.canvas,
            border: rush.border,
            fg: rush.text,
        },
        UiTone::Accent => TonePalette {
            fill: rush.accent_surface,
            border: rush.accent.opacity(0.45),
            fg: rush.accent_text,
        },
        UiTone::Success => TonePalette {
            fill: rush.success_surface,
            border: rush.success.opacity(0.45),
            fg: rush.success_fill,
        },
        UiTone::Attention => TonePalette {
            fill: rush.attention_surface,
            border: rush.attention.opacity(0.45),
            fg: rush.attention_fill,
        },
        UiTone::Danger => TonePalette {
            fill: rush.danger_surface,
            border: rush.danger.opacity(0.45),
            fg: rush.danger,
        },
        UiTone::Muted => TonePalette {
            fill: rush.sunken,
            border: rush.border,
            fg: rush.text_muted,
        },
    }
}

pub fn parse_tone_name(name: Option<&str>) -> UiTone {
    match name.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("accent" | "info" | "primary") => UiTone::Accent,
        Some("success" | "ok" | "done" | "green") => UiTone::Success,
        Some("attention" | "warning" | "warn" | "amber") => UiTone::Attention,
        Some("danger" | "error" | "critical" | "red") => UiTone::Danger,
        Some("muted" | "subtle" | "pending") => UiTone::Muted,
        _ => UiTone::Neutral,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TabItemSpec {
    pub label: String,
    #[serde(default)]
    pub children: Vec<UiNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccordionItemSpec {
    pub title: String,
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub children: Vec<UiNode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChartSeriesSpec {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub values: Vec<f64>,
    #[serde(default)]
    pub exprs: Vec<String>,
    #[serde(default)]
    pub tone: Option<UiTone>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiNode {
    Stack {
        #[serde(default)]
        gap: Option<f32>,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    Row {
        #[serde(default)]
        gap: Option<f32>,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    Grid {
        #[serde(default)]
        columns: Option<usize>,
        #[serde(default)]
        gap: Option<f32>,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    Card {
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        subtitle: Option<String>,
        #[serde(default)]
        tone: UiTone,
        #[serde(default)]
        children: Vec<UiNode>,
    },
    Callout {
        #[serde(default)]
        title: Option<String>,
        text: String,
        #[serde(default)]
        tone: UiTone,
    },
    Divider,
    Text {
        text: String,
        #[serde(default)]
        style: TextStyle,
    },
    Kpi {
        label: String,
        #[serde(default)]
        value: Option<f64>,
        #[serde(default)]
        expr: Option<String>,
        #[serde(default)]
        format: Option<String>,
        #[serde(default)]
        prefix: Option<String>,
        #[serde(default)]
        unit: Option<String>,
        #[serde(default)]
        delta: Option<String>,
        #[serde(default)]
        delta_tone: DeltaTone,
    },
    Badge {
        label: String,
        #[serde(default)]
        tone: UiTone,
    },
    Progress {
        #[serde(default)]
        label: Option<String>,
        #[serde(default)]
        value: Option<f64>,
        #[serde(default)]
        expr: Option<String>,
        #[serde(default)]
        max: Option<f64>,
        #[serde(default)]
        tone: UiTone,
    },
    Tabs {
        #[serde(default)]
        active: Option<usize>,
        tabs: Vec<TabItemSpec>,
    },
    Segmented {
        state_key: String,
        #[serde(default)]
        label: Option<String>,
        options: Vec<String>,
    },
    Slider {
        state_key: String,
        #[serde(default)]
        label: Option<String>,
        min: f64,
        max: f64,
        #[serde(default)]
        step: Option<f64>,
        #[serde(default)]
        prefix: Option<String>,
        #[serde(default)]
        unit: Option<String>,
    },
    Toggle {
        state_key: String,
        label: String,
        #[serde(default)]
        description: Option<String>,
    },
    Accordion {
        items: Vec<AccordionItemSpec>,
    },
    Table {
        columns: Vec<String>,
        rows: Vec<Vec<Value>>,
        #[serde(default)]
        searchable: bool,
        #[serde(default)]
        sortable: bool,
    },
    Button {
        label: String,
        action: String,
        #[serde(default)]
        style: ButtonStyle,
    },
    Chart {
        #[serde(default)]
        kind: ChartKind,
        #[serde(default)]
        title: Option<String>,
        labels: Vec<String>,
        series: Vec<ChartSeriesSpec>,
        #[serde(default)]
        prefix: Option<String>,
        #[serde(default)]
        unit: Option<String>,
        #[serde(default)]
        height: Option<f32>,
    },
    Diagram {
        #[serde(default)]
        title: Option<String>,
        #[serde(default)]
        source: Option<String>,
        #[serde(default)]
        graph: Option<Value>,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UiSpec {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub state: BTreeMap<String, StateVal>,
    #[serde(default)]
    pub body: Option<UiNode>,
    #[serde(default)]
    pub blocks: Vec<UiNode>,
    #[serde(default)]
    pub children: Vec<UiNode>,
}

impl UiSpec {
    pub fn from_value(value: &Value) -> Result<Self, serde_json::Error> {
        let mut normalized = value.clone();
        if let Some(obj) = normalized.as_object_mut()
            && let Some(Value::Array(arr)) = obj.get("body").cloned()
        {
            obj.remove("body");
            if !obj.contains_key("blocks") {
                obj.insert("blocks".to_owned(), Value::Array(arr));
            } else if !obj.contains_key("children") {
                obj.insert("children".to_owned(), Value::Array(arr));
            }
        }
        serde_json::from_value(normalized)
    }

    pub fn from_yaml_str(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("Empty UI specification".to_owned());
        }
        let value: Value =
            serde_yaml::from_str(trimmed).map_err(|err| format!("Invalid YAML UI spec: {err}"))?;
        if !value.is_object() {
            return Err("UI spec must be a YAML mapping".to_owned());
        }
        Self::from_value(&value).map_err(|err| format!("Invalid UI spec structure: {err}"))
    }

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_yaml_with_blocks_body_list_and_children() {
        let yaml_blocks = r#"
title: Weekly KPI
state:
  users: 10
blocks:
  - type: kpi
    label: Revenue
    expr: users * 25
    prefix: "$"
"#;
        let spec = UiSpec::from_yaml_str(yaml_blocks).expect("YAML with blocks");
        assert_eq!(spec.title.as_deref(), Some("Weekly KPI"));
        assert_eq!(spec.state.get("users").map(StateVal::as_f64), Some(10.0));
        assert_eq!(spec.root_nodes().len(), 1);

        let yaml_body_list = "body:\n  - type: text\n    text: Hello\n";
        let spec_body = UiSpec::from_yaml_str(yaml_body_list).expect("YAML with body array");
        assert_eq!(spec_body.root_nodes().len(), 1);

        let yaml_children = "children:\n  - type: divider\n";
        let spec_children = UiSpec::from_yaml_str(yaml_children).expect("YAML with children");
        assert_eq!(spec_children.root_nodes().len(), 1);
    }

    #[test]
    fn interactive_ui_skill_recipes_deserialize_into_native_ui_spec() {
        let doc = include_str!("../../../catalog/skills/interactive-ui/SKILL.md");
        let mut recipes = Vec::new();
        let mut rest = doc;
        while let Some(start) = rest.find("```yaml\n") {
            let after = &rest[start + "```yaml\n".len()..];
            let end = after.find("\n```").expect("closing yaml fence");
            recipes.push(after[..end].to_owned());
            rest = &after[end + "\n```".len()..];
        }

        assert!(
            recipes.len() >= 4,
            "expected at least 4 YAML recipes in interactive-ui/SKILL.md, found {}",
            recipes.len()
        );

        for (idx, yaml) in recipes.iter().enumerate() {
            let spec = UiSpec::from_yaml_str(yaml)
                .unwrap_or_else(|err| panic!("recipe #{idx} failed UiSpec decode: {err}\n{yaml}"));
            assert!(
                !spec.blocks.is_empty() || !spec.children.is_empty() || spec.body.is_some(),
                "recipe #{idx} decoded with no root nodes"
            );
        }
    }
}
