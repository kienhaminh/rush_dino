//! What the agent checks before a widget goes out, so the bot fixes it instead of the
//! operator seeing a part left out.

use std::collections::BTreeSet;

use serde_json::Value;

use crate::expr::{check_expr, template_exprs};
use crate::links::{data_file, openable};
use crate::parse::parse;
use crate::types::{UiAction, UiNode};

/// Everything that would not draw as written: what [`parse`] had to leave out or replace,
/// nodes that read but would draw nothing useful (an empty chart, `min >= max`), and
/// expressions that would show "—". Empty means the spec is fine.
pub fn check(value: &Value) -> Vec<String> {
    let parsed = match parse(value) {
        Ok(parsed) => parsed,
        Err(err) => return vec![err],
    };
    let mut issues = parsed.issues;
    let spec = &parsed.spec;
    let mut roots: Vec<(String, &UiNode)> = Vec::new();
    if let Some(body) = &spec.body {
        roots.push(("body".to_owned(), body));
    }
    for (key, nodes) in [("blocks", &spec.blocks), ("children", &spec.children)] {
        for (index, node) in nodes.iter().enumerate() {
            roots.push((format!("{key}[{index}]"), node));
        }
    }
    let mut known: BTreeSet<String> = spec.state.keys().cloned().collect();
    for (_, node) in &roots {
        control_keys(node, &mut known);
    }
    for (at, node) in &roots {
        rules(node, at, &known, &mut issues);
    }
    if spec.root_nodes().is_empty() {
        issues.push("spec must provide `blocks`, `children`, or a `body` node".to_owned());
    }
    issues
}

fn blank(text: &str) -> bool {
    text.trim().is_empty()
}

fn blank_opt(text: &Option<String>) -> bool {
    text.as_deref().is_none_or(blank)
}

/// The values a widget's controls write, which expressions may read.
fn control_keys(node: &UiNode, known: &mut BTreeSet<String>) {
    match node {
        UiNode::Segmented { state_key, .. }
        | UiNode::Slider { state_key, .. }
        | UiNode::Toggle { state_key, .. } => {
            known.insert(state_key.clone());
        }
        _ => {}
    }
    for child in children_of(node) {
        control_keys(child, known);
    }
}

fn children_of(node: &UiNode) -> Vec<&UiNode> {
    match node {
        UiNode::Stack { children, .. }
        | UiNode::Row { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. } => children.iter().collect(),
        UiNode::Tabs { tabs, .. } => tabs.iter().flat_map(|tab| &tab.children).collect(),
        UiNode::Accordion { items } => items.iter().flat_map(|item| &item.children).collect(),
        _ => Vec::new(),
    }
}

/// The expressions a node evaluates: its `expr` fields and the `{{…}}` in its text.
fn expressions(node: &UiNode) -> Vec<&str> {
    let mut texts: Vec<&str> = Vec::new();
    let mut exprs: Vec<&str> = Vec::new();
    match node {
        UiNode::Card {
            title, subtitle, ..
        } => texts.extend(title.iter().chain(subtitle).map(String::as_str)),
        UiNode::Callout { title, text, .. } => {
            texts.extend(title.iter().map(String::as_str));
            texts.push(text);
        }
        UiNode::Text { text, .. } => texts.push(text),
        UiNode::Kpi {
            label, expr, delta, ..
        } => {
            texts.push(label);
            texts.extend(delta.iter().map(String::as_str));
            exprs.extend(expr.iter().map(String::as_str));
        }
        UiNode::Badge { label, .. } => texts.push(label),
        UiNode::Progress { label, expr, .. } => {
            texts.extend(label.iter().map(String::as_str));
            exprs.extend(expr.iter().map(String::as_str));
        }
        UiNode::Button { label, action, .. } => {
            texts.push(label);
            texts.push(action.text());
        }
        UiNode::Table { rows, .. } => {
            texts.extend(rows.iter().flatten().filter_map(Value::as_str));
        }
        UiNode::Chart { series, .. } => {
            exprs.extend(
                series
                    .iter()
                    .flat_map(|series| &series.exprs)
                    .map(String::as_str),
            );
        }
        _ => {}
    }
    exprs.retain(|expr| !expr.trim().is_empty());
    exprs.extend(texts.into_iter().flat_map(template_exprs));
    exprs
}

fn rules(node: &UiNode, at: &str, known: &BTreeSet<String>, issues: &mut Vec<String>) {
    let at = format!("{at} ({})", node.kind());
    for expr in expressions(node) {
        if let Err(err) = check_expr(expr, known) {
            issues.push(format!("{at}: {err}"));
        }
    }
    let mut need = |ok: bool, message: &str| {
        if !ok {
            issues.push(format!("{at}: {message}"));
        }
    };
    match node {
        UiNode::Grid { columns, .. } => need(
            columns.is_none_or(|columns| (1..=4).contains(&columns)),
            "`columns` must be between 1 and 4",
        ),
        UiNode::Callout { text, .. } => need(!blank(text), "`text` must not be empty"),
        UiNode::Kpi {
            label, value, expr, ..
        } => {
            need(!blank(label), "`label` must not be empty");
            need(
                value.is_some() || !blank_opt(expr),
                "needs either `value` or `expr`",
            );
        }
        UiNode::Badge { label, .. } => need(!blank(label), "`label` must not be empty"),
        UiNode::Progress { value, expr, .. } => need(
            value.is_some() || !blank_opt(expr),
            "needs either `value` or `expr`",
        ),
        UiNode::Tabs { tabs, .. } => {
            need(!tabs.is_empty(), "`tabs` must not be empty");
            need(
                tabs.iter().all(|tab| !blank(&tab.label)),
                "each tab needs a `label`",
            );
        }
        UiNode::Segmented {
            state_key, options, ..
        } => {
            need(!blank(state_key), "`state_key` must not be empty");
            need(
                !options.is_empty() && options.iter().all(|option| !blank(option)),
                "`options` must be a list of non-empty texts",
            );
        }
        UiNode::Slider {
            state_key,
            min,
            max,
            ..
        } => {
            need(!blank(state_key), "`state_key` must not be empty");
            need(min < max, "`min` must be less than `max`");
        }
        UiNode::Toggle {
            state_key, label, ..
        } => need(
            !blank(state_key) && !blank(label),
            "`state_key` and `label` must not be empty",
        ),
        UiNode::Accordion { items } => {
            need(!items.is_empty(), "`items` must not be empty");
            need(
                items.iter().all(|item| !blank(&item.title)),
                "each item needs a `title`",
            );
        }
        UiNode::Table {
            columns,
            rows,
            file,
            ..
        } => match file {
            Some(file) => {
                if let Err(err) = data_file(file) {
                    need(false, &err);
                }
                need(rows.is_empty(), "takes `rows` or a `file`, not both");
            }
            None => need(!columns.is_empty(), "`columns` must not be empty"),
        },
        UiNode::Button { label, action, .. } => {
            need(
                !blank(label) && !blank(action.text()),
                "`label` and `action` must not be empty",
            );
            if let UiAction::Open(link) = action {
                need(
                    // A link filled in from `{{…}}` is checked when pressed.
                    link.contains("{{") || openable(link),
                    "`open` takes an https:// link or a rushdino://space/ file link",
                );
            }
        }
        UiNode::Chart {
            labels,
            series,
            file,
            x,
            ..
        } => match file {
            Some(file) => {
                if let Err(err) = data_file(file) {
                    need(false, &err);
                }
                need(
                    labels.is_empty()
                        && series
                            .iter()
                            .all(|series| series.values.is_empty() && series.exprs.is_empty()),
                    "takes `labels` and `values` or a `file`, not both",
                );
                need(
                    series
                        .iter()
                        .all(|series| !blank_opt(&series.column) || !blank(&series.name)),
                    "each series names the file's `column` it draws",
                );
            }
            None => {
                need(!labels.is_empty(), "`labels` must not be empty");
                need(!series.is_empty(), "`series` must not be empty");
                need(
                    series
                        .iter()
                        .all(|series| !series.values.is_empty() || !series.exprs.is_empty()),
                    "each series needs `values` or `exprs`",
                );
                need(
                    x.is_none() && series.iter().all(|series| series.column.is_none()),
                    "`x` and `column` read from a `file`",
                );
            }
        },
        UiNode::Diagram { source, graph, .. } => need(
            !blank_opt(source) || graph.as_ref().is_some_and(Value::is_object),
            "needs either a Mermaid `source` or a `graph` mapping",
        ),
        UiNode::Stack { .. }
        | UiNode::Row { .. }
        | UiNode::Card { .. }
        | UiNode::Divider
        | UiNode::Text { .. }
        | UiNode::Unavailable => {}
    }
    match node {
        UiNode::Stack { children, .. }
        | UiNode::Row { children, .. }
        | UiNode::Grid { children, .. }
        | UiNode::Card { children, .. } => {
            for (index, child) in children.iter().enumerate() {
                rules(child, &format!("{at}.children[{index}]"), known, issues);
            }
        }
        UiNode::Tabs { tabs, .. } => {
            for (tab_index, tab) in tabs.iter().enumerate() {
                for (index, child) in tab.children.iter().enumerate() {
                    rules(
                        child,
                        &format!("{at}.tabs[{tab_index}].children[{index}]"),
                        known,
                        issues,
                    );
                }
            }
        }
        UiNode::Accordion { items } => {
            for (item_index, item) in items.iter().enumerate() {
                for (index, child) in item.children.iter().enumerate() {
                    rules(
                        child,
                        &format!("{at}.items[{item_index}].children[{index}]"),
                        known,
                        issues,
                    );
                }
            }
        }
        _ => {}
    }
}
