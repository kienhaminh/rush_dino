//! The component catalog: what a model may write, and the repair pass that holds
//! compiled blocks to it.
use std::collections::BTreeSet;

use serde_json::Value;

use super::{markup::RawSegment, Diagnostics, UiExpr, UiNode, MAX_UI_STATE_NAMES};

#[derive(Clone, Copy)]
enum Kind {
    /// Any expression.
    Value,
    /// A literal string from a fixed set.
    Choice(&'static [&'static str]),
    /// A literal design-token step, 0 to 8.
    Spacing,
    /// A literal identifier naming a `State` or `Let`.
    Name,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Children {
    None,
    Text,
    Any,
}

struct Spec {
    name: &'static str,
    props: &'static [(&'static str, Kind, bool)],
    children: Children,
}

const TONES: &[&str] = &["default", "muted", "success", "warning", "danger"];
const BADGE_TONES: &[&str] = &[
    "default",
    "secondary",
    "outline",
    "success",
    "warning",
    "danger",
];
const CALLOUT_TONES: &[&str] = &["info", "success", "warning", "danger"];

const V: Kind = Kind::Value;

const SPECS: &[Spec] = &[
    Spec {
        name: "Stack",
        props: &[
            ("direction", Kind::Choice(&["row", "column"]), false),
            ("gap", Kind::Spacing, false),
            (
                "align",
                Kind::Choice(&["start", "center", "end", "stretch"]),
                false,
            ),
            (
                "justify",
                Kind::Choice(&["start", "center", "end", "between"]),
                false,
            ),
            ("wrap", V, false),
        ],
        children: Children::Any,
    },
    Spec {
        name: "Grid",
        props: &[("columns", V, false), ("gap", Kind::Spacing, false)],
        children: Children::Any,
    },
    Spec {
        name: "Section",
        props: &[("title", V, false), ("description", V, false)],
        children: Children::Any,
    },
    Spec {
        name: "Divider",
        props: &[],
        children: Children::None,
    },
    Spec {
        name: "Heading",
        props: &[("size", Kind::Choice(&["sm", "md", "lg", "xl"]), false)],
        children: Children::Text,
    },
    Spec {
        name: "Text",
        props: &[
            ("tone", Kind::Choice(TONES), false),
            ("size", Kind::Choice(&["sm", "md", "lg"]), false),
            (
                "weight",
                Kind::Choice(&["regular", "medium", "semibold"]),
                false,
            ),
        ],
        children: Children::Text,
    },
    Spec {
        name: "Badge",
        props: &[("tone", Kind::Choice(BADGE_TONES), false)],
        children: Children::Text,
    },
    Spec {
        name: "Metric",
        props: &[
            ("label", V, true),
            ("value", V, true),
            ("hint", V, false),
            ("tone", Kind::Choice(TONES), false),
        ],
        children: Children::None,
    },
    Spec {
        name: "Progress",
        props: &[("value", V, true), ("max", V, false), ("label", V, false)],
        children: Children::None,
    },
    Spec {
        name: "Callout",
        props: &[
            ("tone", Kind::Choice(CALLOUT_TONES), false),
            ("title", V, false),
        ],
        children: Children::Any,
    },
    Spec {
        name: "List",
        props: &[("items", V, true), ("ordered", V, false)],
        children: Children::None,
    },
    Spec {
        name: "Table",
        props: &[("rows", V, true), ("columns", V, false)],
        children: Children::None,
    },
    Spec {
        name: "BarChart",
        props: &[
            ("data", V, true),
            ("x", V, false),
            ("y", V, false),
            ("title", V, false),
            ("horizontal", V, false),
            ("stacked", V, false),
            ("height", V, false),
        ],
        children: Children::None,
    },
    Spec {
        name: "LineChart",
        props: &[
            ("data", V, true),
            ("x", V, false),
            ("y", V, false),
            ("title", V, false),
            ("area", V, false),
            ("height", V, false),
        ],
        children: Children::None,
    },
    Spec {
        name: "PieChart",
        props: &[
            ("data", V, true),
            ("label", V, false),
            ("value", V, false),
            ("title", V, false),
            ("donut", V, false),
            ("height", V, false),
        ],
        children: Children::None,
    },
    Spec {
        name: "Slider",
        props: &[
            ("bind", Kind::Name, true),
            ("min", V, false),
            ("max", V, false),
            ("step", V, false),
            ("label", V, false),
            ("suffix", V, false),
        ],
        children: Children::None,
    },
    Spec {
        name: "Select",
        props: &[
            ("bind", Kind::Name, true),
            ("options", V, true),
            ("label", V, false),
            ("placeholder", V, false),
        ],
        children: Children::None,
    },
    Spec {
        name: "Toggle",
        props: &[
            ("bind", Kind::Name, true),
            ("label", V, true),
            ("description", V, false),
        ],
        children: Children::None,
    },
    Spec {
        name: "Choice",
        props: &[
            ("bind", Kind::Name, true),
            ("options", V, true),
            ("label", V, false),
            ("multiple", V, false),
        ],
        children: Children::None,
    },
    Spec {
        name: "TextInput",
        props: &[
            ("bind", Kind::Name, true),
            ("label", V, false),
            ("placeholder", V, false),
            ("multiline", V, false),
        ],
        children: Children::None,
    },
    Spec {
        name: "SendButton",
        props: &[
            ("label", V, true),
            ("message", V, true),
            (
                "variant",
                Kind::Choice(&["default", "outline", "secondary"]),
                false,
            ),
            ("disabled", V, false),
        ],
        children: Children::None,
    },
    Spec {
        name: "State",
        props: &[("name", Kind::Name, true), ("value", V, false)],
        children: Children::None,
    },
    Spec {
        name: "Let",
        props: &[("name", Kind::Name, true), ("value", V, true)],
        children: Children::None,
    },
];

pub(crate) const FUNCTIONS: &[&str] = &[
    "round", "floor", "ceil", "abs", "min", "max", "sum", "avg", "len", "format", "fixed",
    "percent", "join", "includes", "str",
];

pub fn component_names() -> impl Iterator<Item = &'static str> {
    SPECS.iter().map(|spec| spec.name)
}

pub(crate) fn is_component(name: &str) -> bool {
    SPECS.iter().any(|spec| spec.name == name)
}

fn spec(name: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|spec| spec.name == name)
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 32
        && !matches!(name, "true" | "false" | "null" | "undefined")
}

fn literal(expr: &UiExpr) -> Option<&Value> {
    match expr {
        UiExpr::Lit { value } => Some(value),
        _ => None,
    }
}

#[derive(Default)]
pub(crate) struct Checker {
    states: BTreeSet<String>,
    lets: BTreeSet<String>,
}

impl Checker {
    pub(crate) fn check_nodes(
        &mut self,
        nodes: Vec<UiNode>,
        depth: usize,
        diagnostics: &mut Diagnostics,
    ) -> Vec<UiNode> {
        nodes
            .into_iter()
            .filter_map(|node| self.check_node(node, depth, diagnostics))
            .collect()
    }

    fn check_node(
        &mut self,
        node: UiNode,
        depth: usize,
        diagnostics: &mut Diagnostics,
    ) -> Option<UiNode> {
        let UiNode::Element {
            component,
            mut props,
            children,
        } = node
        else {
            return Some(node);
        };
        let spec = spec(&component)?;
        props.retain(|name, value| {
            let Some((_, kind, _)) = spec.props.iter().find(|(prop, ..)| prop == name) else {
                diagnostics.push("unknown_prop", format!("dropped {name} on <{component}>"));
                return false;
            };
            let valid = match kind {
                Kind::Value => true,
                Kind::Choice(options) => literal(value)
                    .and_then(Value::as_str)
                    .is_some_and(|text| options.contains(&text)),
                Kind::Spacing => literal(value).is_some_and(|value| {
                    value
                        .as_u64()
                        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
                        .is_some_and(|step| step <= 8)
                }),
                Kind::Name => literal(value)
                    .and_then(Value::as_str)
                    .is_some_and(is_identifier),
            };
            if valid {
                if let (Kind::Spacing, Some(Value::String(text))) = (kind, literal(value)) {
                    *value = UiExpr::lit(text.parse::<u64>().unwrap_or_default());
                }
            } else {
                diagnostics.push(
                    "invalid_literal",
                    format!("dropped {name} on <{component}>: not a valid value"),
                );
            }
            valid
        });
        if let Some((missing, ..)) = spec
            .props
            .iter()
            .find(|(name, _, required)| *required && !props.contains_key(*name))
        {
            diagnostics.push(
                "missing_prop",
                format!("dropped <{component}> without {missing}"),
            );
            return None;
        }
        if component == "State" || component == "Let" {
            let name = props
                .get("name")
                .and_then(literal)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            if self.states.contains(&name) || self.lets.contains(&name) {
                diagnostics.push("duplicate_name", format!("dropped a second {name}"));
                return None;
            }
            if self.states.len() + self.lets.len() >= MAX_UI_STATE_NAMES {
                diagnostics.push(
                    "limit",
                    format!("dropped {name} past {MAX_UI_STATE_NAMES} names"),
                );
                return None;
            }
            if component == "State" {
                self.states.insert(name);
            } else {
                self.lets.insert(name);
            }
        }
        let children = match spec.children {
            Children::Any => self.check_nodes(children, depth + 1, diagnostics),
            Children::Text => children
                .into_iter()
                .filter(|child| {
                    let text = matches!(child, UiNode::Text { .. });
                    if !text {
                        diagnostics.push(
                            "invalid_child",
                            format!("dropped a component inside <{component}>, which holds text"),
                        );
                    }
                    text
                })
                .collect(),
            Children::None => {
                if !children.is_empty() {
                    diagnostics.push(
                        "invalid_child",
                        format!("dropped children of <{component}>, which takes none"),
                    );
                }
                Vec::new()
            }
        };
        Some(UiNode::Element {
            component,
            props,
            children,
        })
    }

    /// Drops inputs bound to undeclared state and nulls references to unknown names.
    pub(crate) fn resolve_names(&self, segments: &mut [RawSegment], diagnostics: &mut Diagnostics) {
        for segment in segments {
            if let RawSegment::Ui(nodes) = segment {
                self.resolve_nodes(nodes, diagnostics);
            }
        }
    }

    fn resolve_nodes(&self, nodes: &mut Vec<UiNode>, diagnostics: &mut Diagnostics) {
        nodes.retain_mut(|node| match node {
            UiNode::Text { parts } => {
                for part in parts {
                    self.resolve_expr(part, diagnostics);
                }
                true
            }
            UiNode::Element {
                component,
                props,
                children,
            } => {
                if let Some(bind) = props.get("bind").and_then(literal).and_then(Value::as_str) {
                    if component != "State" && !self.states.contains(bind) {
                        diagnostics.push(
                            "unknown_state",
                            format!("dropped <{component}> bound to undeclared {bind}"),
                        );
                        return false;
                    }
                }
                for (name, value) in props.iter_mut() {
                    if name != "bind"
                        && !(name == "name" && matches!(component.as_str(), "State" | "Let"))
                    {
                        self.resolve_expr(value, diagnostics);
                    }
                }
                self.resolve_nodes(children, diagnostics);
                true
            }
        });
    }

    fn resolve_expr(&self, expr: &mut UiExpr, diagnostics: &mut Diagnostics) {
        match expr {
            UiExpr::Lit { .. } => {}
            UiExpr::Name { name } => {
                if !self.states.contains(name) && !self.lets.contains(name) {
                    diagnostics.push("unknown_name", format!("replaced unknown {name} with null"));
                    *expr = UiExpr::lit(Value::Null);
                }
            }
            UiExpr::Call { function, args } => {
                if FUNCTIONS.contains(&function.as_str()) {
                    for arg in args {
                        self.resolve_expr(arg, diagnostics);
                    }
                } else {
                    diagnostics.push(
                        "unknown_function",
                        format!("replaced unknown {function}() with null"),
                    );
                    *expr = UiExpr::lit(Value::Null);
                }
            }
            UiExpr::Array { items } => {
                for item in items {
                    self.resolve_expr(item, diagnostics);
                }
            }
            UiExpr::Object { entries } => {
                for entry in entries {
                    self.resolve_expr(&mut entry.value, diagnostics);
                }
            }
            UiExpr::Member { object, .. } => self.resolve_expr(object, diagnostics),
            UiExpr::Index { object, index } => {
                self.resolve_expr(object, diagnostics);
                self.resolve_expr(index, diagnostics);
            }
            UiExpr::Unary { argument, .. } => self.resolve_expr(argument, diagnostics),
            UiExpr::Binary { left, right, .. } => {
                self.resolve_expr(left, diagnostics);
                self.resolve_expr(right, diagnostics);
            }
            UiExpr::Cond {
                test,
                then,
                otherwise,
            } => {
                self.resolve_expr(test, diagnostics);
                self.resolve_expr(then, diagnostics);
                self.resolve_expr(otherwise, diagnostics);
            }
        }
    }
}
