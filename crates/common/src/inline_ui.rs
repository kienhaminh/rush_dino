//! Inline Intelligent UI: components an agent writes inside its Markdown reply.
//! See docs/adr/0038-inline-intelligent-ui.md.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[path = "inline_ui/catalog.rs"]
mod catalog;
#[path = "inline_ui/eval.rs"]
mod eval;
#[path = "inline_ui/expr.rs"]
mod expr;
#[path = "inline_ui/markup.rs"]
mod markup;

#[cfg(test)]
#[path = "inline_ui_tests.rs"]
mod tests;

pub use catalog::component_names;
pub use eval::{display_string, evaluate, Scope};
pub use expr::parse_expression;

pub const UI_VERSION: u32 = 1;
pub const MAX_UI_NODES: usize = 1_000;
pub const MAX_UI_ELEMENT_DEPTH: usize = 24;
pub const MAX_UI_EXPRESSION_DEPTH: usize = 32;
pub const MAX_UI_LITERAL_ITEMS: usize = 500;
pub const MAX_UI_STRING_BYTES: usize = 8 * 1024;
pub const MAX_UI_STATE_NAMES: usize = 64;
/// Stands in for a block whose initial state reads as nothing, such as one holding only `State`.
pub const UI_PLACEHOLDER_TEXT: &str = "Interactive view";

/// One compiled interface block. Every block of a reply shares its `State` and `Let` names.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UiBlock {
    pub version: u32,
    pub nodes: Vec<UiNode>,
    /// The block as plain text at the declared initial state.
    pub fallback_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UiNode {
    Element {
        component: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        props: BTreeMap<String, UiExpr>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        children: Vec<UiNode>,
    },
    /// Literal text and interpolations, concatenated.
    Text { parts: Vec<UiExpr> },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum UiExpr {
    /// A null, boolean, number or string.
    Lit {
        value: Value,
    },
    Array {
        items: Vec<UiExpr>,
    },
    Object {
        entries: Vec<UiObjectEntry>,
    },
    Name {
        name: String,
    },
    Member {
        object: Box<UiExpr>,
        property: String,
    },
    Index {
        object: Box<UiExpr>,
        index: Box<UiExpr>,
    },
    Unary {
        operator: String,
        argument: Box<UiExpr>,
    },
    Binary {
        operator: String,
        left: Box<UiExpr>,
        right: Box<UiExpr>,
    },
    Cond {
        test: Box<UiExpr>,
        then: Box<UiExpr>,
        otherwise: Box<UiExpr>,
    },
    Call {
        function: String,
        args: Vec<UiExpr>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UiObjectEntry {
    pub key: String,
    pub value: UiExpr,
}

impl UiBlock {
    /// The text a reader without a renderer sees for this block.
    pub fn display_text(&self) -> &str {
        if self.fallback_text.trim().is_empty() {
            UI_PLACEHOLDER_TEXT
        } else {
            &self.fallback_text
        }
    }
}

impl UiExpr {
    pub fn lit(value: impl Into<Value>) -> Self {
        Self::Lit {
            value: value.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiSegment {
    Markdown(String),
    Ui(UiBlock),
}

/// A repair the compiler made. Diagnostics are for tracing, never for the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiDiagnostic {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledReply {
    pub segments: Vec<UiSegment>,
    pub diagnostics: Vec<UiDiagnostic>,
}

pub(crate) struct Diagnostics(Vec<UiDiagnostic>);

impl Diagnostics {
    pub(crate) fn push(&mut self, code: &'static str, message: impl Into<String>) {
        self.0.push(UiDiagnostic {
            code,
            message: message.into(),
        });
    }
}

/// Compiles a reply. Returns `None` when it contains no component line, so plain
/// Markdown keeps its existing path.
pub fn compile(markdown: &str) -> Option<CompiledReply> {
    let mut diagnostics = Diagnostics(Vec::new());
    let raw = markup::split(markdown, &mut diagnostics)?;
    let mut checker = catalog::Checker::default();
    let mut segments = Vec::with_capacity(raw.len());
    for segment in raw {
        segments.push(match segment {
            markup::RawSegment::Markdown(text) => markup::RawSegment::Markdown(text),
            markup::RawSegment::Ui(nodes) => {
                markup::RawSegment::Ui(checker.check_nodes(nodes, 0, &mut diagnostics))
            }
        });
    }
    checker.resolve_names(&mut segments, &mut diagnostics);
    let scope = eval::initial_scope(&segments);
    let segments = segments
        .into_iter()
        .filter_map(|segment| match segment {
            markup::RawSegment::Markdown(text) => {
                (!text.trim().is_empty()).then_some(UiSegment::Markdown(text))
            }
            markup::RawSegment::Ui(nodes) => (!nodes.is_empty()).then(|| {
                UiSegment::Ui(UiBlock {
                    version: UI_VERSION,
                    fallback_text: eval::fallback_text(&nodes, &scope),
                    nodes,
                })
            }),
        })
        .collect();
    Some(CompiledReply {
        segments,
        diagnostics: diagnostics.0,
    })
}
