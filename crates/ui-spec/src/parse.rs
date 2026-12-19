//! Reads a spec node by node, so one bad node costs itself and not the widget.

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::lenient;
use crate::types::{UiNode, UiSpec};

/// Deepest a node may sit: root nodes are at 0.
pub const MAX_DEPTH: usize = 12;
/// Most nodes a spec may hold, nested ones included.
pub const MAX_NODES: usize = 150;

/// A spec and what had to be left out or replaced to read it. The desktop draws `spec`
/// whatever `issues` holds; the agent refuses a spec with any issue so the bot fixes it.
#[derive(Debug, Clone)]
pub struct Parsed {
    pub spec: UiSpec,
    pub issues: Vec<String>,
}

/// Reads a spec mapping. A field that cannot be read falls back to its default, and a node
/// that cannot be read becomes [`UiNode::Unavailable`]; each leaves an issue naming where it
/// sits (`blocks[2].children[0] (kpi): …`). Fails only when `value` is not a mapping.
pub fn parse(value: &Value) -> Result<Parsed, String> {
    let Value::Object(fields) = value else {
        return Err("a UI spec must be a mapping with `blocks`".to_owned());
    };
    let mut fields = fields.clone();
    let body = fields.remove("body");
    let blocks = fields.remove("blocks");
    let children = fields.remove("children");

    let mut reader = Reader::default();
    let mut spec = match reader.read::<UiSpec>(Value::Object(fields), "spec") {
        Ok(spec) => spec,
        Err(err) => return Err(format!("invalid UI spec: {err}")),
    };
    if let Some(blocks) = blocks {
        spec.blocks = reader.list(blocks, "blocks", 0);
    }
    if let Some(children) = children {
        spec.children = reader.list(children, "children", 0);
    }
    match body {
        Some(list @ Value::Array(_)) => {
            let nodes = reader.list(list, "body", 0);
            if spec.blocks.is_empty() {
                spec.blocks = nodes;
            } else if spec.children.is_empty() {
                spec.children = nodes;
            }
        }
        Some(Value::Null) | None => {}
        Some(node) => spec.body = reader.node(node, "body".to_owned(), 0),
    }
    Ok(Parsed {
        spec,
        issues: reader.issues,
    })
}

/// Reads a YAML spec, as bots write it in `send_user(ui: …)` and ```` ```ui ```` fences.
pub fn parse_yaml(raw: &str) -> Result<Parsed, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("the UI spec is empty".to_owned());
    }
    let value: Value =
        serde_yaml::from_str(trimmed).map_err(|err| format!("invalid YAML UI spec: {err}"))?;
    parse(&value)
}

#[derive(Default)]
struct Reader {
    issues: Vec<String>,
    nodes: usize,
    over_limit: bool,
}

impl Reader {
    fn read<T: DeserializeOwned>(&mut self, value: Value, at: &str) -> serde_json::Result<T> {
        let (read, notes) = lenient::record(|| serde_json::from_value(value));
        self.issues
            .extend(notes.into_iter().map(|note| format!("{at}: {note}")));
        read
    }

    fn list(&mut self, value: Value, at: &str, depth: usize) -> Vec<UiNode> {
        match value {
            Value::Array(items) => items
                .into_iter()
                .enumerate()
                .filter_map(|(index, item)| self.node(item, format!("{at}[{index}]"), depth))
                .collect(),
            Value::Null => Vec::new(),
            other => {
                self.issues.push(format!(
                    "{at}: expected a list of nodes, got {}; ignored",
                    kind_of(&other)
                ));
                Vec::new()
            }
        }
    }

    fn node(&mut self, value: Value, at: String, depth: usize) -> Option<UiNode> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            if !self.over_limit {
                self.over_limit = true;
                self.issues.push(format!(
                    "{at}: the spec holds more than {MAX_NODES} nodes; the rest are left out"
                ));
            }
            return None;
        }
        if depth > MAX_DEPTH {
            self.issues.push(format!(
                "{at}: nested deeper than {MAX_DEPTH} levels; not shown"
            ));
            return Some(UiNode::Unavailable);
        }
        let Value::Object(mut fields) = value else {
            self.issues.push(format!(
                "{at}: a node must be a mapping with a `type`, got {}; not shown",
                kind_of(&value)
            ));
            return Some(UiNode::Unavailable);
        };
        let at = match fields.get("type").and_then(Value::as_str) {
            Some(kind) => format!("{at} ({kind})"),
            None => at,
        };

        let children = fields
            .remove("children")
            .map(|list| self.list(list, &format!("{at}.children"), depth + 1))
            .unwrap_or_default();
        let tabs = self.nested_children(&mut fields, "tabs", &at, depth);
        let items = self.nested_children(&mut fields, "items", &at, depth);

        match self.read::<UiNode>(Value::Object(fields), &at) {
            Ok(mut node) => {
                attach(&mut node, children, tabs, items);
                Some(node)
            }
            Err(err) => {
                self.issues.push(format!("{at}: {err}; not shown"));
                Some(UiNode::Unavailable)
            }
        }
    }

    /// Takes the children out of each entry of `key` (tabs, accordion items) and reads them.
    fn nested_children(
        &mut self,
        fields: &mut Map<String, Value>,
        key: &str,
        at: &str,
        depth: usize,
    ) -> Vec<Vec<UiNode>> {
        let Some(Value::Array(entries)) = fields.get_mut(key) else {
            return Vec::new();
        };
        let lists: Vec<(usize, Value)> = entries
            .iter_mut()
            .enumerate()
            .filter_map(|(index, entry)| {
                let list = entry.as_object_mut()?.remove("children")?;
                Some((index, list))
            })
            .collect();
        let mut out = vec![Vec::new(); entries.len()];
        for (index, list) in lists {
            out[index] = self.list(list, &format!("{at}.{key}[{index}].children"), depth + 1);
        }
        out
    }
}

fn attach(
    node: &mut UiNode,
    children: Vec<UiNode>,
    tabs: Vec<Vec<UiNode>>,
    items: Vec<Vec<UiNode>>,
) {
    match node {
        UiNode::Stack { children: slot, .. }
        | UiNode::Row { children: slot, .. }
        | UiNode::Grid { children: slot, .. }
        | UiNode::Card { children: slot, .. } => *slot = children,
        UiNode::Tabs { tabs: entries, .. } => {
            for (entry, nodes) in entries.iter_mut().zip(tabs) {
                entry.children = nodes;
            }
        }
        UiNode::Accordion { items: entries } => {
            for (entry, nodes) in entries.iter_mut().zip(items) {
                entry.children = nodes;
            }
        }
        _ => {}
    }
}

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "nothing",
        Value::Bool(_) => "true/false",
        Value::Number(_) => "a number",
        Value::String(_) => "text",
        Value::Array(_) => "a list",
        Value::Object(_) => "a mapping",
    }
}
