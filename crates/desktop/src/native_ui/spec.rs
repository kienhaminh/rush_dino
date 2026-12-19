//! The widget schema is `rushdino-ui-spec`, shared with the agent that checks what bots
//! send. Here: reading a spec for drawing, and the colours of each tone.

use std::collections::HashSet;
use std::sync::Mutex;

use gpui::Hsla;
use serde_json::Value;

pub use rushdino_ui_spec::{
    AccordionItemSpec, ButtonStyle, ChartKind, ChartSeriesSpec, DeltaTone, StateVal, TabItemSpec,
    TextStyle, UiAction, UiNode, UiSpec, UiTone,
};

use crate::theme::RushTheme;

/// A widget spec as the desktop draws it: what cannot be read is left out or falls back to
/// its default, and each widget's issues are logged once.
pub fn from_value(value: &Value) -> Option<UiSpec> {
    rushdino_ui_spec::parse(value).ok().map(drawn)
}

/// A ```ui fence's YAML, read like [`from_value`]. An error means it is not a spec at all.
pub fn from_yaml_str(raw: &str) -> Result<UiSpec, String> {
    rushdino_ui_spec::parse_yaml(raw).map(drawn)
}

fn drawn(parsed: rushdino_ui_spec::Parsed) -> UiSpec {
    static LOGGED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
    if !parsed.issues.is_empty() {
        let issues = parsed.issues.join("; ");
        let mut logged = LOGGED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if logged
            .get_or_insert_with(HashSet::new)
            .insert(issues.clone())
        {
            log::warn!("chat widget drawn without what it could not read: {issues}");
        }
    }
    parsed.spec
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
    name.and_then(UiTone::from_name).unwrap_or_default()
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
        let spec = from_yaml_str(yaml_blocks).expect("YAML with blocks");
        assert_eq!(spec.title.as_deref(), Some("Weekly KPI"));
        assert_eq!(spec.state.get("users").map(StateVal::as_f64), Some(10.0));
        assert_eq!(spec.root_nodes().len(), 1);

        let yaml_body_list = "body:\n  - type: text\n    text: Hello\n";
        let spec_body = from_yaml_str(yaml_body_list).expect("YAML with body array");
        assert_eq!(spec_body.root_nodes().len(), 1);

        let yaml_children = "children:\n  - type: divider\n";
        let spec_children = from_yaml_str(yaml_children).expect("YAML with children");
        assert_eq!(spec_children.root_nodes().len(), 1);
    }

    /// One mistake used to cost the whole widget its drawing: now it costs only its part.
    #[test]
    fn a_bad_value_or_node_costs_only_its_own_part() {
        let spec = from_value(&serde_json::json!({ "blocks": [
            { "type": "badge", "label": "Late", "tone": "warning" },
            { "type": "badge", "label": "Odd", "tone": "sparkly" },
            { "type": "image", "url": "plan.png" },
        ]}))
        .expect("a mapping reads");
        let nodes = spec.root_nodes();
        assert!(matches!(
            nodes[0],
            UiNode::Badge {
                tone: UiTone::Attention,
                ..
            }
        ));
        assert!(matches!(
            nodes[1],
            UiNode::Badge {
                tone: UiTone::Neutral,
                ..
            }
        ));
        assert!(matches!(nodes[2], UiNode::Unavailable));
        assert!(from_yaml_str("title: [unclosed").is_err());
    }

    #[test]
    fn interactive_ui_skill_recipes_read_without_issues() {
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
            let parsed = rushdino_ui_spec::parse_yaml(yaml)
                .unwrap_or_else(|err| panic!("recipe #{idx} failed to read: {err}\n{yaml}"));
            assert!(
                parsed.issues.is_empty(),
                "recipe #{idx}: {:?}\n{yaml}",
                parsed.issues
            );
            assert!(
                !parsed.spec.root_nodes().is_empty(),
                "recipe #{idx} read with no root nodes"
            );
        }
    }
}
