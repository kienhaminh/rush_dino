//! Runtime values inside the pure-Rust Intelligent UI evaluator.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ast::Expr;
use crate::tree::UiNode;

/// Plain serializable value stored in `useState` hooks and passed via control events.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum UiValue {
    #[default]
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<UiValue>),
    Object(BTreeMap<String, UiValue>),
}

impl UiValue {
    pub fn as_f64(&self) -> f64 {
        match self {
            Self::Number(n) if n.is_finite() => *n,
            Self::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Self::String(s) => s
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite())
                .unwrap_or(0.0),
            _ => 0.0,
        }
    }

    pub fn as_bool(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(b) => *b,
            Self::Number(n) => n.is_finite() && *n != 0.0,
            Self::String(s) => !s.is_empty(),
            Self::Array(_) | Self::Object(_) => true,
        }
    }

    pub fn display_text(&self) -> String {
        match self {
            Self::Null => String::new(),
            Self::Bool(b) => b.to_string(),
            Self::Number(n) => format_number(*n),
            Self::String(s) => s.clone(),
            Self::Array(items) => items
                .iter()
                .map(Self::display_text)
                .collect::<Vec<_>>()
                .join(", "),
            Self::Object(_) => serde_json::to_string(self).unwrap_or_default(),
        }
    }
}

pub(crate) fn format_number(n: f64) -> String {
    if !n.is_finite() {
        return "0".to_owned();
    }
    if (n - n.round()).abs() < 1e-9 && n.abs() < 1e15 {
        format!("{}", n.round() as i64)
    } else {
        let s = format!("{n:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// Internal runtime value including closures, hook setters, and JSX nodes.
#[derive(Debug, Clone)]
pub(crate) enum RuntimeVal {
    Plain(UiValue),
    Node(UiNode),
    Nodes(Vec<UiNode>),
    Setter(usize),
    Closure {
        params: Vec<String>,
        body: Box<Expr>,
        env: BTreeMap<String, RuntimeVal>,
    },
    Builtin(&'static str),
}

impl RuntimeVal {
    pub(crate) fn null() -> Self {
        Self::Plain(UiValue::Null)
    }

    pub(crate) fn bool(v: bool) -> Self {
        Self::Plain(UiValue::Bool(v))
    }

    pub(crate) fn number(v: f64) -> Self {
        Self::Plain(UiValue::Number(if v.is_finite() { v } else { 0.0 }))
    }

    pub(crate) fn string(v: impl Into<String>) -> Self {
        Self::Plain(UiValue::String(v.into()))
    }

    pub(crate) fn to_plain(&self) -> UiValue {
        match self {
            Self::Plain(v) => v.clone(),
            _ => UiValue::Null,
        }
    }

    pub(crate) fn is_truthy(&self) -> bool {
        match self {
            Self::Plain(v) => v.as_bool(),
            Self::Node(_) | Self::Setter(_) | Self::Closure { .. } | Self::Builtin(_) => true,
            Self::Nodes(nodes) => !nodes.is_empty(),
        }
    }

    pub(crate) fn as_f64(&self) -> f64 {
        match self {
            Self::Plain(v) => v.as_f64(),
            _ => 0.0,
        }
    }

    pub(crate) fn display_text(&self) -> String {
        match self {
            Self::Plain(v) => v.display_text(),
            _ => String::new(),
        }
    }

    pub(crate) fn is_nullish(&self) -> bool {
        matches!(self, Self::Plain(UiValue::Null))
    }
}
