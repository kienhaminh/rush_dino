//! Pure-Rust Intelligent UI engine for RushDino.
//!
//! Compiles streaming JSX + lightweight JS state/expressions directly into a platform-native
//! Virtual Native Tree ([`UiNode`]) without a browser, WebView, or external JS runtime.

mod ast;
mod constants;
mod eval;
mod parser;
mod tree;
mod value;

use ast::ProgramAst;
use constants::MAX_SOURCE_BYTES;
pub use eval::UiState;
pub use tree::{
    ButtonStyle, ChartKind, ChartSeries, TabItem, UiAction, UiNode, UiOutcome, UiRender, UiTone,
};
pub use value::UiValue;

/// Compiled pure-Rust Intelligent UI program ready to render and handle control events.
#[derive(Debug, Clone)]
pub struct UiProgram {
    ast: ProgramAst,
    compile_issues: Vec<String>,
}

impl UiProgram {
    /// Parses `source` (JSX + lightweight JS statements). When `streaming` is true, open JSX tags
    /// are auto-closed and trailing partial tokens are ignored so the UI renders progressively.
    pub fn compile(source: &str, streaming: bool) -> Self {
        if source.len() > MAX_SOURCE_BYTES {
            return Self {
                ast: ProgramAst {
                    stmts: Vec::new(),
                    root: None,
                },
                compile_issues: vec![format!("UI source exceeds {MAX_SOURCE_BYTES} bytes")],
            };
        }
        let (ast, compile_issues) = parser::parse_program(source, streaming);
        Self {
            ast,
            compile_issues,
        }
    }

    /// Evaluates the program against `state`, reconciling `useState` hooks and emitting a Virtual
    /// Native Tree for GPUI or any other native renderer.
    pub fn render(&self, state: &mut UiState) -> UiRender {
        let mut rendered = eval::render_program(&self.ast, state);
        if !self.compile_issues.is_empty() {
            let mut all = self.compile_issues.clone();
            all.extend(rendered.issues);
            rendered.issues = all;
        }
        rendered
    }

    /// Dispatches an event for `handler_id` (from a rendered control) with payload `arg`, updating
    /// `state` in place and returning any host actions (`send`, `copy`, `open`).
    pub fn dispatch(&self, state: &mut UiState, handler_id: usize, arg: UiValue) -> UiOutcome {
        eval::dispatch_event(&self.ast, state, handler_id, arg)
    }

    /// Returns true if the compiled source produced a renderable root expression.
    pub fn has_root(&self) -> bool {
        self.ast.root.is_some()
    }
}
